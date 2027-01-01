//! Where everything comes from, in the settings: the server, the playlists and their guides, each to add, change and
//! remove, and a way to start over.

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, Focusable, FontWeight, KeyDownEvent, MouseButton, SharedString, Window, div, px,
};
use ui::anim::use_opening;
use ui::theme::Type;
use ui::{TextField, night};

use super::Screen;
use super::hello::{Step, host};
use super::settings::{Line, SOURCES};
use super::setup::{RATINGS_GUIDE, REQUESTS_GUIDE, plain, small};
use crate::i18n::tr;
use crate::settings::Settings;
use crate::state::Page;

/// Starting over, while it is asked whether it is really wanted.
pub(super) struct Over {
    word: Entity<TextField>,
}

/// What has to be typed.
fn word() -> &'static str {
    tr("SUPPRIMER", "DELETE")
}

impl Screen {
    /// Whether the settings show the sources.
    fn on_sources(&self) -> bool {
        self.fronted() && !self.live_on && self.state.page == Page::Settings && self.state.section == SOURCES
    }

    pub(super) fn open_sources(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sure = None;
        self.make_live(window, cx);
        self.look_for_extras(cx);
    }

    /// The server somebody is signed in to.
    pub(super) fn server_lines(&self, cx: &mut Context<Self>) -> Option<Vec<Line>> {
        let account = self.backend.as_ref().and_then(|b| b.account.as_ref())?;
        let server = silo::Url::parse(account.server.as_ref()?).ok()?;
        let state = if self.offline { tr("Ne répond pas", "Not answering") } else { tr("Connecté", "Connected") };
        let who = account.profile.as_ref().map(|p| p.name.clone()).unwrap_or_default();
        let change = small("change-server", tr("Changer", "Change"))
            .on_click(cx.listener(|this, _, window, cx| this.change_server(window, cx)));
        let leave = self.careful(
            "sign-out",
            tr("Supprimer", "Remove"),
            cx.listener(|this, (): &(), window, cx| this.sign_out(window, cx)),
            cx,
        );
        let again = small("sign-in-again", tr("Se reconnecter", "Sign in again"))
            .on_click(cx.listener(|this, _, window, cx| this.greet(Step::Browser, window, cx)));
        let profile = small("change-profile", tr("Changer de profil", "Change profile"))
            .on_click(cx.listener(|this, _, window, cx| this.change_profile(window, cx)));
        Some(vec![
            Line {
                name: host(&server).into(),
                note: Some(state.into()),
                control: Some(div().flex_none().flex().gap(px(8.)).child(change).child(leave).into_any_element()),
            },
            Line {
                name: tr("Compte", "Account").into(),
                note: Some(who.into()),
                control: Some(div().flex_none().flex().gap(px(8.)).child(profile).child(again).into_any_element()),
            },
        ])
    }

    /// What the server may have more.
    pub(super) fn extra_lines(&self, cx: &mut Context<Self>) -> Vec<Line> {
        vec![
            Line {
                name: tr("Collections du serveur", "Server collections").into(),
                note: Some(tr("À côté de celles de Bunker", "Next to the ones Bunker makes").into()),
                control: Some(self.collections_switch(cx)),
            },
            Line {
                name: tr("Scores de Rotten Tomatoes", "Rotten Tomatoes scores").into(),
                note: Some(tr("Avec le plugin MDBList de Silo", "From Silo’s MDBList plugin").into()),
                control: Some(self.extra_control(0, self.setup.ratings, RATINGS_GUIDE, cx)),
            },
            Line {
                name: tr("Demandes", "Requests").into(),
                note: Some(tr("Avec Sonarr et Radarr", "Through Sonarr and Radarr").into()),
                control: Some(self.extra_control(1, self.setup.requests, REQUESTS_GUIDE, cx)),
            },
        ]
    }

