//! The settings: a list of sections on the left, their lines on the right. Each one acts at once.

use std::collections::HashMap;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{AnyElement, Context, SharedString, Task, Window, div, px};
use library::{Folder, Goes, Kind};
use player::{AudioDevice, Player, PlayerConfig};
use serde_json::Value;
use silo::settings::{AUDIO_LANGUAGE, SUBTITLE_MODE};
use silo::types::EffectiveSettingValue;
use ui::theme::{MONO, Type, theme};
use ui::{Button, Look, Segments, Theme, Toggle, night};

use super::Screen;
use super::front::EDGE;
use super::hello::Step;
use super::knobs::On;
use crate::data::{capital, language};
use crate::i18n::{count, tr};
use crate::knob::{Knob, PICTURE, STYLE};
use crate::live::look::press;
use crate::report;
use crate::settings::{AHEAD, MULTIVIEW, NEXT, Settings, Show};
use crate::update::{self, Update, Way};

const SECTIONS: [(&str, &str); 9] = [
    ("Lecture", "Playback"),
    ("Image", "Picture"),
    ("Son", "Sound"),
    ("Sous-titres", "Subtitles"),
    ("Serveur et listes", "Servers and playlists"),
    ("Apparence", "Appearance"),
    ("Raccourcis", "Shortcuts"),
    ("À propos", "About"),
    ("Notifications", "Notifications"),
];
/// The order they are shown in.
const ORDER: [usize; 9] = [SOURCES, 0, 1, 2, 3, NOTICES, APPEARANCE, 6, ABOUT];
pub(super) const SOUND: usize = 2;
pub(crate) const SUBTITLES: usize = 3;
pub(super) const SOURCES: usize = 4;
const APPEARANCE: usize = 5;
const ABOUT: usize = 7;
const NOTICES: usize = 8;
/// Between the output of the sound and its language.
const HEARING: [Knob; 4] = [Knob::Raw, Knob::Night, Knob::Voices, Knob::AudioDelay];
/// Longest choice shown on one line.
const CHOICE_W: f32 = 520.;
const PLAYBACK: usize = 0;
/// Widest the cards are.
const WIDTH: f32 = 900.;

/// What the user agrees to when a browser is chosen.
const TRAILERS: [(&str, &str); 3] = [
    (
        "Bunker lit les bandes-annonces avec yt-dlp, que YouTube refuse parfois sans connexion. Choisissez le \
         navigateur où vous êtes connecté : yt-dlp s’en sert seulement quand YouTube refuse. La bande-annonce est \
         cherchée une fois par titre, après trois secondes sur sa page, même si vous ne la regardez pas.",
        "Bunker plays trailers through yt-dlp, which YouTube sometimes refuses without a sign-in. Choose the browser \
         where you are signed in: yt-dlp uses it only when YouTube refuses. So that it starts \
         sooner, each trailer is looked up once, after three seconds on the page of its title, even if you do not \
         play it.",
    ),
    (
        "yt-dlp peut alors lire tous les cookies de ce navigateur, sur ce PC. Bunker ne les lit pas et ne les garde \
         pas. YouTube peut limiter un compte utilisé ainsi : un compte à part est plus sûr.",
        "This lets yt-dlp read all the cookies of that browser, on this PC. Bunker does not read or keep them. YouTube \
         may restrict an account used this way, so a spare one is safer.",
    ),
    (
        "Pour Chrome, Helium et les navigateurs semblables, yt-dlp a aussi besoin du paquet python-secretstorage.",
        "For Chrome, Helium and similar browsers, yt-dlp also needs the python-secretstorage package.",
    ),
];

/// What happens after the button.
const REPORTS: (&str, &str) = (
    "Un rapport s’ouvre sur GitHub dans ton navigateur, avec la version de Bunker, ta distribution, ton bureau et ta \
     carte graphique. Rien n’est publié avant que tu l’envoies. Les listes, adresses et identifiants n’y sont jamais.",
    "A report opens on GitHub in your browser, with your Bunker version, distro, desktop and graphics card filled in. \
     Nothing is posted until you submit it. Bunker never adds your playlists, addresses or logins.",
);

/// What the settings page needs besides the settings themselves.
pub(super) struct Page {
    /// Writes one after the other: an old one must not land last.
    saving: Task<()>,
    /// Outputs of the sound, once read.
    pub outputs: Vec<AudioDevice>,
    /// The browsers of this PC, as yt-dlp names them and by name.
    browsers: Vec<(&'static str, &'static str)>,
    pub way: Way,
    /// Changes on their way to the server, and what is wanted in the end. What it says meanwhile is older.
    pub habits: HashMap<&'static str, Value>,
    /// When the last of them ended.
    sent: Option<Instant>,
    pub scroll: gpui::ScrollHandle,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            saving: Task::ready(()),
            outputs: Vec::new(),
            habits: HashMap::new(),
            sent: None,
            browsers: crate::browsers::here(),
            way: update::way(),
            scroll: gpui::ScrollHandle::new(),
        }
    }
}

impl Page {
    pub fn browsers(&self) -> &[(&'static str, &'static str)] {
        &self.browsers
    }
}

#[cfg(test)]
impl Page {
    pub fn settled(&self) -> bool {
        self.habits.is_empty()
    }
}

pub(super) struct Line {
    pub name: SharedString,
    pub note: Option<SharedString>,
    pub control: Option<AnyElement>,
}

type Change = fn(&mut Settings, usize);

