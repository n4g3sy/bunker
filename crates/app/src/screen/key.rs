//! The key of TMDB, for who has no server: it says what the files of this PC are.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{Context, Entity, Focusable, Task, Window, div, px};
use pc::tmdb::{self, Tmdb};
use ui::theme::{Type, theme};
use ui::{Button, Look, TextField};

use super::Screen;
use super::hello::write_private;
use super::settings::Line;
use crate::NAME;
use crate::files::{self, Ask};
use crate::i18n::tr;

/// The name of the key in the keyring.
const ENTRY: &str = "https://api.themoviedb.org";
const FIELD_W: f32 = 250.;

#[derive(Clone, Copy, PartialEq)]
enum State {
    None,
    Asking,
    Kept,
    Refused,
    Offline,
}

pub(super) struct Key {
    pub field: Entity<TextField>,
    state: State,
    /// Asked by hand, while a file is matched.
    pub tmdb: Option<Arc<Tmdb>>,
    task: Task<()>,
}

impl Key {
    pub fn new(cx: &mut Context<Screen>) -> Self {
        let field = cx.new(|cx| TextField::new(tr("Clé TMDB", "TMDB key"), cx).secret());
        Self { field, state: State::None, tmdb: None, task: Task::ready(()) }
    }
}

impl Screen {
    /// Only without a server: with one, the server asks TMDB.
    fn wants_key(&self) -> bool {
        self.backend.as_ref().is_some_and(|b| b.account.as_ref().is_some_and(|a| a.server.is_none()))
    }

    /// Takes the key from where it is kept, or lets go of it.
    pub(super) fn read_key(&mut self, cx: &mut Context<Self>) {
        self.use_key(None);
        self.key.state = State::None;
        let Some(backend) = self.backend.as_ref().filter(|_| self.wants_key()) else { return };
        let file = backend.session_file().map(|session| session.with_file_name("tmdb"));
        let keyring = file.is_none().then(|| cx.read_credentials(ENTRY));
        self.key.task = cx.spawn(async move |this, cx| {
            let kept = match (file, keyring) {
                (Some(file), _) => std::fs::read(file).ok(),
                (_, Some(keyring)) => match keyring.await {
                    Ok(kept) => kept.map(|(_, secret)| secret),
                    Err(error) => return log::warn!("the keyring cannot be read: {error}"),
                },
                _ => None,
            };
            let Some(key) = kept.and_then(|kept| String::from_utf8(kept).ok()) else { return };
            _ = this.update(cx, |this, cx| {
                if let Ok(tmdb) = made(&key) {
                    this.key.state = State::Kept;
                    this.use_key(Some(Arc::new(tmdb)));
                    cx.notify();
                }
            });
        });
    }

    fn use_key(&mut self, tmdb: Option<Arc<Tmdb>>) {
        self.key.tmdb = tmdb.clone();
        if let Some(backend) = &self.backend {
            backend.ask_pc(Ask::Tmdb(tmdb));
        }
    }

