//! Saving what was set up to a file, and bringing it back: from the settings, or from the first question of the setup.

use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, KeyDownEvent, SharedString, Window, div, px};
use ui::night;
use ui::theme::Type;

use super::Screen;
use super::hello::host;
use super::settings::Line;
use super::setup::{plain, small};
use crate::backup::{Backup, Files, Wrong};
use crate::i18n::{count, tr};
use crate::live::look::toggle;
use crate::report::{self, Fault};
use crate::settings::{Mode, Settings};

/// What is over the page.
pub(super) enum Panel {
    Save { backup: Box<Backup>, logins: bool, trouble: bool, busy: bool },
    Restore { backup: Box<Backup>, trouble: Option<Fault>, busy: bool },
    Said { title: &'static str, text: Vec<String> },
}

/// What is in a backup, for people.
fn inside(backup: &Backup) -> Vec<(&'static str, String)> {
    let mut all = Vec::new();
    let lists = || backup.playlists.iter().filter(|one| !one.is_guide());
    let names: Vec<_> = lists().map(|one| one.name.clone()).collect();
    if !names.is_empty() {
        let mut what = names.join(", ");
        let stars = lists().map(|one| one.favourites.len()).sum();
        if stars > 0 {
            what += &format!(", {}", count(stars, ("favori", "favourite"), ("favoris", "favourites")));
        }
        if lists().any(|one| one.is_arranged()) {
            what += tr(", chaînes cachées et ordre", ", hidden channels and order");
        }
        all.push((tr("Listes de chaînes", "Playlists"), what));
    }
    let (teams, leagues) = (backup.sport.teams.len(), backup.sport.leagues.len());
    if teams + leagues > 0 {
        let teams = (teams > 0).then(|| count(teams, ("équipe", "team"), ("équipes", "teams")));
        let leagues = (leagues > 0).then(|| count(leagues, ("ligue", "league"), ("ligues", "leagues")));
        all.push((tr("Sport", "Sport"), teams.into_iter().chain(leagues).collect::<Vec<_>>().join(", ")));
    }
    if let Some(server) = backup.server.as_ref().and_then(|server| silo::Url::parse(server).ok()) {
        let what = format!("{}, {}", host(&server), tr("sans ta connexion", "without your sign-in"));
        all.push((tr("Serveur Silo", "Silo server"), what));
    }
    let settings = backup.settings(&Settings::default(), &[]);
    let mode = match settings.mode {
        Mode::Auto => "Auto",
        Mode::Dark => tr("sombre", "dark"),
        Mode::Light => tr("clair", "light"),
    };
    let what =
        format!("{} ({mode}), {}", settings.scheme().name(), tr("lecture, image, son", "playback, picture, sound"));
    all.push((tr("Réglages", "Settings"), what));
    all
}

fn words(text: impl Into<SharedString>) -> gpui::Div {
    div().body(14.).text_color(night::muted()).child(text.into())
}

impl Screen {
    pub(super) fn backup_lines(&self, cx: &mut Context<Self>) -> Vec<Line> {
        let save = small("backup-save", tr("Sauvegarder…", "Back up…"))
            .on_click(cx.listener(|this, _, window, cx| this.prepare_backup(window, cx)));
        let restore = small("backup-open", tr("Choisir un fichier…", "Choose file…"))
            .on_click(cx.listener(|this, _, window, cx| this.choose_backup(window, cx)));
        vec![
            Line {
                name: tr("Sauvegarder", "Back up").into(),
                note: Some(
                    tr("Listes, favoris, équipes et réglages", "Playlists, favourites, teams and settings").into(),
                ),
                control: Some(save.into_any_element()),
            },
            Line {
                name: tr("Restaurer", "Restore").into(),
                note: Some(tr("Depuis un fichier de sauvegarde", "From a backup file").into()),
                control: Some(restore.into_any_element()),
            },
        ]
    }

    fn backup_files(&self) -> Option<Files> {
        self.backend.as_ref().map(|backend| Files::of(backend.channels_file()))
    }

    // ---- saving --------------------------------------------------------------------------