fn title(name: &'static str) -> gpui::Div {
    div().heading(18., "Geist T18").text_color(night::ink()).child(name)
}

fn card(lines: Vec<Line>) -> gpui::Div {
    let lines = lines.into_iter().enumerate().map(|(i, line)| {
        div()
            .min_h(px(62.))
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(20.))
            .when(i > 0, |d| d.border_t_1().border_color(night::line()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium(15.).text_color(night::ink()).truncate().child(line.name))
                    .children(line.note.map(|n| div().body(13.5).text_color(night::muted()).truncate().child(n))),
            )
            .children(line.control)
    });
    div().px(px(18.)).py(px(4.)).rounded(px(16.)).bg(night::card()).children(lines.collect::<Vec<_>>())
}

/// Takes a habit as the server writes it. What is not known here changes nothing.
fn apply_habit(settings: &mut Settings, key: &str, value: &Value) {
    match key {
        // Two names of the language the film was made in.
        AUDIO_LANGUAGE => {
            let code = value.as_str().filter(|code| !matches!(*code, "" | "original" | "x-silo-original"));
            settings.audio = code.map(str::to_owned);
        }
        SUBTITLE_MODE => settings.subtitles = value.as_str().and_then(Show::from_mode).unwrap_or(settings.subtitles),
        _ => {}
    }
}

fn habit(settings: &Settings, key: &str) -> Value {
    match key {
        AUDIO_LANGUAGE => settings.audio.clone().into(),
        _ => settings.subtitles.mode().into(),
    }
}

impl Screen {
    /// Makes the window look as the settings say.
    pub(super) fn dress(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (scheme, light) = (self.settings.scheme(), self.settings.is_light(self.daylight));
        night::wear(scheme, light);
        cx.set_global(Theme::of(scheme.palette(light)));
        cx.set_reduce_motion(self.settings.reduced || self.calm);
        window.set_zoom(self.settings.zoom(), cx);
    }

    /// The desktop asks for less motion, or no longer does.
    pub fn calm_down(&mut self, calm: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.calm = calm;
        self.dress(window, cx);
        cx.notify();
    }

    /// The desktop is light, or dark.
    pub fn desktop_is(&mut self, light: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.daylight = light;
        self.dress(window, cx);
        // The channels are drawn apart.
        cx.refresh_windows();
    }

    /// Changes the settings: what they decide follows, and they are written.
    pub(super) fn set(&mut self, change: impl FnOnce(&mut Settings), window: &mut Window, cx: &mut Context<Self>) {
        change(&mut self.settings);
        self.dress(window, cx);
        self.state.fill = self.settings.fill;
        self.dress_film();
        self.save_settings(cx);
        self.changed(cx);
    }

    pub(super) fn save_settings(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.backend.as_ref().map(|b| b.settings_file()) else { return };
        let settings = self.settings.clone();
        let before = std::mem::replace(&mut self.settings_page.saving, Task::ready(()));
        self.settings_page.saving = cx.background_executor().spawn(async move {
            before.await;
            if let Err(error) = settings.save(&file) {
                log::error!("the settings cannot be written: {error}");
            }
        });
    }

