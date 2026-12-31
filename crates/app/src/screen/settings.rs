//! The settings: a list of sections on the left, their lines on the right. Each one acts at once.

use std::collections::HashMap;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{AnyElement, Context, SharedString, Task, Window, div, px};
use player::{AudioDevice, Player, PlayerConfig};
use serde_json::Value;
use silo::settings::{AUDIO_LANGUAGE, SUBTITLE_MODE};
use silo::types::EffectiveSettingValue;
use ui::anim::{Entrance, use_spring};
use ui::spring::Tune;
use ui::theme::{MONO, Type, theme};
use ui::{Button, Look, Segments, Theme, Toggle};

use super::Screen;
use super::hello::{Step, host};
use super::knobs::On;
use crate::data::{capital, language};
use crate::i18n::tr;
use crate::knob::{Knob, PICTURE, STYLE};
use crate::layout::{LEFT, SETTINGS_LEFT, SETTINGS_ROW, SETTINGS_TAB, SETTINGS_W};
use crate::settings::{NEXT, Settings, Show, Sight};

const SECTIONS: [(&str, &str); 7] = [
    ("Lecture", "Playback"),
    ("Image", "Picture"),
    ("Son", "Sound"),
    ("Sous-titres", "Subtitles"),
    ("Compte", "Account"),
    ("Apparence", "Appearance"),
    ("Raccourcis", "Shortcuts"),
];
pub(super) const SOUND: usize = 2;
pub(crate) const SUBTITLES: usize = 3;
/// Between the output of the sound and its language.
const HEARING: [Knob; 4] = [Knob::Raw, Knob::Night, Knob::Voices, Knob::AudioDelay];
/// Longest choice shown on one line.
const CHOICE_W: f32 = 520.;