    /// The playlists, then the guides, then a button to add one.
    pub(super) fn channel_lines(&self, cx: &mut Context<Self>) -> Vec<Line> {
        let (listed, says) = match &self.live {
            Some(live) => (live.read(cx).listed(), live.read(cx).says()),
            None => Default::default(),
        };
        let none = listed.is_empty();
        let mut lines: Vec<Line> = listed
            .into_iter()
            .map(|one| {
                let id = one.id;
                let change = (!one.guide).then(|| {
                    small(("change-list", id as usize), tr("Modifier", "Change")).on_click(cx.listener(
                        move |this, _, window, cx| {
                            if let Some(live) = this.live.clone() {
                                live.update(cx, |live, cx| live.open_change(id, window, cx));
                            }
                        },
                    ))
                });
                let remove = self.careful(
                    format!("remove-list-{id}"),
                    tr("Supprimer", "Remove"),
                    cx.listener(move |this, (): &(), _, cx| {
                        this.sure = None;
                        if let Some(live) = this.live.clone() {
                            live.update(cx, |live, cx| live.forget(id, cx));
                        }
                    }),
                    cx,
                );
                Line {
                    name: one.name,
                    note: Some(one.about.into()),
                    control: Some(
                        div().flex_none().flex().gap(px(8.)).children(change).child(remove).into_any_element(),
                    ),
                }
            })
            .collect();
        let add = small("add-list", tr("Ajouter", "Add")).on_click(cx.listener(|this, _, window, cx| {
            if let Some(live) = this.make_live(window, cx) {
                live.update(cx, |live, cx| live.open_form(window, cx));
            }
        }));
        let note = match says {
            Some((text, _)) => text,
            None if none => tr("Aucune pour l’instant", "None yet").into(),
            None => tr("Un lien, un fichier ou des identifiants Xtream", "A link, a file or an Xtream login").into(),
        };
        lines.push(Line {
            name: tr("Ajouter une liste de chaînes", "Add a playlist").into(),
            note: Some(note),
            control: Some(add.into_any_element()),
        });
        lines
    }

    pub(super) fn over_lines(&self, cx: &mut Context<Self>) -> Vec<Line> {
        let start = small("start-over", tr("Recommencer…", "Start over…"))
            .text_color(night::warning())
            .on_click(cx.listener(|this, _, window, cx| this.ask_over(window, cx)));
        let note =
            tr("Supprime tout de ce PC et relance l’installation", "Removes it all from this PC and runs the setup");
        vec![Line {
            name: tr("Recommencer à zéro", "Start over").into(),
            note: Some(note.into()),
            control: Some(start.into_any_element()),
        }]
    }

    /// A button that has to be pressed twice.
    fn careful(
        &self,
        id: impl Into<SharedString>,
        label: &'static str,
        act: impl Fn(&(), &mut Window, &mut gpui::App) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let id: SharedString = id.into();
        if self.sure.as_ref() == Some(&id) {
            return small(id, tr("Vraiment ?", "Really remove?"))
                .text_color(night::warning())
                .on_click(move |_, window, cx| act(&(), window, cx));
        }
        small(id.clone(), label).on_click(cx.listener(move |this, _, _, cx| {
            this.sure = Some(id.clone());
            cx.notify();
        }))
    }

    // ---- starting over -------------------------------------------------------------------