    fn prepare_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = self.backup_files() else { return };
        let settings = self.settings.clone();
        let server = self.backend.as_ref().and_then(|b| b.account.as_ref()?.server.clone());
        let made = cx.background_executor().spawn(async move { Backup::make(&files, &settings, server.as_deref()) });
        cx.spawn_in(window, async move |this, cx| {
            let made = made.await;
            _ = this.update_in(cx, |this, window, cx| match made {
                Ok(backup) => {
                    let save = Panel::Save { backup: backup.into(), logins: true, trouble: false, busy: false };
                    this.show_backup(save, window, cx);
                }
                Err(error) => {
                    log::error!("no backup: {error}");
                    let text = tr("La sauvegarde n’a pas pu être préparée.", "The backup could not be made.");
                    this.fail(Fault::new(text), cx);
                }
            });
        })
        .detach();
    }

    fn show_backup(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        self.backup = Some(panel);
        window.focus(&self.backup_focus, cx);
        cx.notify();
    }

    fn choose_where(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Panel::Save { backup, .. }) = &self.backup else { return };
        let home = std::env::home_dir().unwrap_or_default();
        let documents = Some(home.join("Documents")).filter(|dir| dir.is_dir());
        let chosen = cx.prompt_for_new_path(&documents.unwrap_or(home), Some(&backup.name()));
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            _ = this.update_in(cx, |this, window, cx| match chosen {
                Ok(Ok(Some(file))) => this.save_backup(file, window, cx),
                Ok(Err(error)) => {
                    log::warn!("no window to choose a file: {error}");
                    this.no_chooser(cx);
                }
                _ => {}
            });
        })
        .detach();
    }

    fn no_chooser(&mut self, cx: &mut Context<Self>) {
        self.fail(Fault::new(tr("Le choix de fichier ne s’ouvre pas.", "The file chooser does not open.")), cx);
    }

    pub(super) fn save_backup(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Panel::Save { backup, logins, trouble, busy }) = &mut self.backup else { return };
        (*trouble, *busy) = (false, true);
        let backup = if *logins { (**backup).clone() } else { (**backup).clone().without_logins() };
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let logins = *logins;
        let written = cx.background_executor().spawn(async move { backup.write(&file) });
        cx.spawn_in(window, async move |this, cx| {
            let written = written.await;
            _ = this.update_in(cx, |this, window, cx| {
                match written {
                    Ok(()) => {
                        let private = tr(
                            "Elle contient les accès à tes listes : ne la partage pas.",
                            "It can open your playlists, so don’t share it.",
                        );
                        let text = [Some(name), logins.then(|| private.to_owned())].into_iter().flatten().collect();
                        let title = tr("Sauvegarde enregistrée", "Backup saved");
                        this.show_backup(Panel::Said { title, text }, window, cx);
                    }
                    Err(error) => {
                        log::error!("the backup cannot be written: {error}");
                        if let Some(Panel::Save { trouble, busy, .. }) = &mut this.backup {
                            (*trouble, *busy) = (true, false);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ---- restoring -----------------------------------------------------------------------

    pub(super) fn choose_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Choisir", "Choose").into()),
        };
        let chosen = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, cx| {
            let chosen = chosen.await;
            _ = this.update_in(cx, |this, window, cx| match chosen {
                Ok(Ok(Some(files))) => {
                    if let Some(file) = files.first() {
                        this.open_backup(file, window, cx);
                    }
                }
                Ok(Err(error)) => {
                    log::warn!("no window to choose a file: {error}");
                    this.no_chooser(cx);
                }
                _ => {}
            });
        })
        .detach();
    }

    /// Shows what is in a file, before anything changes.
    pub(super) fn open_backup(&mut self, file: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let file = file.to_owned();
        let read = cx.background_executor().spawn(async move { Backup::read(&file) });
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            _ = this.update_in(cx, |this, window, cx| {
                let panel = match read {
                    Ok(backup) => Panel::Restore { backup: backup.into(), trouble: None, busy: false },
                    Err(wrong) => {
                        let text = match wrong {
                            Wrong::Unreadable => tr("Le fichier ne se lit pas.", "The file could not be read."),
                            Wrong::NotOne => tr(
                                "Ce fichier n’est pas une sauvegarde de Bunker, ou il est abîmé.",
                                "This file isn’t a Bunker backup, or it is damaged.",
                            ),
                            Wrong::TooNew => tr(
                                "Elle vient d’une version plus récente. Mets Bunker à jour, puis réessaie.",
                                "It comes from a newer version. Update Bunker, then try again.",
                            ),
                        };
                        let title = tr("Rien n’a été restauré", "Nothing was restored");
                        Panel::Said { title, text: vec![text.to_owned()] }
                    }
                };
                this.show_backup(panel, window, cx);
            });
        })
        .detach();
    }

    fn restore_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = self.backup_files() else { return };
        let Some(Panel::Restore { backup, trouble, busy }) = &mut self.backup else { return };
        if std::mem::replace(busy, true) {
            return;
        }
        *trouble = None;
        let backup = backup.clone();
        // The channels are read again from the start: what this knows of them is over.
        if let Some(live) = self.live.take() {
            live.update(cx, |live, cx| live.leave(window, cx));
        }
        let work = backup.clone();
        let done = cx.background_executor().spawn(async move { work.restore(&files) });
        cx.spawn_in(window, async move |this, cx| {
            let done = done.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.make_live(window, cx);
                this.make_airing(window, cx);
                match done {
                    Ok(lost) => this.restored(&backup, lost, window, cx),
                    Err(error) => {
                        log::error!("the backup was not restored: {error}");
                        let text = tr("La restauration a échoué. Réessaie.", "It could not be restored. Try again.");
                        if let Some(Panel::Restore { trouble, busy, .. }) = &mut this.backup {
                            (*trouble, *busy) = (Some(Fault::new(text)), false);
                        }
                    }
                }
                this.changed(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn restored(&mut self, backup: &Backup, lost: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let settings = backup.settings(&self.settings, self.settings_page.browsers());
        self.set(|s| *s = settings, window, cx);
        self.tell_folders();
        self.arrange(cx);
        // Nobody is signed out. Without a server, the one of the backup only waits for its sign-in.
        let server = backup.server.clone().filter(|_| !self.is_known());
        if let Some(server) = &server {
            self.hello.address.update(cx, |field, cx| field.set_text(server.clone(), cx));
        }
        self.backup = None;
        if self.setup.on {
            return self.setup_restored(server.is_some(), !lost.is_empty(), window, cx);
        }
        let mut text = Vec::new();
        if !lost.is_empty() {
            let names = lost.join(", ");
            text.push(match crate::i18n::french() {
                true => format!("Il manque le lien, le fichier ou les identifiants de : {names}. Modifie-les ici."),
                false => format!("Still needs its link, file or login: {names}. Press Change next to it."),
            });
        }
        if server.is_some() {
            text.push(
                tr("Connecte-toi à Silo pour retrouver tes films.", "Sign in to Silo to get your films back.").into(),
            );
        }
        if text.is_empty() {
            text.push(tr("Tout est revenu.", "Everything is back.").into());
        }
        self.show_backup(Panel::Said { title: tr("Sauvegarde restaurée", "Backup restored"), text }, window, cx);
    }

    // ---- over the page -------------------------------------------------------------------

    /// Returns whether something is over the page, which has all the keys.
    pub(super) fn backup_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.backup.is_none() {
            return false;
        }
        match event.keystroke.key.as_str() {
            // What is behind keeps its buttons, and none of them is for now.
            "tab" => {
                match event.keystroke.modifiers.shift {
                    true => window.focus_prev(cx),
                    false => window.focus_next(cx),
                }
                if !self.backup_focus.contains_focused(window, cx) {
                    window.focus(&self.backup_focus, cx);
                }
            }
            "escape" => self.close_backup(window, cx),
            // A button that has the keyboard answers by itself.
            "enter" if self.backup_focus.is_focused(window) => self.backup_do(window, cx),
            _ => return true,
        }
        cx.stop_propagation();
        cx.notify();
        true
    }

    /// The main button.
    fn backup_do(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.backup {
            Some(Panel::Save { busy: false, .. }) => self.choose_where(window, cx),
            Some(Panel::Restore { .. }) => self.restore_backup(window, cx),
            Some(Panel::Said { .. }) => self.close_backup(window, cx),
            _ => {}
        }
    }

    pub(super) fn close_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.backup, Some(Panel::Save { busy: true, .. } | Panel::Restore { busy: true, .. })) {
            return;
        }
        self.backup = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn backup_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let card = self.backup_card(self.backup.as_ref()?, cx);
        Some(self.over_page(card, cx.listener(|this, _, window, cx| this.close_backup(window, cx)), window, cx))
    }

    fn backup_card(&self, panel: &Panel, cx: &mut Context<Self>) -> AnyElement {
        let list = |backup: &Backup| {
            let all = inside(backup).into_iter().map(|(name, what)| {
                div()
                    .py(px(10.))
                    .border_t_1()
                    .border_color(night::line())
                    .child(div().medium(14.5).font_weight(FontWeight::SEMIBOLD).text_color(night::ink()).child(name))
                    .child(words(what))
            });
            div().border_b_1().border_color(night::line()).children(all.collect::<Vec<_>>())
        };
        let wrong = |text: SharedString| div().medium(14.).text_color(night::warning()).child(text);
        let (title, parts, main, busy) = match panel {
            Panel::Save { backup, logins, trouble, busy } => {
                let on = *logins;
                let name = tr("Liens et mots de passe des listes", "Playlist links and passwords");
                let about = match on {
                    true => tr(
                        "Dans le fichier, en clair. Qui l’ouvre peut utiliser tes listes : garde-le pour toi.",
                        "They go in the file as plain text. Anyone who opens it can use your playlists, so keep it private.",
                    ),
                    false => tr(
                        "Pas dans le fichier. Tu les redonneras après la restauration.",
                        "Left out of the file. You’ll enter them again after restoring.",
                    ),
                };
                let switch = div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .medium(14.5)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(night::ink())
                                    .child(name),
                            )
                            .child(words(about)),
                    )
                    .child(toggle("backup-logins", "backup-logins", name, on).p(px(6.)).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(Panel::Save { logins, busy: false, .. }) = &mut this.backup {
                                *logins = !*logins;
                                cx.notify();
                            }
                        },
                    )));
                let never = tr(
                    "Ta connexion à Silo n’y est jamais : tu te reconnecteras.",
                    "Your Silo sign-in is never in the file. You’ll sign in again.",
                );
                let mut parts = vec![list(backup)];
                if backup.playlists.iter().any(|one| !one.is_guide()) {
                    parts.push(switch);
                }
                if backup.server.is_some() {
                    parts.push(words(never));
                }
                if *trouble {
                    let text = tr(
                        "Impossible d’écrire ici. Choisis un autre endroit.",
                        "It can’t be saved there. Choose another place.",
                    );
                    parts.push(wrong(text.into()));
                }
                (tr("Sauvegarder Bunker", "Back up Bunker"), parts, tr("Enregistrer…", "Save…"), *busy)
            }
            Panel::Restore { backup, trouble, busy } => {
                let mut parts = vec![list(backup)];
                if !self.setup.on {
                    parts.push(words(tr(
                        "Remplace les listes, les équipes et les réglages de ce PC. Tu restes connecté à Silo.",
                        "This replaces the playlists, teams and settings on this PC. You stay signed in to Silo.",
                    )));
                }
                if !backup.logins && backup.playlists.iter().any(|one| !one.is_guide()) {
                    parts.push(words(tr(
                        "Les liens et mots de passe des listes n’y sont pas : tu les redonneras ensuite.",
                        "It has no playlist links or passwords, so you’ll enter those next.",
                    )));
                }
                parts.extend(trouble.clone().map(|fault| {
                    wrong(fault.said().into()).flex().gap(px(10.)).child(report::link("report-restore", fault))
                }));
                let title = tr("Restaurer cette sauvegarde ?", "Restore this backup?");
                (title, parts, tr("Restaurer", "Restore"), *busy)
            }
            Panel::Said { title, text } => {
                (*title, text.iter().map(|text| words(text.clone())).collect(), tr("OK", "OK"), false)
            }
        };
        let asks = !matches!(panel, Panel::Said { .. });
        let cancel = asks.then(|| {
            small("backup-cancel", tr("Annuler", "Cancel"))
                .on_click(cx.listener(|this, _, window, cx| this.close_backup(window, cx)))
        });
        let main = plain("backup-do", main)
            .bg(night::accent())
            .text_color(night::on_accent())
            .when(busy, |d| d.opacity(0.6).cursor_default())
            .when(!busy, |d| d.on_click(cx.listener(|this, _, window, cx| this.backup_do(window, cx))));
        div()
            .track_focus(&self.backup_focus)
            .w(px(460.))
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .rounded(px(20.))
            .bg(night::card())
            .child(div().section().text_color(night::ink()).child(title))
            .children(parts)
            .child(div().mt(px(4.)).flex().justify_end().gap(px(8.)).children(cancel).child(main))
            .into_any_element()
    }
}