    /// Tries what was typed, and keeps it when TMDB takes it.
    pub(super) fn take_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key.field.read(cx).text().trim().to_owned();
        if key.is_empty() || self.key.state == State::Asking {
            return;
        }
        let tmdb = match made(&key) {
            Ok(tmdb) => Arc::new(tmdb),
            Err(_) => {
                self.key.state = State::Refused;
                return cx.notify();
            }
        };
        let Some(backend) = &self.backend else { return };
        self.key.state = State::Asking;
        window.focus(&self.focus, cx);
        let asked = tmdb.clone();
        let answer = backend.run(async move { asked.search(pc::Kind::Film, "Metropolis", None).await });
        let viewer = self.viewer;
        self.key.task = cx.spawn(async move |this, cx| {
            let Some(answer) = answer.await else { return };
            let written = this.update(cx, |this, cx| {
                cx.notify();
                if this.viewer != viewer {
                    return None;
                }
                this.key.state = match answer {
                    Ok(_) => State::Kept,
                    Err(tmdb::Error::BadKey) => State::Refused,
                    Err(_) => State::Offline,
                };
                if this.key.state != State::Kept {
                    return None;
                }
                this.key.field.update(cx, |field, cx| field.set_text("", cx));
                this.use_key(Some(tmdb));
                Some(this.write_key(Some(key), cx))
            });
            if let Ok(Some(written)) = written
                && let Err(error) = written.await
            {
                log::error!("the key cannot be kept: {error}");
                _ = this.update(cx, |this, cx| {
                    let text = tr(
                        "Le trousseau est fermé : la clé sera oubliée à la fermeture.",
                        "The keyring is locked: the key will be forgotten when the app closes.",
                    );
                    this.complain(text, cx);
                });
            }
        });
        cx.notify();
    }

    /// With everything else.
    pub(super) fn forget_key_of_tmdb(&mut self, cx: &mut Context<Self>) {
        if self.key.state == State::Kept {
            self.forget_key(cx);
        }
    }

    fn forget_key(&mut self, cx: &mut Context<Self>) {
        self.key.state = State::None;
        self.use_key(None);
        let erased = self.write_key(None, cx);
        self.key.task = cx.spawn(async move |_, _| {
            if let Err(error) = erased.await {
                log::error!("the key cannot be erased: {error}");
            }
        });
        cx.notify();
    }

    fn write_key(&self, key: Option<String>, cx: &mut Context<Self>) -> Task<gpui::Result<()>> {
        let file = self.backend.as_ref().and_then(|b| Some(b.session_file()?.with_file_name("tmdb")));
        match (file, key) {
            (Some(file), Some(key)) => Task::ready(write_private(&file, key.as_bytes()).map_err(Into::into)),
            (Some(file), None) => Task::ready(std::fs::remove_file(file).map_err(Into::into)),
            (None, Some(key)) => cx.write_credentials(ENTRY, NAME, key.as_bytes()),
            (None, None) => cx.delete_credentials(ENTRY),
        }
    }

    pub(super) fn key_line(&self, cx: &mut Context<Self>) -> Line {
        let t = theme(cx);
        let note = match self.key.state {
            State::None => tr("Titres et affiches des fichiers", "Titles and posters of the files"),
            State::Asking => tr("Vérification", "Checking"),
            State::Kept => tr("Connecté", "Connected"),
            State::Refused => tr("Clé refusée", "Key refused"),
            State::Offline => tr("TMDB ne répond pas. Réessaie.", "TMDB does not answer. Try again."),
        };
        let button = |id: &'static str, label: &'static str| Button::new(id, Look::Tile).small().label(label);
        let control = if self.key.state == State::Kept {
            button("forget-key", tr("Retirer", "Remove"))
                .on_click(cx.listener(|this, _, _, cx| this.forget_key(cx)))
                .into_any_element()
        } else {
            let field = div()
                .w(px(FIELD_W))
                .h(px(34.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(10.))
                .bg(t.raised)
                .border_1()
                .border_color(t.line)
                .body(14.)
                .text_color(t.fg)
                .child(div().w_full().child(self.key.field.clone()));
            let save = button("take-key", tr("Enregistrer", "Save"))
                .disabled(self.key.state == State::Asking)
                .on_click(cx.listener(|this, _, window, cx| this.take_key(window, cx)));
            div().flex().gap(px(8.)).child(field).child(save).into_any_element()
        };
        Line { name: "TMDB".into(), note: Some(note.into()), control: Some(control) }
    }

    pub(super) fn typing_key(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.key.field.focus_handle(cx).is_focused(window)
    }
}

fn made(key: &str) -> Result<Tmdb, tmdb::Error> {
    // Another address only for tests.
    let host = std::env::var("BUNKER_TMDB_API").unwrap_or_else(|_| tmdb::HOST.into());
    Tmdb::new(&host, key, files::language())
}