    /// Asks whether a newer version is out, soon after the app opens and then once a day.
    pub(super) fn watch_updates(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let mut wait = update::FIRST;
            loop {
                cx.background_executor().timer(wait).await;
                wait = update::AGAIN;
                let asked = this.update(cx, |this, cx| {
                    if this.settings.updates {
                        this.look_for_update(cx);
                    }
                });
                if asked.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn look_for_update(&self, cx: &mut Context<Self>) {
        let before = Update::get(cx);
        let Some(backend) = self.backend.as_ref().filter(|_| !before.is_busy()) else { return };
        let asked = backend.run(async {
            match feeds::fetch::client() {
                Ok(client) => update::look(&client, update::RELEASES).await,
                Err(_) => Update::Failed,
            }
        });
        self.say_update(Update::Asking, cx);
        cx.spawn(async move |this, cx| {
            let found = match (asked.await.unwrap_or(Update::Failed), before) {
                // What was found stays true without a network.
                (Update::Failed, before) if before.version().is_some() => before,
                (found, _) => found,
            };
            _ = this.update(cx, |this, cx| this.say_update(found, cx));
        })
        .detach();
    }

    fn say_update(&self, update: Update, cx: &mut Context<Self>) {
        cx.set_global(update);
        // The menu is also next to the channels, which are drawn apart.
        cx.refresh_windows();
    }

    fn install_update(&self, cx: &mut Context<Self>) {
        let update = Update::get(cx);
        let Some(version) = update.version().filter(|_| !update.is_busy()).map(str::to_owned) else { return };
        let Some(backend) = &self.backend else { return };
        self.say_update(Update::Coming(version.clone()), cx);
        match self.settings_page.way {
            Way::Package => {
                let asked = version.clone();
                let installed = cx.background_executor().spawn(async move { update::install(asked) });
                cx.spawn(async move |this, cx| {
                    let said = installed.await;
                    _ = this.update(cx, |this, cx| this.say_update(said, cx));
                })
                .detach();
            }
            Way::Flatpak => {
                let (asked, dir) = (version.clone(), backend.update_dir());
                let brought = backend.run(async move {
                    let client = feeds::fetch::client().map_err(|e| e.to_string())?;
                    update::download(&client, &asked, &dir).await
                });
                cx.spawn(async move |this, cx| {
                    let brought = brought.await;
                    _ = this.update(cx, |this, cx| {
                        let said = match brought {
                            Some(Ok(file)) => {
                                cx.open_with_system(&file);
                                Update::Handed(version)
                            }
                            failed => {
                                log::error!("the update was not downloaded: {failed:?}");
                                Update::Stuck(version)
                            }
                        };
                        this.say_update(said, cx);
                    });
                })
                .detach();
            }
            Way::Page => {
                cx.open_url(&update::page(&version));
                self.say_update(update, cx);
            }
        }
    }

    fn about_lines(&self, cx: &mut Context<Self>) -> Vec<Line> {
        let update = Update::get(cx);
        let version = update.version().unwrap_or_default();
        let (fr, en) = match &update {
            Update::Unknown => ("Pas encore vérifié".to_owned(), "Not checked yet".to_owned()),
            Update::Asking => ("Vérification…".to_owned(), "Checking…".to_owned()),
            Update::None => ("À jour".to_owned(), "Up to date".to_owned()),
            Update::Failed => ("GitHub ne répond pas".to_owned(), "GitHub is not answering".to_owned()),
            Update::Out(_) => (format!("La version {version} est sortie"), format!("Version {version} is out")),
            Update::Coming(_) => {
                (format!("Installation de la version {version}…"), format!("Installing version {version}…"))
            }
            Update::Ready(_) => {
                (format!("La version {version} est installée"), format!("Version {version} is installed"))
            }
            Update::Handed(_) => (
                "Termine dans ta logithèque, puis rouvre Bunker".to_owned(),
                "Finish in your software app, then reopen Bunker".to_owned(),
            ),
            Update::Stuck(_) => (
                format!("La version {version} n’a pas pu être installée"),
                format!("Version {version} could not be installed"),
            ),
        };
        let note = if tr("fr", "en") == "fr" { fr } else { en };
        let page = || {
            let page = update::page(version);
            Button::new("get-update", Look::Tile)
                .small()
                .label(tr("Voir la version", "View release"))
                .on_click(move |_, _, cx| cx.open_url(&page))
        };
        let buttons = div().flex().gap(px(8.));
        let buttons = match &update {
            Update::Out(_) | Update::Stuck(_) if self.settings_page.way != Way::Page => buttons.child(page()).child(
                Button::new("install-update", Look::Tile)
                    .small()
                    .label(match update {
                        Update::Stuck(_) => tr("Réessayer", "Try again"),
                        _ => tr("Mettre à jour", "Update"),
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.install_update(cx))),
            ),
            Update::Out(_) | Update::Stuck(_) | Update::Handed(_) => buttons.child(page()),
            Update::Coming(_) => buttons,
            Update::Ready(_) => buttons.child(
                Button::new("restart", Look::Tile).small().label(tr("Redémarrer", "Restart")).on_click(|_, _, cx| {
                    // The running program is the old one, which has no name any more.
                    cx.set_restart_path(update::PROGRAM.into());
                    cx.restart();
                }),
            ),
            _ => buttons.child(
                Button::new("check-update", Look::Tile)
                    .small()
                    .label(tr("Vérifier", "Check for updates"))
                    .on_click(cx.listener(|this, _, _, cx| this.look_for_update(cx))),
            ),
        };
        let when =
            tr("À l’ouverture, puis une fois par jour, auprès de GitHub", "On launch, then once a day, from GitHub");
        vec![
            Line {
                name: format!("{} {}", crate::NAME, update::HERE).into(),
                note: Some(note.into()),
                control: Some(buttons.into_any_element()),
            },
            Line {
                note: Some(when.into()),
                ..self.toggle(
                    tr("Vérifier les mises à jour", "Check automatically"),
                    self.settings.updates,
                    |s, on| s.updates = on > 0,
                    cx,
                )
            },
            Line {
                name: tr("Accès anticipé", "Early access").into(),
                note: Some(
                    tr("Bunker est récent : il reste des défauts", "Bunker is new, so some things may still break")
                        .into(),
                ),
                control: Some(
                    Button::new("report-problem", Look::Tile)
                        .small()
                        .label(tr("Signaler un problème", "Report a problem"))
                        .on_click(|_, window, cx| report::open(None, window, cx))
                        .into_any_element(),
                ),
            },
        ]
    }

    pub(super) fn open_section(&mut self, section: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.state.section = section.min(SECTIONS.len() - 1);
        self.settings_page.scroll.set_offset(gpui::point(px(0.), px(0.)));
        if self.state.section == SOUND {
            self.read_outputs(cx);
        }
        if self.state.section == SOURCES {
            self.open_sources(window, cx);
        }
        self.changed(cx);
    }

    pub(super) fn read_outputs(&mut self, cx: &mut Context<Self>) {
        let running = self.outputs();
        let read = cx.background_executor().spawn(async move {
            if let Some(outputs) = running {
                return outputs.list();
            }
            let (player, _events) = Player::new(PlayerConfig::default(), player::Backend::Headless)?;
            player.outputs().list()
        });
        cx.spawn(async move |this, cx| match read.await {
            Ok(outputs) => {
                _ = this.update(cx, |this, cx| {
                    this.settings_page.outputs = usable(outputs);
                    cx.notify();
                });
            }
            Err(error) => log::warn!("the outputs of the sound are unknown: {error}"),
        })
        .detach();
    }

    /// The habits the server keeps for this profile. They are the same on every device.
    pub(super) fn hear_habits(&mut self, asked: Instant, habits: &[EffectiveSettingValue], cx: &mut Context<Self>) {
        // Read before a change made here: the older of the two.
        if !self.settings_page.habits.is_empty() || self.settings_page.sent.is_some_and(|sent| asked < sent) {
            return;
        }
        let before = self.settings.clone();
        for habit in habits {
            apply_habit(&mut self.settings, &habit.key, &habit.value);
        }
        if self.settings != before {
            self.save_settings(cx);
            cx.notify();
        }
    }

    /// Changes a habit, here and on the server. It is put back when the server did not take it.
    fn set_habit(&mut self, key: &'static str, value: Value, window: &mut Window, cx: &mut Context<Self>) {
        let before = habit(&self.settings, key);
        self.set(|s| apply_habit(s, key, &value), window, cx);
        if self.client().is_none() {
            return;
        }
        // One at a time: the last choice must be the last to arrive.
        if self.settings_page.habits.insert(key, value.clone()).is_none() {
            self.send_habit(key, value, before, window, cx);
        }
    }

    /// `known` is what the server has.
    fn send_habit(
        &mut self,
        key: &'static str,
        value: Value,
        known: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((client, backend)) = self.client().zip(self.backend.as_ref()) else { return };
        let (viewer, body) = (self.viewer, value.clone());
        let sent = backend.run(async move { client.set_setting(key, body).await });
        cx.spawn_in(window, async move |this, cx| {
            let sent = sent.await;
            _ = this.update_in(cx, |this, window, cx| {
                if this.viewer != viewer {
                    return;
                }
                this.settings_page.sent = Some(Instant::now());
                let wanted = this.settings_page.habits.remove(key).unwrap_or_else(|| value.clone());
                let taken = !matches!(sent, Some(Err(_)));
                if wanted != value {
                    this.settings_page.habits.insert(key, wanted.clone());
                    return this.send_habit(key, wanted, if taken { value } else { known }, window, cx);
                }
                if let Some(Err(error)) = sent {
                    log::warn!("a habit was not kept: {error}");
                    this.set(|s| apply_habit(s, key, &known), window, cx);
                    this.silo_failed(
                        tr("Silo n’a pas enregistré. Réessaie.", "Silo did not save it. Try again."),
                        &error,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    // ---- drawing -------------------------------------------------------------------------

    pub(super) fn next_section(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let at = ORDER.iter().position(|s| *s == self.state.section).unwrap_or(0);
        let to = if forward { at + 1 } else { at.saturating_sub(1) };
        self.open_section(ORDER[to.min(ORDER.len() - 1)], window, cx);
    }

    pub(super) fn scroll_settings(&self, down: bool) {
        let handle = &self.settings_page.scroll;
        let to = -f32::from(handle.offset().y) + if down { 160. } else { -160. };
        handle.set_offset(gpui::point(px(0.), px(-to.clamp(0., handle.max_offset().y.into()))));
    }

    pub(super) fn settings(&self, room: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let here = self.state.section;
        let tabs = ORDER.map(|i| {
            let ((fr, en), on) = (SECTIONS[i], i == here);
            press(("section", i), tr(fr, en))
                .debug_selector(move || format!("section-{i}"))
                .h(px(38.))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded(px(11.))
                .when(on, |d| d.bg(night::control()))
                .when(!on, |d| d.hover(|s| s.bg(night::card())))
                .medium(14.)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(if on { night::ink() } else { night::muted() })
                .child(tr(fr, en))
                .on_click(cx.listener(move |this, _, window, cx| this.open_section(i, window, cx)))
        });
        let width = room.min(WIDTH);
        let mut page = div().w(px(width)).flex().flex_col().gap(px(10.));
        if here == SOURCES {
            page = page.child(title(tr("Serveur", "Media server"))).child(card(self.lines(cx)));
            if self.client().is_some() {
                let name = tr("Plus avec Silo", "More from your Silo server");
                page = page.child(title(name).pt(px(16.))).child(card(self.extra_lines(cx)));
            }
            let folders = self.folder_lines(cx);
            if !folders.is_empty() {
                let note = tr(
                    "Une section du menu n’apparaît que si une bibliothèque de Silo la remplit.",
                    "A section shows in the menu only when a library on your Silo server fills it.",
                );
                page = page
                    .child(title(tr("Bibliothèques", "Libraries")).pt(px(16.)))
                    .child(card(folders))
                    .child(div().px(px(4.)).body(13.5).text_color(night::muted()).child(note));
            }
            let thanks = tr(
                "Bunker utilise l’API de TMDB, mais n’est ni approuvé ni certifié par TMDB.",
                "This product uses the TMDB API but is not endorsed or certified by TMDB.",
            );
            let thanks = div()
                .pt(px(16.))
                .px(px(4.))
                .flex()
                .items_center()
                .gap(px(12.))
                .body(13.5)
                .text_color(night::muted())
                .child(ui::icon("tmdb", 30., gpui::rgb(0x01b4e4)).w(px(42.)))
                .child(thanks);
            page = page
                .child(title(tr("Listes de chaînes et guides", "Playlists and TV guides")).pt(px(16.)))
                .child(card(self.channel_lines(cx)))
                .child(title(tr("Sauvegarde", "Backup")).pt(px(16.)))
                .child(card(self.backup_lines(cx)))
                .child(title(tr("Installation", "Setup")).pt(px(16.)))
                .child(card(self.over_lines(cx)))
                .child(thanks);
        } else {
            if here == SUBTITLES {
                page = page.child(self.subtitles_shown(width, window, cx));
            }
            if here == APPEARANCE {
                page = page
                    .child(title(tr("Thème", "Theme")))
                    .child(self.theme_choice(width, window, cx))
                    .child(title(tr("Interface", "Interface")).pt(px(16.)));
            }
            page = page.child(card(self.lines(cx)));
            if here == ABOUT {
                page =
                    page.child(div().px(px(4.)).body(13.5).text_color(night::muted()).child(tr(REPORTS.0, REPORTS.1)));
            }
            if here == NOTICES {
                let note = tr(
                    "Les alertes arrivent tant que Bunker est ouvert, même réduit ou derrière une autre fenêtre. Rien \
                     n’arrive quand il est fermé.",
                    "Alerts arrive while Bunker is open, even minimised or behind another window. Nothing arrives once \
                     it is closed.",
                );
                page = page
                    .child(title(tr("Matchs", "Matches")).pt(px(16.)))
                    .child(card(self.match_lines(cx)))
                    .child(div().px(px(4.)).body(13.5).text_color(night::muted()).child(note));
            }
            if here == PLAYBACK {
                page = page.child(title(tr("Bandes-annonces", "Trailers")).pt(px(16.))).child(self.trailer_card(cx));
                for text in TRAILERS.map(|(fr, en)| tr(fr, en)) {
                    page = page.child(div().px(px(4.)).body(13.5).text_color(night::muted()).child(text));
                }
            }
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .px(px(EDGE))
                    .pt(px(8.))
                    .child(div().heading(28., "Geist T30").text_color(night::ink()).child(tr("Réglages", "Settings")))
                    .child(div().mt(px(10.)).mb(px(18.)).ml(px(-14.)).flex().flex_wrap().gap(px(2.)).children(tabs)),
            )
            .child(
                div()
                    .id("settings")
                    .track_scroll(&self.settings_page.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(EDGE))
                    .pb(px(40.))
                    .child(page),
            )
            .into_any_element()
    }

    /// When to tell that a team is about to play.
    fn match_lines(&self, cx: &mut Context<Self>) -> Vec<Line> {
        let s = &self.settings;
        let teams = tr("Les équipes suivies dans la page Sport", "For the teams you follow on the Sport page");
        let mut lines = vec![Line {
            note: Some(teams.into()),
            ..self.toggle(
                tr("Prévenir avant les matchs de mes équipes", "Notify me before my teams play"),
                s.matches,
                |s, on| s.matches = on > 0,
                cx,
            )
        }];
        if !s.matches {
            return lines;
        }
        let names = [
            tr("30 minutes avant", "30 minutes before"),
            tr("10 minutes avant", "10 minutes before"),
            tr("5 minutes avant", "5 minutes before"),
            tr("Au début du match", "When the match starts"),
        ];
        lines.extend(AHEAD.into_iter().zip(names).map(|(minutes, name)| {
            let screen = cx.entity().downgrade();
            let control = Toggle::new(name, name, s.ahead.contains(&minutes), move |on, window, cx| {
                let change = |s: &mut Settings| {
                    s.ahead.retain(|m| *m != minutes);
                    s.ahead.extend(on.then_some(minutes));
                };
                _ = screen.update(cx, |this, cx| this.set(change, window, cx));
            });
            Line { name: name.into(), note: None, control: Some(control.into_any_element()) }
        }));
        lines
    }

    /// The browser whose YouTube sign-in trailers may use.
    fn trailer_card(&self, cx: &mut Context<Self>) -> gpui::Div {
        let here = &self.settings_page.browsers;
        let mut names = vec![tr("Aucun", "Off")];
        names.extend(here.iter().map(|(_, name)| *name));
        let wanted = self.settings.trailers.as_deref();
        let at = here.iter().position(|(id, _)| Some(*id) == wanted).map_or(0, |k| k + 1);
        let (screen, ids) = (cx.entity().downgrade(), here.clone());
        let control = Segments::new("trailers", names, at, move |k, window, cx| {
            let browser = k.checked_sub(1).and_then(|k| ids.get(k)).map(|(id, _)| (*id).to_owned());
            _ = screen.update(cx, |this, cx| this.set(|s| s.trailers = browser, window, cx));
        });
        card(vec![Line {
            name: tr("Connexion à YouTube", "YouTube sign-in").into(),
            note: None,
            control: Some(control.into_any_element()),
        }])
    }

    /// Where the titles of each library of the server go.
    fn folder_lines(&self, cx: &mut Context<Self>) -> Vec<Line> {
        let line = |folder: &Folder| {
            let (films, series) = (folder.holds(Kind::Film), folder.holds(Kind::Series));
            let own = match (films, series) {
                (true, false) => tr("Films", "Movies"),
                (false, true) => tr("Séries", "Shows"),
                _ => tr("Films et séries", "Movies and shows"),
            };
            let goes = folder.goes(&self.settings.libraries);
            let at = Goes::ALL.iter().position(|g| *g == goes).unwrap_or(0);
            let names = [own, tr("Animés", "Anime"), tr("Masquée", "Hidden")];
            let (id, screen) = (folder.id.clone(), cx.entity().downgrade());
            let control = Segments::new(format!("library-{}", folder.id), names, at, move |k, window, cx| {
                let (id, goes) = (id.clone(), Goes::ALL[k.min(2)]);
                _ = screen.update(cx, |this, cx| {
                    this.set(|s| _ = s.libraries.insert(id, goes), window, cx);
                    this.arrange(cx);
                });
            });
            let rivals = |kind| self.library.folders.iter().filter(|f| f.holds(kind)).count() > 1;
            let listed = films && rivals(Kind::Film) || series && rivals(Kind::Series);
            let note = match listed {
                true => count(folder.titles.len(), ("titre", "title"), ("titres", "titles")),
                false => {
                    let kept = |t: &&library::Title| t.silo.is_some() && folder.holds(t.kind);
                    let all = self.library.titles.iter().filter(kept).count();
                    count(all, ("titre", "title"), ("titres", "titles"))
                }
            };
            Line {
                name: folder.name.clone().into(),
                note: Some(note.into()),
                control: Some(control.into_any_element()),
            }
        };
        self.library.folders.iter().map(line).collect()
    }

    /// A line of dialogue as the settings of the subtitles make it, as large as over a film in this window.
    fn subtitles_shown(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        const HEIGHT: f32 = 170.;
        let whole = self.motion.frame.w;
        let film = self.library.titles.get(self.state.current).and_then(|t| t.backdrop.as_ref());
        let image = film.and_then(|a| ui::art::get(a, 1280., 720., window, cx));
        let size = self.settings.style.px(self.motion.frame.h);
        let bottom = (HEIGHT + size) / 2. + 4.;
        let letters = self.letters("sample", Self::sample_text(), bottom, 1., window, cx);
        div()
            .relative()
            .w(px(width))
            .h(px(HEIGHT))
            .rounded(px(16.))
            .overflow_hidden()
            .child(ui::art::cover(image, 16., &theme(cx)))
            .child(div().absolute().top_0().left(px((width - whole) / 2.)).w(px(whole)).h(px(HEIGHT)).child(letters))
    }

    fn lines(&self, cx: &mut Context<Self>) -> Vec<Line> {
        let s = &self.settings;
        let line =
            |name: &'static str, control: AnyElement| Line { name: name.into(), note: None, control: Some(control) };
        match self.state.section {
            PLAYBACK => {
                let next = [tr("Attendre", "Wait"), "5 s", "10 s"];
                let at = NEXT.iter().position(|n| *n == s.next).unwrap_or(2);
                let multi = [tr("Une", "One"), tr("Deux", "Two"), tr("Trois", "Three"), tr("Quatre", "Four")];
                let many = MULTIVIEW.iter().position(|n| *n == s.multiview).unwrap_or(0);
                let animate = tr("Animer l’image des titres", "Play the film behind its page");
                vec![
                    self.toggle(
                        tr("Reprendre là où je me suis arrêté", "Resume where I left off"),
                        s.resume,
                        |s, on| {
                            s.resume = on > 0;
                        },
                        cx,
                    ),
                    self.toggle(
                        tr("Passer les génériques de début", "Skip intros"),
                        s.skip_intros,
                        |s, on| {
                            s.skip_intros = on > 0;
                        },
                        cx,
                    ),
                    Line {
                        note: Some(
                            tr("Dans une petite fenêtre, par-dessus les autres", "In a small window, over the others")
                                .into(),
                        ),
                        ..self.toggle(
                            tr("Continuer quand Bunker est réduit", "Keep watching when Bunker is minimised"),
                            s.small,
                            |s, on| s.small = on > 0,
                            cx,
                        )
                    },
                    line(
                        tr("Épisode suivant", "Next episode"),
                        self.choice("next", next, at, |s, k| s.next = NEXT[k.min(2)], cx),
                    ),
                    self.knob_line(Knob::Quality, cx),
                    Line {
                        note: Some(
                            tr(
                                "Chaque chaîne compte comme un flux chez ton fournisseur",
                                "Each channel counts as one stream with your provider",
                            )
                            .into(),
                        ),
                        ..line(
                            tr("Plusieurs chaînes à la fois", "Channels at once in Multiview"),
                            self.choice("multiview", multi, many, |s, k| s.multiview = MULTIVIEW[k.min(3)], cx),
                        )
                    },
                    Line {
                        note: Some(tr("Sans le son, derrière la fiche", "Silent, on the page of a title").into()),
                        ..self.toggle(animate, s.animate, |s, on| s.animate = on > 0, cx)
                    },
                ]
            }
            1 => PICTURE.map(|knob| self.knob_line(knob, cx)).into(),
            SOUND => self.sound_lines(cx),
            SUBTITLES => {
                let shows = [tr("Jamais", "Never"), tr("Si étranger", "If foreign"), tr("Toujours", "Always")];
                let show = Show::ALL.iter().position(|w| *w == s.subtitles).unwrap_or(1);
                let screen = cx.entity().downgrade();
                let shows = Segments::new("show", shows, show, move |k, window, cx| {
                    let show = Show::ALL[k.min(2)];
                    _ = screen.update(cx, |this, cx| {
                        this.set_habit(SUBTITLE_MODE, show.mode().into(), window, cx);
                    });
                });
                let mut lines = vec![line(tr("Afficher", "Show"), shows.into_any_element())];
                lines.extend(STYLE.into_iter().filter(|k| k.useful(s)).map(|knob| self.knob_line(knob, cx)));
                lines
            }
            SOURCES => self.account_lines(cx),
            ABOUT => self.about_lines(cx),
            NOTICES => vec![self.toggle(
                tr("Prévenir des arrivées et des nouveaux épisodes", "Notify of arrivals and new episodes"),
                s.notify,
                |s, on| s.notify = on > 0,
                cx,
            )],
            APPEARANCE => {
                let motion = [tr("Complètes", "Full"), tr("Réduites", "Reduced")];
                let sizes = ["90 %", "100 %", "115 %"];
                let asked = tr("Ton bureau demande des animations réduites", "Your desktop asks for reduced motion");
                vec![
                    Line {
                        note: self.calm.then(|| asked.into()),
                        ..line(
                            tr("Animations", "Animations"),
                            self.choice("motion", motion, s.reduced as usize, |s, k| s.reduced = k > 0, cx),
                        )
                    },
                    line(
                        tr("Taille de l’interface", "Interface size"),
                        self.choice("zoom", sizes, s.size, |s, k| s.size = k, cx),
                    ),
                ]
            }
            _ => self.shortcuts(cx),
        }
    }

    fn sound_lines(&self, cx: &mut Context<Self>) -> Vec<Line> {
        let s = &self.settings;
        let mut lines = self.output_lines(cx);
        lines.extend(HEARING.map(|knob| self.knob_line(knob, cx)));
        let mine = tr("fr", "en");
        let mut codes: Vec<Option<String>> = vec![None, Some(mine.to_owned())];
        if let Some(chosen) = s.audio.as_ref().filter(|a| language(a) != language(mine)) {
            codes.push(Some(chosen.clone()));
        }
        let at = codes.iter().position(|c| c.as_deref().map(language) == s.audio.as_deref().map(language));
        let names: Vec<String> = codes
            .iter()
            .map(|c| c.as_ref().map_or_else(|| tr("Originale", "Original").to_owned(), |c| capital(&language(c))))
            .collect();
        let screen = cx.entity().downgrade();
        let choice = Segments::new("language", names, at.unwrap_or(0), move |k, window, cx| {
            let Some(code) = codes.get(k).cloned() else { return };
            _ = screen.update(cx, |this, cx| {
                this.set_habit(AUDIO_LANGUAGE, code.into(), window, cx);
            });
        });
        lines.push(Line {
            name: tr("Langue préférée", "Preferred language").into(),
            note: None,
            control: Some(choice.into_any_element()),
        });
        lines
    }

    fn outputs_fit(&self) -> bool {
        let letters: usize = self.settings_page.outputs.iter().map(|o| o.description.chars().count() + 4).sum();
        letters as f32 * 8. < CHOICE_W - 80.
    }

    /// On one line when the names are short, one under the other otherwise.
    fn output_lines(&self, cx: &mut Context<Self>) -> Vec<Line> {
        let outputs = &self.settings_page.outputs;
        let names = std::iter::once(SharedString::from(tr("Bureau", "Desktop")))
            .chain(outputs.iter().map(|o| SharedString::from(o.description.clone())));
        let codes = std::iter::once(None).chain(outputs.iter().map(|o| Some(o.name.clone())));
        let codes: Vec<Option<String>> = codes.collect();
        // What was chosen can be unplugged: the desktop decides meanwhile.
        let at = codes.iter().position(|c| *c == self.settings.output).unwrap_or(0);
        let name: SharedString = tr("Sortie", "Output").into();
        if self.outputs_fit() {
            let screen = cx.entity().downgrade();
            let choice = Segments::new("output", names, at, move |k, window, cx| {
                let output = codes.get(k).cloned().flatten();
                _ = screen.update(cx, |this, cx| this.set(|s| s.output = output, window, cx));
            });
            return vec![Line { name, note: None, control: Some(choice.into_any_element()) }];
        }
        let mut lines = vec![Line { name, note: None, control: None }];
        lines.extend(names.zip(codes).enumerate().map(|(k, (name, code))| {
            let pick =
                Button::new(("output", k), Look::Tile).small().icon("check").name(name.clone()).on(k == at).on_click(
                    cx.listener(move |this, _, window, cx| {
                        let output = code.clone();
                        this.set(|s| s.output = output, window, cx);
                    }),
                );
            Line { name, note: None, control: Some(pick.into_any_element()) }
        }));
        lines
    }

    fn account_lines(&self, cx: &mut Context<Self>) -> Vec<Line> {
        if let Some(lines) = self.server_lines(cx) {
            return lines;
        }
        let connect = Button::new("connect", Look::Tile)
            .small()
            .label(tr("Se connecter", "Sign in"))
            .on_click(cx.listener(|this, _, window, cx| this.greet(Step::Server, window, cx)));
        let note = tr("Aucun serveur", "No server").into();
        let silo = Line { name: "Silo".into(), note: Some(note), control: Some(connect.into_any_element()) };
        vec![silo, self.key_line(cx)]
    }

    fn knob_line(&self, knob: Knob, cx: &mut Context<Self>) -> Line {
        Line { name: knob.name().into(), note: None, control: Some(self.knob(knob, On::Page, cx)) }
    }

    fn toggle(&self, name: &'static str, on: bool, change: Change, cx: &mut Context<Self>) -> Line {
        let screen = cx.entity().downgrade();
        let control = Toggle::new(name, name, on, move |on, window, cx| {
            _ = screen.update(cx, |this, cx| this.set(|s| change(s, on as usize), window, cx));
        });
        Line { name: name.into(), note: None, control: Some(control.into_any_element()) }
    }

    fn choice<const N: usize>(
        &self,
        id: &'static str,
        names: [&'static str; N],
        at: usize,
        change: Change,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let screen = cx.entity().downgrade();
        let choice = Segments::new(id, names, at, move |k, window, cx| {
            _ = screen.update(cx, |this, cx| this.set(|s| change(s, k), window, cx));
        });
        choice.into_any_element()
    }
}

/// French, then English.
type Words = (&'static str, &'static str);
/// What keys do, and which ones.
pub(super) type Shortcut = (Words, &'static [Words]);

const EVERYWHERE: [Shortcut; 3] = [
    (("Rechercher partout", "Search everywhere"), &[("Ctrl", "Ctrl"), ("K", "K")]),
    (("Page précédente", "Previous page"), &[("Ctrl", "Ctrl"), ("Page ↑", "Page Up")]),
    (("Page suivante", "Next page"), &[("Ctrl", "Ctrl"), ("Page ↓", "Page Down")]),
];

/// The keys of the player.
const FILM_KEYS: [Shortcut; 20] = [
    (("Lecture, pause", "Play, pause"), &[("Espace", "Space")]),
    (("Reculer, avancer de 10 s", "Back, forward 10 s"), &[("←", "←"), ("→", "→")]),
    (("Image par image", "Frame by frame"), &[(",", ","), (".", ".")]),
    (("Chapitre précédent, suivant", "Previous, next chapter"), &[("Page ↑", "Page Up"), ("Page ↓", "Page Down")]),
    (("Garder l’image", "Save the image"), &[("X", "X")]),
    (("Épisode précédent, suivant", "Previous, next episode"), &[("P", "P"), ("N", "N")]),
    (("Scènes ou épisodes", "Scenes or episodes"), &[("↓", "↓")]),
    (("Moins fort, plus fort", "Quieter, louder"), &[("-", "-"), ("+", "+")]),
    (("Couper le son", "Mute"), &[("M", "M")]),
    (("Moins vite, plus vite", "Slower, faster"), &[("<", "<"), (">", ">")]),
    (("Sous-titres plus tôt, plus tard", "Subtitles earlier, later"), &[("G", "G"), ("H", "H")]),
    (("Audio et sous-titres", "Audio and subtitles"), &[("C", "C")]),
    (("Qualité", "Quality"), &[("Q", "Q")]),
    (("Réglages", "Settings"), &[("S", "S")]),
    (("Infos", "Info"), &[("I", "I")]),
    (("Plein écran", "Full screen"), &[("F", "F")]),
    (("Réduire dans un coin", "Shrink to a corner"), &[("R", "R")]),
    (("Petite fenêtre par-dessus les autres", "Picture in Picture"), &[("V", "V")]),
    (("Raccourcis", "Shortcuts"), &[("?", "?")]),
    (("Regarder ensemble", "Watch together"), &[("T", "T")]),
];

/// A key as it is written on the keyboard.
pub(super) fn key_cap((fr, en): &Words, film: bool, cx: &gpui::App) -> gpui::Div {
    let t = if film { Theme::dark() } else { theme(cx) };
    div()
        .font_family(MONO)
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_size(px(12.5))
        .px(px(8.))
        .py(px(4.))
        .rounded(px(7.))
        .bg(t.tile)
        .text_color(t.fg)
        .child(tr(fr, en))
}

impl Screen {
    /// The last key is for a server that has rooms.
    pub(super) fn film_keys(&self) -> &'static [Shortcut] {
        let (last, rooms) = (FILM_KEYS.len() - 1, self.together.can.join);
        if rooms { &FILM_KEYS } else { &FILM_KEYS[..last] }
    }

    fn shortcuts(&self, cx: &Context<Self>) -> Vec<Line> {
        let line = |((fr, en), keys): &Shortcut| {
            let caps = keys.iter().map(|key| key_cap(key, false, cx));
            let control = Some(div().flex().gap(px(6.)).children(caps).into_any_element());
            Line { name: tr(fr, en).into(), note: None, control }
        };
        EVERYWHERE.iter().chain(self.film_keys()).map(line).collect()
    }
}

/// The outputs of the sound server in use: mpv lists the same ones again for each way to reach them.
fn usable(outputs: Vec<AudioDevice>) -> Vec<AudioDevice> {
    let family = ["pipewire/", "pulse/", "alsa/"].into_iter().find(|f| outputs.iter().any(|o| o.name.starts_with(f)));
    let Some(family) = family else { return Vec::new() };
    outputs.into_iter().filter(|o| o.name.starts_with(family)).take(8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_original_language_is_no_language() {
        let mut settings = Settings { audio: Some("fr".into()), ..Settings::default() };
        apply_habit(&mut settings, AUDIO_LANGUAGE, &"x-silo-original".into());
        assert_eq!(settings.audio, None);
        apply_habit(&mut settings, AUDIO_LANGUAGE, &"ja".into());
        assert_eq!(habit(&settings, AUDIO_LANGUAGE), Value::from("ja"));
        let shown = settings.subtitles;
        apply_habit(&mut settings, SUBTITLE_MODE, &"unheard of".into());
        assert!(settings.subtitles == shown);
    }

    #[test]
    fn each_output_is_offered_once() {
        let device = |name: &str| AudioDevice { name: name.into(), description: name.into() };
        let all = ["auto", "pipewire", "pipewire/hdmi", "pipewire/jack", "pulse/hdmi", "alsa/hw:0"].map(device);
        let names: Vec<_> = usable(all.to_vec()).into_iter().map(|o| o.name).collect();
        assert_eq!(names, ["pipewire/hdmi", "pipewire/jack"]);
        assert!(usable(vec![device("auto")]).is_empty());
    }
}