/// What the settings page needs besides the settings themselves.
pub(super) struct Page {
    /// Writes one after the other: an old one must not land last.
    saving: Task<()>,
    /// Outputs of the sound, once read.
    pub outputs: Vec<AudioDevice>,
    /// Changes on their way to the server, and what is wanted in the end. What it says meanwhile is older.
    pub habits: HashMap<&'static str, Value>,
    /// When the last of them ended.
    sent: Option<Instant>,
    pub entered: Entrance,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            saving: Task::ready(()),
            outputs: Vec::new(),
            habits: HashMap::new(),
            sent: None,
            entered: Entrance::now(),
        }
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
        cx.set_global(if self.settings.light { Theme::light() } else { Theme::dark() });
        cx.set_reduce_motion(self.settings.reduced);
        window.set_zoom(self.settings.zoom(), cx);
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

    fn save_settings(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn open_section(&mut self, section: usize, cx: &mut Context<Self>) {
        self.state.section = section.min(SECTIONS.len() - 1);
        self.state.sy = 0.;
        self.settings_page.entered = Entrance::now();
        if self.state.section == SOUND {
            self.read_outputs(cx);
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
                    this.complain(tr("Silo n’a pas enregistré. Réessaie.", "Silo did not save it. Try again."), cx);
                }
            });
        })
        .detach();
    }

    // ---- drawing -------------------------------------------------------------------------

    /// Height of the open section, in the page.
    pub(super) fn settings_height(&self) -> f32 {
        let lines = match self.state.section {
            0 => 5,
            1 => PICTURE.len(),
            SUBTITLES => 1 + STYLE.iter().filter(|k| k.useful(&self.settings)).count(),
            SOUND => HEARING.len() + 1 + if self.outputs_fit() { 1 } else { self.settings_page.outputs.len() + 2 },
            4 => 2,
            5 => 3,
            _ => EVERYWHERE.len() + self.film_keys().len(),
        };
        let nav = 30. + SETTINGS_TAB * SECTIONS.len() as f32;
        nav.max(24. + SETTINGS_ROW * lines as f32) + 24.
    }

    pub(super) fn settings(&self, opacity: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx);
        let here = self.state.section;
        let at = use_spring("settings-at", here as f32 * SETTINGS_TAB, Tune::NAV, window, cx);
        // The sections stay while their lines scroll, unless the window is too low for all of them.
        let (frame, scroll) = (self.motion.frame, self.motion.scroll());
        let room = frame.h - frame.drawer_top(crate::state::Page::Settings);
        let over = (54. + SETTINGS_TAB * SECTIONS.len() as f32 - room).max(0.);
        let nav = div()
            .absolute()
            .left_0()
            .top(px(30. + (scroll - over).max(0.)))
            .w(px(200.))
            .child(div().absolute().top(px(at)).w_full().h(px(SETTINGS_TAB)).rounded(px(11.)).bg(t.tile))
            .children(SECTIONS.iter().enumerate().map(|(i, &(fr, en))| {
                div()
                    .id(("section", i))
                    .debug_selector(|| format!("section-{i}"))
                    .role(gpui::accesskit::Role::Tab)
                    .aria_label(tr(fr, en).to_owned())
                    .tab_index(0)
                    .relative()
                    .h(px(SETTINGS_TAB))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .rounded(px(11.))
                    .medium(14.5)
                    .text_color(if i == here { t.fg } else { t.muted })
                    .cursor_pointer()
                    .hover(|s| s.text_color(t.fg))
                    .focus_visible(|s| s.border_1().border_color(t.muted))
                    .child(tr(fr, en).to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| this.open_section(i, cx)))
            }));
        let lines = self.lines(cx);
        let (last, reduced) = (lines.len().saturating_sub(1), cx.reduce_motion());
        let width = (self.motion.frame.content() - SETTINGS_LEFT).min(SETTINGS_W);
        let lines = lines.into_iter().enumerate().map(|(i, line)| {
            let e = if reduced { 1. } else { self.settings_page.entered.at(i, 30, 440) };
            div()
                .absolute()
                .top(px(SETTINGS_ROW * i as f32 + 12. * (1. - e)))
                .w_full()
                .h(px(SETTINGS_ROW))
                .opacity(e)
                .flex()
                .items_center()
                .gap(px(20.))
                .when(i < last, |d| d.border_b_1().border_color(t.line))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().body(15.).text_color(t.fg).truncate().child(line.name))
                        .children(line.note.map(|note| div().body(13.5).text_color(t.muted).truncate().child(note))),
                )
                .children(line.control)
        });
        div()
            .absolute()
            .left(px(LEFT))
            .top(px(-scroll))
            .opacity(opacity)
            .child(nav)
            .child(
                div().absolute().left(px(SETTINGS_LEFT)).top(px(24.)).w(px(width)).children(lines.collect::<Vec<_>>()),
            )
            .into_any_element()
    }

    fn lines(&self, cx: &mut Context<Self>) -> Vec<Line> {
        let s = &self.settings;
        let line =
            |name: &'static str, control: AnyElement| Line { name: name.into(), note: None, control: Some(control) };
        match self.state.section {
            0 => {
                let next = [tr("Attendre", "Wait"), "5 s", "10 s"];
                let at = NEXT.iter().position(|n| *n == s.next).unwrap_or(2);
                let animate = tr("Animer l’image sur l’accueil", "Animate the picture on the home screen");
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
                    self.toggle(
                        tr("Prévenir des arrivées et des nouveaux épisodes", "Notify of arrivals and new episodes"),
                        s.notify,
                        |s, on| {
                            s.notify = on > 0;
                        },
                        cx,
                    ),
                    line(
                        tr("Épisode suivant", "Next episode"),
                        self.choice("next", next, at, |s, k| s.next = NEXT[k.min(2)], cx),
                    ),
                    self.knob_line(Knob::Quality, cx),
                    Line {
                        note: Some(
                            tr("Le film tourne sans le son derrière la page", "The film runs behind the page, silent")
                                .into(),
                        ),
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
            4 => self.account_lines(cx),
            5 => {
                let themes = [tr("Sombre", "Dark"), tr("Clair", "Light")];
                let motion = [tr("Complètes", "Full"), tr("Réduites", "Reduced")];
                let sizes = ["90 %", "100 %", "115 %"];
                vec![
                    line(
                        tr("Thème", "Theme"),
                        self.choice("theme", themes, s.light as usize, |s, k| s.light = k > 0, cx),
                    ),
                    line(
                        tr("Animations", "Animations"),
                        self.choice("motion", motion, s.reduced as usize, |s, k| s.reduced = k > 0, cx),
                    ),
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
        let account = self.backend.as_ref().and_then(|b| b.account.as_ref());
        let server = account.and_then(|a| silo::Url::parse(a.server.as_ref()?).ok());
        let Some(server) = server else {
            let connect = Button::new("connect", Look::Tile)
                .small()
                .label(tr("Se connecter", "Sign in"))
                .on_click(cx.listener(|this, _, window, cx| this.greet(Step::Server, window, cx)));
            let note = tr("Aucun serveur", "No server").into();
            let silo = Line { name: "Silo".into(), note: Some(note), control: Some(connect.into_any_element()) };
            return vec![silo, self.key_line(cx)];
        };
        let state = if self.offline { tr("Ne répond pas", "Not answering") } else { tr("Connecté", "Connected") };
        let leave = Button::new("sign-out", Look::Tile)
            .small()
            .label(tr("Se déconnecter", "Sign out"))
            .on_click(cx.listener(|this, _, window, cx| this.sign_out(window, cx)));
        let change = Button::new("change-profile", Look::Tile)
            .small()
            .label(tr("Changer", "Change"))
            .on_click(cx.listener(|this, _, window, cx| this.change_profile(window, cx)));
        let who = account.and_then(|a| a.profile.as_ref()).map(|p| p.name.clone()).unwrap_or_default();
        vec![
            Line { name: host(&server).into(), note: Some(state.into()), control: Some(leave.into_any_element()) },
            Line {
                name: tr("Profil", "Profile").into(),
                note: Some(who.into()),
                control: Some(change.into_any_element()),
            },
        ]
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

    /// A line of dialogue on the picture, as the settings of the subtitles make it. What is left of the picture above the
    /// drawer stands for the film: the line is as far from its bottom as it will be.
    pub(super) fn sample(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let opacity = self.motion.sample.alpha();
        if opacity < 0.02 {
            return None;
        }
        let (h, style) = (self.motion.frame.h, self.settings.style);
        let low = style.bottom(Sight { window: h, picture: h, covered: 0. });
        // The tallest letters still have to be on screen.
        let bottom = (self.motion.drawer_top() - low).max(style.px(h) * 2.);
        Some(self.letters("sample", Self::sample_text(), bottom, opacity, window, cx))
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
const FILM_KEYS: [Shortcut; 19] = [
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