    fn ask_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let word = cx.new(|cx| TextField::new(word(), cx));
        window.focus(&word.focus_handle(cx), cx);
        self._subscriptions.push(cx.observe(&word, |_, _, cx| cx.notify()));
        self.over = Some(Over { word });
        cx.notify();
    }

    /// What was set up, as it will be gone.
    fn what_goes(&self, cx: &Context<Self>) -> Vec<(String, String)> {
        let account = self.backend.as_ref().and_then(|b| b.account.as_ref());
        let mut all = Vec::new();
        if let Some(server) = account.and_then(|a| silo::Url::parse(a.server.as_ref()?).ok()) {
            let who = account.and_then(|a| a.profile.as_ref()).map(|p| p.name.clone()).unwrap_or_default();
            all.push((tr("Connexion à Silo", "Silo sign-in").to_owned(), format!("{}, {who}", host(&server))));
        }
        let lists = self.live.as_ref().map(|live| live.read(cx).names()).unwrap_or_default();
        if !lists.is_empty() {
            let more = tr("avec favoris et chaînes cachées", "with favourites and hidden channels");
            all.push((tr("Listes de chaînes", "Playlists").to_owned(), format!("{}, {more}", lists.join(", "))));
        }
        all.push((
            tr("Sport", "Sport").to_owned(),
            tr("Les équipes et ligues suivies", "The teams and leagues you follow").to_owned(),
        ));
        if !self.settings.folders.is_empty() {
            let names = self.settings.folders.iter().map(|f| f.display().to_string()).collect::<Vec<_>>().join(", ");
            all.push((tr("Dossiers suivis", "Folders Bunker looks in").to_owned(), names));
        }
        all.push((
            tr("Réglages", "Settings").to_owned(),
            format!("{}, {}", self.settings.scheme().name(), tr("lecture, image, son", "playback, picture, sound")),
        ));
        all
    }

    fn over_typed(&self, cx: &gpui::App) -> bool {
        self.over.as_ref().is_some_and(|over| over.word.read(cx).text().trim() == word())
    }

    /// Everything that was set up on this PC goes, and the setup of the first launch comes back.
    fn start_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.over_typed(cx) {
            return;
        }
        (self.over, self.sure) = (None, None);
        if self.playing.is_some() {
            self.close_film(window, cx);
        }
        // The channels and the matches are in files that only this opens.
        if let Some(live) = self.live.take() {
            live.update(cx, |live, cx| live.leave(window, cx));
        }
        self.front.airing = None;
        if let Some(file) = self.backend.as_ref().map(|b| b.channels_file()) {
            for name in [file.clone(), file.with_file_name("matches.db")] {
                for end in ["", "-wal", "-shm", "-journal"] {
                    let mut path = name.clone().into_os_string();
                    path.push(end);
                    match std::fs::remove_file(&path) {
                        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                            log::error!("a file cannot be removed: {error}");
                        }
                        _ => {}
                    }
                }
            }
        }
        self.make_airing(window, cx);
        self.forget_key_of_tmdb(cx);
        let reduced = std::env::var_os("BUNKER_REDUCE_MOTION").is_some();
        self.set(|s| *s = Settings { reduced, setting_up: true, ..Default::default() }, window, cx);
        self.tell_folders();
        self.hello.address.update(cx, |field, cx| field.set_text("", cx));
        self.setup = Default::default();
        if self.client().is_some() {
            // It asks for a server once the session is over.
            self.sign_out(window, cx);
        } else {
            if let Some(backend) = &mut self.backend {
                backend.forget();
            }
            self.begin_setup(window, cx);
        }
    }

    // ---- over the page -------------------------------------------------------------------

    fn sources_form(&self, cx: &gpui::App) -> bool {
        self.on_sources() && self.live.as_ref().is_some_and(|live| live.read(cx).has_form())
    }

    /// Returns whether something is over the page, which has all the keys.
    pub(super) fn sources_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let form = self.sources_form(cx);
        if !form && self.over.is_none() {
            return false;
        }
        let stroke = &event.keystroke;
        let typing = match (&self.over, &self.live) {
            (Some(over), _) => over.word.focus_handle(cx).is_focused(window),
            (None, Some(live)) => live.read(cx).typing(window, cx),
            _ => false,
        };
        match stroke.key.as_str() {
            "tab" if stroke.modifiers.shift => window.focus_prev(cx),
            "tab" => window.focus_next(cx),
            "escape" => self.close_over(window, cx),
            "enter" if typing && self.over.is_some() => self.start_over(window, cx),
            "enter" if typing => {
                if let Some(live) = self.live.clone() {
                    live.update(cx, |live, cx| live.send_form(cx));
                }
            }
            // The rest is for the fields and the buttons, and none of it for the page behind.
            _ => return true,
        }
        cx.stop_propagation();
        cx.notify();
        true
    }

    fn close_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.over.take().is_none()
            && let Some(live) = self.live.clone()
        {
            live.update(cx, |live, cx| live.close_form(window, cx));
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The form of a playlist, or the question before starting over.
    pub(super) fn sources_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let inside = match (&self.over, &self.live) {
            (Some(over), _) => self.over_card(over, cx),
            (None, Some(live)) if self.sources_form(cx) => {
                live.clone().update(cx, |live, cx| live.form_card(window, cx))?
            }
            _ => return None,
        };
        Some(self.over_page(inside, cx.listener(|this, _, window, cx| this.close_over(window, cx)), window, cx))
    }

    /// Something to answer over the page, which is dark behind. `leave` is for a click beside it.
    pub(super) fn over_page(
        &self,
        inside: AnyElement,
        leave: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (shown, away) = use_opening("sources", 14., window, cx);
        let behind = div().id("sources-behind").absolute().inset_0().bg(night::shade(0.55)).occlude();
        div()
            .absolute()
            .inset_0()
            .opacity(shown)
            .child(behind.on_click(leave))
            .child(
                div().absolute().inset_0().flex().items_center().justify_center().child(
                    div()
                        .relative()
                        .top(px(away))
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(inside),
                ),
            )
            .into_any_element()
    }

    fn over_card(&self, over: &Over, cx: &mut Context<Self>) -> AnyElement {
        let sure = self.over_typed(cx);
        let goes = self.what_goes(cx).into_iter().map(|(name, what)| {
            div()
                .py(px(10.))
                .border_t_1()
                .border_color(night::line())
                .child(div().medium(14.5).font_weight(FontWeight::SEMIBOLD).text_color(night::ink()).child(name))
                .child(div().body(13.5).text_color(night::muted()).child(what))
        });
        let goes: Vec<_> = goes.collect();
        let text = tr(
            "Tout ceci est supprimé de ce PC, et l’installation reprend du début. Tu ne pourras pas revenir en arrière.",
            "This is removed from this PC, and the setup starts from the beginning. It can’t be undone.",
        );
        let stays = tr(
            "Ton serveur Silo garde ta progression et tes titres. Tes fichiers vidéo ne sont pas touchés.",
            "Your Silo server keeps your progress and saved titles. Your video files aren’t touched.",
        );
        let ask = match crate::i18n::french() {
            true => format!("Écris {} pour confirmer", word()),
            false => format!("Type {} to confirm", word()),
        };
        div()
            .w(px(460.))
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .rounded(px(20.))
            .bg(night::card())
            .child(div().section().text_color(night::ink()).child(tr("Recommencer à zéro ?", "Start over?")))
            .child(div().body(14.5).text_color(night::muted()).child(text))
            .child(div().border_b_1().border_color(night::line()).children(goes))
            .child(div().body(13.5).text_color(night::muted()).child(stays))
            .child(div().medium(13.5).font_weight(FontWeight::SEMIBOLD).text_color(night::ink()).child(ask))
            .child(
                div()
                    .h(px(46.))
                    .px(px(14.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(if sure { night::warning() } else { night::control() })
                    .bg(night::bg())
                    .medium(15.)
                    .text_color(night::ink())
                    .child(over.word.clone()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        small("over-cancel", tr("Annuler", "Cancel"))
                            .on_click(cx.listener(|this, _, window, cx| this.close_over(window, cx))),
                    )
                    .child(
                        plain("over-delete", tr("Tout supprimer", "Delete and start over"))
                            .when(sure, |d| {
                                d.bg(night::live())
                                    .text_color(night::on_live())
                                    .on_click(cx.listener(|this, _, window, cx| this.start_over(window, cx)))
                            })
                            .when(!sure, |d| d.bg(night::control()).opacity(0.45).cursor_default()),
                    ),
            )
            .into_any_element()
    }
}
