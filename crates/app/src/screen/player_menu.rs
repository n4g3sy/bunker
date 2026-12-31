//! The menus of the player. One panel: a short first level, and what each of its lines opens takes its place.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{AnyElement, Context, MouseButton, Rgba, SharedString, Window, div, px};
use player::TrackKind;
use silo::playback::AUTO;
use silo::types::WatchFileVersion;
use ui::anim::{ease_out, use_spring};
use ui::spring::Tune;
use ui::theme::{Type, over};
use ui::{Button, Look, icon};

use super::Screen;
use super::film::{Playing, SPEEDS, Search, Sleep, Subtitle, speed_text};
use super::knobs::On;
use super::together::Wish;
use crate::data::{self, language};
use crate::i18n::tr;
use crate::knob::{self, DELAY, Kind, Knob, PICTURE, STYLE};
use crate::layout::{PLAYER_MENU, PLAYER_SIDE};

const WIDTH: f32 = 356.;
/// Heights of a line that does something, of one that only says something, and of a title.
const ROW_H: f32 = 40.;
const FACT_H: f32 = 36.;
const HEAD_H: f32 = 34.;
const MAIN_H: f32 = 54.;
const GAP_H: f32 = 10.;
const PAD: f32 = 8.;
/// What the menu leaves free at the top of the window.
const MENU_ROOM: f32 = 80.;
/// The lines of a panel come from this far, on the side they are.
const SLIDE: f32 = 18.;
const TURN: Duration = Duration::from_millis(220);

/// Subtitles offered at most after a search: the best ones come first.
const FOUND: usize = 6;
/// Minutes before the film stops by itself.
const SLEEPS: [u32; 3] = [15, 30, 60];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Panel {
    Root,
    Quality,
    /// Audio and subtitles.
    Tracks,
    /// How the subtitles look.
    Subtitles,
    Sound,
    Output,
    Picture,
    Speed,
    Sleep,
    Facts,
    /// Who watches with us.
    Company,
}

impl Panel {
    fn name(self) -> &'static str {
        match self {
            Self::Root => tr("Réglages", "Settings"),
            Self::Quality => tr("Qualité", "Quality"),
            Self::Tracks => tr("Audio et sous-titres", "Audio and subtitles"),
            Self::Subtitles => tr("Style des sous-titres", "Subtitle style"),
            Self::Sound => tr("Son", "Sound"),
            Self::Output => tr("Sortie", "Output"),
            Self::Picture => tr("Image", "Picture"),
            Self::Speed => tr("Vitesse", "Speed"),
            Self::Sleep => tr("Minuterie", "Sleep timer"),
            Self::Facts => tr("Infos", "Info"),
            Self::Company => tr("Ensemble", "Together"),
        }
    }
}

/// A line of a menu.
pub(super) enum Line {
    Head(&'static str),
    /// Opens another panel. What it is set to is on the right.
    Go(Panel, String),
    Pick {
        name: String,
        note: String,
        on: bool,
        pick: Pick,
    },
    Knob(Knob),
    /// What belongs to this film and not to the settings.
    Turn(Turn, String),
    Do(&'static str, Pick),
    Fact(&'static str, String),
    /// Does something with what is on its right.
    Give(&'static str, String, Pick),
    /// What the panel is there for.
    Main(String, Pick),
    /// Something to read aloud, copied by a click.
    Code(&'static str, String, Pick),
    /// Somebody, and what they are doing.
    Who(String, &'static str),
    Name(String),
    Gap,
}

/// The colours of a menu, over a film or over a page.
#[derive(Clone, Copy)]
pub(super) struct Ink {
    pub text: Rgba,
    pub muted: Rgba,
    pub hover: Rgba,
    pub main: Look,
}

impl Ink {
    fn over_film() -> Self {
        Self { text: over::text(), muted: over::muted(), hover: over::row_hover(), main: Look::White }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Turn {
    Speed,
    Delay,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Pick {
    Audio(usize),
    Subtitle(Subtitle),
    /// Look for others, or take one that was found.
    Search,
    Take(usize),
    Quality(String),
    /// Another file of the film.
    Version(String),
    Output(Option<String>),
    Speed(u32),
    Sleep(Option<u32>),
    SleepAtEnd,
    /// The look of the subtitles, with their delay; the picture.
    ResetStyle,
    ResetPicture,
    Keys,
    Company(Wish),
    Nothing,
}

impl Line {
    fn pick(name: impl Into<String>, on: bool, pick: Pick) -> Self {
        Self::Pick { name: name.into(), note: String::new(), on, pick }
    }

    /// What it does when it is chosen.
    pub fn deed(self) -> Option<Pick> {
        match self {
            Self::Pick { pick, .. } | Self::Do(_, pick) | Self::Give(_, _, pick) => Some(pick),
            Self::Main(_, pick) | Self::Code(_, _, pick) => Some(pick),
            _ => None,
        }
    }

    /// Whether the arrows stop on it.
    pub fn answers(&self) -> bool {
        !matches!(self, Self::Head(_) | Self::Fact(..) | Self::Who(..) | Self::Name(_) | Self::Gap)
    }

    #[cfg(test)]
    pub fn name(&self) -> &str {
        match self {
            Self::Head(name) | Self::Fact(name, _) | Self::Do(name, _) | Self::Give(name, ..) => name,
            Self::Go(panel, _) => panel.name(),
            Self::Pick { name, .. } | Self::Who(name, _) | Self::Name(name) | Self::Main(name, _) => name,
            Self::Code(name, ..) => name,
            Self::Gap => "",
            Self::Knob(knob) => knob.name(),
            Self::Turn(..) => "",
        }
    }

    pub fn height(&self) -> f32 {
        match self {
            Self::Head(_) => HEAD_H,
            Self::Fact(..) | Self::Who(..) | Self::Name(_) => FACT_H,
            Self::Main(..) => MAIN_H,
            Self::Gap => GAP_H,
            _ => ROW_H,
        }
    }
}

impl Screen {
    pub(super) fn toggle_menu(&mut self, panel: Panel, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        if p.menu.is_some_and(|open| open == panel || p.trail.contains(&panel)) {
            p.menu = None;
            return cx.notify();
        }
        let fresh = p.menu.is_none();
        (p.trail, p.keys) = (Vec::new(), false);
        self.show_panel(panel, !fresh, true, cx);
    }

    pub(super) fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        if let Some(open) = p.menu {
            p.trail.push(open);
        }
        self.show_panel(panel, true, true, cx);
    }

    fn show_panel(&mut self, panel: Panel, slides: bool, further: bool, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        p.turned = slides.then(|| (Instant::now(), further));
        (p.menu, p.drawn, p.row) = (Some(panel), panel, None);
        p.menu_scroll.set_offset(gpui::point(px(0.), px(0.)));
        p.read_stats();
        if matches!(panel, Panel::Sound | Panel::Output) {
            self.read_outputs(cx);
        }
        cx.notify();
    }

    /// Back to the level before, or to the film. Returns whether a menu was open.
    pub(super) fn leave_panel(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.playing.as_mut().filter(|p| p.menu.is_some()) else { return false };
        let left = p.menu.take();
        cx.notify();
        let Some(before) = p.trail.pop() else { return true };
        self.show_panel(before, true, false, cx);
        // The arrows go on from the line that led there.
        let lines = self.menu_lines(before);
        let from = lines.iter().position(|line| matches!(line, Line::Go(panel, _) if Some(*panel) == left));
        if let Some(p) = &mut self.playing {
            p.row = from;
        }
        true
    }

    /// The keys of a menu. Returns whether the key was for it.
    pub(super) fn menu_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(panel) = self.playing.as_ref().and_then(|p| p.menu) else { return false };
        let lines = self.menu_lines(panel);
        let Some(p) = &mut self.playing else { return false };
        let stops: Vec<usize> = (0..lines.len()).filter(|k| lines[*k].answers()).collect();
        let here = p.row.and_then(|row| stops.iter().position(|k| *k == row));
        match key {
            "down" | "up" => {
                let last = stops.len().saturating_sub(1);
                let to = match (key, here) {
                    // It starts on what is in use.
                    ("down", None) => {
                        let on = |k: &usize| matches!(lines[*k], Line::Pick { on: true, .. });
                        stops.iter().position(on).unwrap_or(0)
                    }
                    ("down", Some(k)) => {
                        if k == last {
                            0
                        } else {
                            k + 1
                        }
                    }
                    (_, None | Some(0)) => last,
                    (_, Some(k)) => k - 1,
                };
                p.row = stops.get(to).copied();
                if let Some(row) = p.row {
                    // In the middle of the menu, as far as it can be.
                    let above: f32 = HEAD_ROW + lines[..row].iter().map(Line::height).sum::<f32>();
                    let room = p.menu_scroll.bounds().size.height;
                    let most = p.menu_scroll.max_offset().y;
                    let to = (px(above + ROW_H) - room / 2.).clamp(px(0.), most.max(px(0.)));
                    p.menu_scroll.set_offset(gpui::point(px(0.), -to));
                }
                cx.notify();
            }
            "backspace" => _ = self.leave_panel(cx),
            "left" | "right" | "enter" => {
                let forward = key != "left";
                match here.and_then(|k| lines.into_iter().nth(stops[k])) {
                    Some(Line::Knob(knob)) => self.set(|s| knob.turn(s, forward), window, cx),
                    Some(Line::Turn(turn, _)) => self.turn(turn, forward, cx),
                    Some(_) | None if key == "left" => _ = self.leave_panel(cx),
                    Some(Line::Go(panel, _)) => self.open_panel(panel, cx),
                    Some(line) if key == "enter" => {
                        if let Some(pick) = line.deed() {
                            self.pick(pick, window, cx);
                        }
                    }
                    _ => {}
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn turn(&mut self, turn: Turn, forward: bool, cx: &mut Context<Self>) {
        match turn {
            Turn::Speed => self.turn_speed(forward, cx),
            Turn::Delay => {
                let delay = self.playing.as_ref().map_or(0, |p| p.delay);
                self.delay_subtitles(delay + if forward { DELAY } else { -DELAY }, cx);
            }
        }
    }

    pub(super) fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        match pick {
            Pick::Audio(k) => self.choose_audio(k, cx),
            Pick::Subtitle(s) => self.choose_subtitle(s, cx),
            Pick::Search => self.search_subtitles(cx),
            Pick::Take(k) => self.take_subtitles(k, cx),
            Pick::Quality(label) => self.choose_quality(label, cx),
            Pick::Version(file) => self.choose_version(&file, cx),
            Pick::Output(output) => {
                self.set(|s| s.output = output, window, cx);
                self.send_sound(cx);
            }
            Pick::Speed(percent) => self.set_speed(percent, cx),
            Pick::Sleep(minutes) => self.sleep(minutes.map(Sleep::after), cx),
            Pick::SleepAtEnd => self.sleep(Some(Sleep::End), cx),
            Pick::ResetStyle => {
                self.set(|s| knob::reset(&STYLE, s), window, cx);
                self.delay_subtitles(0, cx);
            }
            Pick::ResetPicture => self.set(|s| knob::reset(&PICTURE, s), window, cx),
            Pick::Keys => self.toggle_keys(cx),
            Pick::Company(wish) => self.wish(wish, window, cx),
            Pick::Nothing => {}
        }
    }

    pub(super) fn toggle_keys(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.playing {
            (p.keys, p.menu) = (!p.keys, None);
        }
        cx.notify();
    }

    /// The lines of a panel, as they are now.
    pub(super) fn menu_lines(&self, panel: Panel) -> Vec<Line> {
        let Some(p) = &self.playing else { return Vec::new() };
        let s = &self.settings;
        match panel {
            Panel::Root => {
                let subtitle = subtitle_rows(p).into_iter().find_map(|line| match line {
                    Line::Pick { name, on: true, .. } => Some(name),
                    _ => None,
                });
                let mut lines = Vec::new();
                if !p.local() {
                    lines.push(Line::Go(Panel::Quality, quality_now(p)));
                }
                lines.extend([
                    Line::Go(Panel::Tracks, subtitle.unwrap_or_default()),
                    Line::Go(Panel::Subtitles, Knob::Size.text(s.style.size)),
                    Line::Go(Panel::Sound, if p.mute { tr("Coupé", "Muted").into() } else { volume(s.volume) }),
                    Line::Go(Panel::Picture, Knob::Shape.text(Knob::Shape.get(s))),
                ]);
                // Everyone goes at the same speed.
                if !p.shared {
                    lines.push(Line::Go(Panel::Speed, speed_text(p.speed)));
                }
                lines.push(Line::Go(Panel::Sleep, sleep_text(p.sleep, p.what.episode.is_some())));
                lines.extend(self.company_line(p));
                lines.extend([
                    Line::Go(Panel::Facts, String::new()),
                    Line::Do(tr("Raccourcis", "Shortcuts"), Pick::Keys),
                ]);
                lines
            }
            Panel::Quality => quality_lines(p),
            Panel::Tracks => {
                let mut lines = Vec::new();
                let audio = audio_rows(p);
                if !audio.is_empty() {
                    lines.push(Line::Head(tr("Audio", "Audio")));
                    lines.extend(audio);
                }
                lines.push(Line::Head(tr("Sous-titres", "Subtitles")));
                lines.extend(subtitle_rows(p));
                lines.push(Line::Go(Panel::Subtitles, String::new()));
                lines
            }
            Panel::Subtitles => {
                let mut lines: Vec<Line> = STYLE.into_iter().filter(|k| k.useful(s)).map(Line::Knob).collect();
                lines.push(Line::Turn(Turn::Delay, knob::seconds(p.delay)));
                if knob::changed(&STYLE, s) || p.delay != 0 {
                    lines.push(Line::Do(tr("Tout remettre à zéro", "Reset all"), Pick::ResetStyle));
                }
                lines
            }
            Panel::Sound => {
                let mut lines: Vec<Line> =
                    [Knob::Volume, Knob::AudioDelay, Knob::Voices, Knob::Night, Knob::Raw].map(Line::Knob).into();
                lines.push(Line::Go(Panel::Output, self.output_name()));
                lines
            }
            Panel::Output => {
                let (names, at) = self.output_names();
                let row = |(k, (name, code)): (usize, (String, _))| Line::pick(name, k == at, Pick::Output(code));
                names.into_iter().enumerate().map(row).collect()
            }
            Panel::Picture => {
                let wide = p.wide_range();
                let useful = |k: &Knob| *k != Knob::Tone || wide;
                let mut lines: Vec<Line> = PICTURE.into_iter().filter(useful).map(Line::Knob).collect();
                if knob::changed(&PICTURE, s) {
                    lines.push(Line::Do(tr("Tout remettre à zéro", "Reset all"), Pick::ResetPicture));
                }
                lines
            }
            Panel::Speed => {
                let mut lines = vec![Line::Turn(Turn::Speed, speed_text(p.speed))];
                lines.extend(SPEEDS.map(|n| Line::pick(speed_text(n), n == p.speed, Pick::Speed(n))));
                lines
            }
            Panel::Sleep => {
                let left = p.sleep.and_then(|sleep| sleep.left(Instant::now()));
                let mut lines = vec![Line::pick(tr("Jamais", "Never"), p.sleep.is_none(), Pick::Sleep(None))];
                lines.extend(SLEEPS.map(|n| Line::pick(format!("{n} min"), false, Pick::Sleep(Some(n)))));
                let end = sleep_text(Some(Sleep::End), p.what.episode.is_some());
                lines.push(Line::pick(end, p.sleep == Some(Sleep::End), Pick::SleepAtEnd));
                if let Some(left) = left {
                    lines.push(Line::Fact(tr("Pause dans", "Pauses in"), format!("{left} min")));
                }
                lines
            }
            Panel::Facts => facts(p),
            Panel::Company => self.company_lines(),
        }
    }

    /// The outputs of the sound with their names, and the one in use.
    fn output_names(&self) -> (Vec<(String, Option<String>)>, usize) {
        let outputs = self.settings_page.outputs.iter().map(|o| (o.description.clone(), Some(o.name.clone())));
        let desktop = (tr("Celle du bureau", "Desktop default").to_owned(), None);
        let names: Vec<_> = std::iter::once(desktop).chain(outputs).collect();
        let at = names.iter().position(|(_, code)| *code == self.settings.output).unwrap_or(0);
        (names, at)
    }

    fn output_name(&self) -> String {
        let (names, at) = self.output_names();
        names.into_iter().nth(at).map(|(name, _)| name).unwrap_or_default()
    }

    pub(super) fn menu(&self, p: &Playing, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = use_spring("player-menu", if p.menu.is_some() { 1. } else { 0. }, Tune::PANEL, window, cx);
        let lines = self.menu_lines(p.drawn);
        let tall = 2. * PAD + 2. + HEAD_ROW + lines.iter().map(Line::height).sum::<f32>();
        let tall = tall.min((self.motion.frame.h - PLAYER_MENU - MENU_ROOM).max(160.));
        // It changes its size when it goes from one panel to another, not when it opens.
        let turning = open > 0.5 && p.turned.is_some();
        let size = use_spring("player-menu-size", tall, Tune::PANEL, window, cx);
        let tall = if turning { size } else { tall };
        if open < 0.02 {
            return None;
        }
        let (slide, seen) = match p.turned {
            Some((since, further)) if !cx.reduce_motion() => {
                let t = ease_out(ui::anim::since(since).as_secs_f32() / TURN.as_secs_f32());
                if t < 1. {
                    window.request_animation_frame();
                }
                ((1. - t) * if further { SLIDE } else { -SLIDE }, t)
            }
            _ => (0., 1.),
        };
        let mut rows = Vec::with_capacity(lines.len());
        for (k, line) in lines.into_iter().enumerate() {
            rows.push(self.menu_line(k, line, p.row == Some(k), Ink::over_film(), cx));
        }
        let panel = div()
            .id("player-menu")
            .debug_selector(|| "player-menu".into())
            .role(gpui::accesskit::Role::Menu)
            .aria_label(p.drawn.name())
            .absolute()
            .right(px(PLAYER_SIDE + 2.))
            .bottom(px(PLAYER_MENU - 8. * (1. - open)))
            .w(px(WIDTH))
            .h(px(tall.max(0.)))
            .overflow_hidden()
            .rounded(px(18.))
            .bg(over::panel())
            .border_1()
            .border_color(over::line())
            .opacity(open.clamp(0., 1.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("player-menu-lines")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&p.menu_scroll)
                    .p(px(PAD))
                    .child(div().relative().left(px(slide)).opacity(seen).child(self.menu_head(p, cx)).children(rows)),
            );
        Some(panel.into_any_element())
    }

    /// The name of the panel, which leads back to the one before.
    fn menu_head(&self, p: &Playing, cx: &mut Context<Self>) -> AnyElement {
        let row = div()
            .id("menu-back")
            .h(px(HEAD_ROW))
            .px(px(12.))
            .pb(px(4.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(10.))
            .medium(14.5)
            .text_color(over::muted());
        if p.trail.is_empty() {
            return row.child(p.drawn.name()).into_any_element();
        }
        row.debug_selector(|| "menu-back".into())
            .role(gpui::accesskit::Role::Button)
            .aria_label(tr("Retour", "Back"))
            .pl(px(6.))
            .cursor_pointer()
            .hover(|s| s.text_color(over::text()))
            .child(icon("left", 18., over::muted()))
            .child(p.drawn.name())
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.leave_panel(cx);
            }))
            .into_any_element()
    }

    pub(super) fn menu_line(&self, k: usize, line: Line, hot: bool, ink: Ink, cx: &mut Context<Self>) -> AnyElement {
        let tall = line.height();
        let base = |name: SharedString| {
            div()
                .id(("line", k))
                .debug_selector(move || format!("line-{k}"))
                .h(px(tall))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(10.))
                .medium(14.5)
                .when(hot, |d| d.bg(ink.hover))
                .child(div().flex_1().min_w_0().truncate().child(name))
        };
        let note = |text: String| {
            div().flex_none().max_w(px(WIDTH * 0.5)).truncate().body(14.).text_color(ink.muted).child(text)
        };
        let press = |row: gpui::Stateful<gpui::Div>| row.cursor_pointer().hover(|s| s.bg(ink.hover));
        match line {
            Line::Head(text) => {
                let text = div().pt(px(10.)).px(px(12.)).body(13.).text_color(ink.muted).child(text);
                div().h(px(tall)).child(text).into_any_element()
            }
            Line::Fact(name, value) => div()
                .h(px(tall))
                .px(px(12.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(20.))
                .body(14.)
                .child(div().flex_none().text_color(ink.muted).child(name))
                .child(div().min_w_0().truncate().child(value))
                .into_any_element(),
            Line::Who(name, does) => div()
                .h(px(tall))
                .px(px(12.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(20.))
                .medium(14.5)
                .child(div().min_w_0().truncate().child(name))
                .child(note(does.to_owned()))
                .into_any_element(),
            Line::Name(name) => div()
                .h(px(tall))
                .px(px(12.))
                .flex()
                .items_center()
                .body(14.)
                .text_color(ink.muted)
                .child(div().min_w_0().truncate().child(name))
                .into_any_element(),
            Line::Gap => div().h(px(tall)).into_any_element(),
            Line::Main(name, pick) => div()
                .debug_selector(move || format!("line-{k}"))
                .h(px(tall))
                .flex()
                .items_center()
                .child(div().w_full().p(px(3.)).rounded(px(15.)).when(hot, |d| d.bg(ink.muted)).child(
                    Button::new(("main", k), ink.main).icon("play").label(name).wide().on_click(cx.listener(
                        move |this, _, window, cx| {
                            window.focus(&this.focus, cx);
                            this.pick(pick.clone(), window, cx);
                        },
                    )),
                ))
                .into_any_element(),
            Line::Code(name, value, pick) => press(base(name.into()))
                .role(gpui::accesskit::Role::MenuItem)
                .aria_label(format!("{name} {value}"))
                .child(div().flex_none().mono(16.).text_color(ink.text).child(value))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.pick(pick.clone(), window, cx);
                }))
                .into_any_element(),
            Line::Give(name, value, pick) => press(base(name.into()))
                .role(gpui::accesskit::Role::MenuItem)
                .aria_label(format!("{name} {value}"))
                .child(note(value))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.pick(pick.clone(), window, cx);
                }))
                .into_any_element(),
            Line::Go(panel, value) => press(base(panel.name().into()))
                .role(gpui::accesskit::Role::MenuItem)
                .aria_label(panel.name())
                .child(note(value))
                .child(icon("right", 16., ink.muted))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.open_panel(panel, cx);
                }))
                .into_any_element(),
            Line::Pick { name, note: more, on, pick } => press(base(name.clone().into()))
                .role(gpui::accesskit::Role::RadioButton)
                .aria_label(name)
                .children((!more.is_empty()).then(|| note(more)))
                .child(div().size(px(16.)).flex_none().children(on.then(|| icon("check", 16., ink.text))))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.pick(pick.clone(), window, cx);
                }))
                .into_any_element(),
            Line::Do(name, pick) => press(base(name.into()))
                .role(gpui::accesskit::Role::MenuItem)
                .aria_label(name)
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.pick(pick.clone(), window, cx);
                }))
                .into_any_element(),
            Line::Knob(knob) => {
                let more = if knob.kind() == Kind::Switch { 12. } else { 4. };
                base(knob.name().into()).pr(px(more)).child(self.knob(knob, On::Film, cx)).into_any_element()
            }
            Line::Turn(turn, value) => {
                let (id, name) = match turn {
                    Turn::Speed => ("speed", tr("Précise", "Exact")),
                    Turn::Delay => ("sub-delay", tr("Décalage", "Delay")),
                };
                let open = match (turn, self.playing.as_ref()) {
                    (Turn::Speed, Some(p)) => [p.speed > SPEEDS[0], p.speed < SPEEDS[SPEEDS.len() - 1]],
                    _ => [true; 2],
                };
                let stepper = self.stepper(id, value, 72., ["minus", "plus"], open, On::Film, cx, {
                    move |this, up, _, cx| this.turn(turn, up, cx)
                });
                base(name.into()).pr(px(4.)).child(stepper).into_any_element()
            }
        }
    }
}

/// The name of the panel, over its lines.
const HEAD_ROW: f32 = 40.;

fn volume(percent: u8) -> String {
    Knob::Volume.text(usize::from(percent / 5))
}

fn sleep_text(sleep: Option<Sleep>, episode: bool) -> String {
    match sleep {
        None => tr("Jamais", "Never").to_owned(),
        Some(Sleep::End) if episode => tr("Fin de l’épisode", "End of the episode").to_owned(),
        Some(Sleep::End) => tr("Fin du film", "End of the film").to_owned(),
        Some(sleep) => format!("{} min", sleep.left(Instant::now()).unwrap_or(0)),
    }
}

/// `6 Mb/s`, `800 kb/s`
fn rate(kbps: u32) -> String {
    let french = crate::i18n::french();
    let (mega, kilo) = if french { ("Mb/s", "kb/s") } else { ("Mbps", "kbps") };
    match kbps {
        0..1000 => format!("{kbps} {kilo}"),
        _ if kbps < 10_000 && !kbps.is_multiple_of(1000) => {
            let text = format!("{:.1}", f64::from(kbps) / 1000.);
            format!("{} {mega}", if french { text.replace('.', ",") } else { text })
        }
        _ => format!("{} {mega}", (f64::from(kbps) / 1000.).round()),
    }
}

fn lines_name(height: u32) -> String {
    if height == 2160 { "4K".into() } else { format!("{height}p") }
}

/// What a file is, in a few words.
fn version_name(version: &WatchFileVersion) -> String {
    let resolution = match version.resolution.as_str() {
        "2160p" | "4k" => "4K",
        other => other,
    };
    let codec = Some(codec_name(&version.codec_video)).filter(|c| !c.is_empty());
    let range = version.hdr.then(|| "HDR".to_owned());
    let edition = version.edition_raw.clone().filter(|e| !e.trim().is_empty());
    let words = [Some(resolution.to_owned()), codec, range, edition];
    words.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// What is asked for, or what comes once it is there.
fn quality_now(p: &Playing) -> String {
    let load = p.load.as_ref();
    if p.quality == AUTO || load.is_some_and(|l| l.quality == p.quality && l.active.is_none() && l.original) {
        return tr("Originale", "Original").to_owned();
    }
    let rung = load.and_then(|l| l.qualities.iter().find(|q| in_use(p, &q.label)));
    rung.and_then(|q| q.height).map_or_else(|| p.quality.clone(), lines_name)
}

/// Whether this rung is the one that plays, or the one that was just asked for.
fn in_use(p: &Playing, label: &str) -> bool {
    match &p.load {
        Some(load) if load.quality == p.quality && p.quality != AUTO => load.active.as_deref() == Some(label),
        _ => p.quality == label,
    }
}

fn quality_lines(p: &Playing) -> Vec<Line> {
    let mut lines = Vec::new();
    let versions: Vec<&WatchFileVersion> = p.versions().collect();
    // The file of a room is the same for everyone.
    if versions.len() > 1 && !p.shared {
        let here = p.version().map(|v| v.file_id.as_str());
        lines.push(Line::Head(tr("Fichier", "File")));
        lines.extend(versions.into_iter().map(|v| Line::Pick {
            name: version_name(v),
            note: rate((v.bitrate / 1000) as u32),
            on: here == Some(v.file_id.as_str()),
            pick: Pick::Version(v.file_id.clone()),
        }));
        lines.push(Line::Head(tr("Qualité", "Quality")));
    }
    let Some(load) = &p.load else { return lines };
    let source = load.source.bitrate_kbps.filter(|n| *n > 0).map(rate).unwrap_or_default();
    let original = quality_now(p) == tr("Originale", "Original");
    lines.push(Line::Pick {
        name: tr("Originale", "Original").into(),
        note: source,
        on: original,
        pick: Pick::Quality(AUTO.into()),
    });
    lines.extend(load.qualities.iter().map(|q| Line::Pick {
        name: q.height.map(lines_name).or(q.display_name.clone()).unwrap_or_else(|| q.label.clone()),
        note: q.bitrate_kbps.map(rate).unwrap_or_default(),
        on: !original && in_use(p, &q.label),
        pick: Pick::Quality(q.label.clone()),
    }));
    lines.push(Line::Fact(tr("Reçue", "Received"), received(p)));
    lines
}

/// What really comes from the server.
fn received(p: &Playing) -> String {
    let Some(load) = &p.load else { return String::new() };
    let (recipe, source) = (&load.recipe, &load.source);
    let height = recipe.height.or(source.height);
    let width = recipe.width.or(source.width.filter(|_| recipe.height.is_none() || recipe.height == source.height));
    // A wide film has fewer lines than its quality says: the name is the one that was chosen.
    let rung = load.active.as_ref().and_then(|active| load.qualities.iter().find(|q| q.label == *active)?.height);
    let size = rung.map(lines_name).or_else(|| height.map(|h| resolution(width.unwrap_or(h * 16 / 9), h)));
    let codec = recipe.video_codec.as_ref().or(source.video_codec.as_ref()).map(|c| codec_name(c));
    let speed = recipe.bitrate_kbps.or(source.bitrate_kbps).filter(|n| *n > 0).map(rate);
    [size, codec, speed].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// `Français, forcés`. Tracks with the same name also say what their title adds, then their format,
/// then their number.
fn names(tracks: Vec<(Option<&str>, Option<&str>, Vec<&str>)>) -> Vec<String> {
    let known = |text: Option<&str>| text.filter(|t| !t.is_empty() && *t != "und").map(str::to_owned);
    let said: Vec<[Option<String>; 3]> = tracks
        .iter()
        .map(|(spoken, title, flags)| {
            let (spoken, title) = (known(*spoken), known(*title));
            let named = spoken.is_some() || title.is_some();
            let name = spoken.as_deref().map(language).or_else(|| title.clone());
            let name = name.into_iter().chain(flags.iter().map(|f| (*f).to_owned())).collect::<Vec<_>>().join(", ");
            let title = title.zip(spoken);
            let (adds, format) = title.map_or((None, None), |(title, spoken)| {
                (title_adds(&title, &spoken, !flags.is_empty()), title_words(&title).find_map(format_name))
            });
            [named.then(|| capital(&name)), adds, format.map(str::to_owned)]
        })
        .collect();
    let told = |i: usize, parts: usize| -> String {
        said[i][..parts].iter().flatten().cloned().collect::<Vec<_>>().join(", ")
    };
    (0..said.len())
        .map(|i| {
            let number = i + 1;
            if said[i][0].is_none() {
                return format!("{} {number}", tr("Piste", "Track"));
            }
            let alone = |parts: &usize| (0..said.len()).all(|k| k == i || told(k, *parts) != told(i, *parts));
            (1..=3).find(alone).map_or_else(|| format!("{} {number}", told(i, 3)), |parts| told(i, parts))
        })
        .collect()
}

fn title_words(title: &str) -> impl Iterator<Item = &str> {
    title.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

/// What the title of a track says that its language, its flags and its format do not.
fn title_adds(title: &str, spoken: &str, flagged: bool) -> Option<String> {
    let known = |word: &str| {
        let lower = word.to_lowercase();
        language(word) == language(spoken)
            || data::language_named(spoken, &lower)
            || format_name(word).is_some()
            || ["full", "complet", "complets"].contains(&lower.as_str())
            || flagged && ["forced", "forcé", "forcés", "sdh", "cc"].contains(&lower.as_str())
    };
    if !title_words(title).any(known) {
        return Some(title.to_owned());
    }
    let left: Vec<&str> = title_words(title).filter(|w| !known(w)).collect();
    (!left.is_empty()).then(|| left.join(" "))
}

fn format_name(word: &str) -> Option<&'static str> {
    match word.to_ascii_lowercase().as_str() {
        "srt" | "subrip" => Some("SRT"),
        "ass" | "ssa" => Some("ASS"),
        "pgs" | "sup" => Some("PGS"),
        "vobsub" => Some("VobSub"),
        _ => None,
    }
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

fn audio_rows(p: &Playing) -> Vec<Line> {
    let silo = p.version().map(|v| &v.audio_tracks).filter(|t| !t.is_empty());
    let tracks = match silo {
        Some(tracks) => tracks
            .iter()
            .map(|t| (t.language.as_deref(), t.title.as_deref().or(t.embedded_title.as_deref()), vec![]))
            .collect(),
        None => p.tracks_of(TrackKind::Audio).map(|t| (t.lang.as_deref(), t.title.as_deref(), vec![])).collect(),
    };
    let current = p.audio.unwrap_or(0);
    let row = |(k, name): (usize, String)| Line::pick(name, k == current, Pick::Audio(k));
    names(tracks).into_iter().enumerate().map(row).collect()
}

fn subtitle_rows(p: &Playing) -> Vec<Line> {
    let flags = |forced: bool, impaired: bool| {
        let forced = forced.then(|| tr("forcés", "forced"));
        forced.into_iter().chain(impaired.then(|| tr("malentendants", "SDH"))).collect::<Vec<_>>()
    };
    let (tracks, picks): (Vec<_>, Vec<Subtitle>) = if p.local() {
        let tracks = p.tracks_of(TrackKind::Subtitle);
        let row = |t: &'_ player::Track| Subtitle::File(t.id);
        let named = p.tracks_of(TrackKind::Subtitle);
        (
            named.map(|t| (t.lang.as_deref(), t.title.as_deref(), flags(t.forced, false))).collect(),
            tracks.map(row).collect(),
        )
    } else {
        let playable = || p.inventory().iter().filter(|t| !t.unplayable);
        (
            playable()
                .map(|t| (t.language.as_deref(), t.label.as_deref(), flags(t.forced, t.hearing_impaired)))
                .collect(),
            playable().map(|t| Subtitle::Silo(t.track_id.clone())).collect(),
        )
    };
    let nothing = Pick::Subtitle(Subtitle::Nothing);
    let mut rows = vec![Line::pick(tr("Aucun", "None"), p.subtitle == Subtitle::Nothing, nothing)];
    let line = |(name, s): (String, Subtitle)| Line::pick(name, s == p.subtitle, Pick::Subtitle(s));
    rows.extend(names(tracks).into_iter().zip(picks).map(line));
    if !p.local() && p.load.is_some() {
        rows.extend(search_rows(&p.search));
    }
    rows
}

/// Not drawn in the design: not approved yet.
fn search_rows(search: &Search) -> Vec<Line> {
    let row = |name: &str, pick| Line::pick(name, false, pick);
    match search {
        Search::No => vec![row(tr("En chercher d’autres", "Find more"), Pick::Search)],
        Search::Asked | Search::Taken(_) => vec![row(tr("Recherche…", "Searching…"), Pick::Nothing)],
        Search::Found(found) if found.is_empty() => vec![row(tr("Rien trouvé", "Nothing found"), Pick::Nothing)],
        Search::Found(found) => {
            found.iter().take(FOUND).enumerate().map(|(k, s)| row(&s.release_name, Pick::Take(k))).collect()
        }
    }
}

/// What is really displayed, and where it comes from.
fn facts(p: &Playing) -> Vec<Line> {
    let s = &p.stats;
    let video = p.tracks_of(TrackKind::Video).next();
    let source = p.load.as_ref().map(|l| &l.source);
    let width = source.and_then(|s| s.width).or(s.width.and_then(|w| u32::try_from(w).ok()));
    let height = source.and_then(|s| s.height).or(s.height.and_then(|h| u32::try_from(h).ok()));
    let codec = source.and_then(|s| s.video_codec.clone()).or_else(|| video?.codec.clone());
    let range = source.and_then(|s| s.dynamic_range.as_deref()).or(match s.gamma.as_deref() {
        Some("pq") => Some("hdr10"),
        Some("hlg") => Some("hlg"),
        _ => None,
    });
    let file = [
        width.zip(height).map(|(w, h)| resolution(w, h)),
        codec.map(|c| codec_name(&c)),
        range.and_then(range_name).map(str::to_owned),
    ];
    let file = file.into_iter().flatten().collect::<Vec<_>>().join(", ");
    let rate = s.container_fps.filter(|f| *f > 0.).map(|f| {
        let near = if (f - f.round()).abs() < 0.03 { format!("{f:.0}") } else { format!("{f:.2}") };
        let near = if crate::i18n::french() { near.replace('.', ",") } else { near };
        format!("{near} {}", tr("images/s", "fps"))
    });
    let lost = s.dropped_output.unwrap_or(0) + s.dropped_decoder.unwrap_or(0);
    let from = match (p.local(), p.converted()) {
        (true, _) => tr("Ce PC", "This PC"),
        (_, false) => tr("Silo, sans conversion", "Silo, original"),
        (_, true) => tr("Silo, converti", "Silo, converted"),
    };
    let rows = [
        (tr("Fichier", "File"), file),
        (tr("Reçue", "Received"), if p.converted() { received(p) } else { String::new() }),
        // Rushes gives the screen a standard picture: wider ones are brought back to it.
        (tr("À l’écran", "On screen"), "SDR".to_owned()),
        (tr("Cadence", "Frame rate"), rate.unwrap_or_default()),
        (tr("Images perdues", "Lost frames"), lost.to_string()),
        (tr("Vient de", "Source"), from.to_owned()),
    ];
    rows.into_iter().filter(|(_, value)| !value.is_empty()).map(|(name, value)| Line::Fact(name, value)).collect()
}

fn resolution(width: u32, height: u32) -> String {
    match (width, height) {
        (w, h) if w > 3000 || h > 1600 => "4K".into(),
        (w, h) if w > 2200 || h > 1200 => "1440p".into(),
        (w, h) if w > 1500 || h > 800 => "1080p".into(),
        (w, h) if w > 1000 || h > 600 => "720p".into(),
        (_, h) => format!("{h}p"),
    }
}

fn codec_name(codec: &str) -> String {
    match codec.to_ascii_lowercase().as_str() {
        "h264" | "avc" => "H.264".into(),
        "hevc" | "h265" => "HEVC".into(),
        "mpeg2video" => "MPEG-2".into(),
        "mpeg4" => "MPEG-4".into(),
        other => other.to_uppercase(),
    }
}

fn range_name(range: &str) -> Option<&'static str> {
    match range.to_ascii_lowercase().as_str() {
        "hdr10" | "hdr" => Some("HDR10"),
        "hdr10_plus" | "hdr10+" | "hdr10plus" => Some("HDR10+"),
        "hlg" => Some("HLG"),
        r if r.starts_with("dolby_vision") || r.starts_with("dv") => Some("Dolby Vision"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_are_told_apart() {
        crate::i18n::set_french(true);
        let named = names(vec![
            (Some("fre"), Some("VFF"), vec![]),
            (Some("fra"), Some("VFQ"), vec![]),
            (Some("eng"), Some("Original"), vec![]),
            (Some("und"), None, vec![]),
            (Some("eng"), None, vec!["forcés"]),
        ]);
        assert_eq!(named, ["Français, VFF", "Français, VFQ", "Anglais", "Piste 4", "Anglais, forcés"]);
        // As a release names them: the language again, and the format.
        let named = names(vec![
            (Some("fre"), Some("FR Forced : SRT"), vec!["forcés"]),
            (Some("fre"), Some("FR Full : SRT"), vec![]),
            (Some("fre"), Some("French (Canada)"), vec![]),
            (Some("eng"), Some("ENG Full : SRT"), vec![]),
            (Some("fre"), Some("FR Forced : PGS"), vec!["forcés"]),
            (Some("fre"), Some("FR Full : PGS"), vec![]),
            (Some("ita"), None, vec![]),
            (Some("ita"), None, vec![]),
        ]);
        assert_eq!(
            named,
            [
                "Français, forcés, SRT",
                "Français, SRT",
                "Français, Canada",
                "Anglais",
                "Français, forcés, PGS",
                "Français, PGS",
                "Italien 7",
                "Italien 8"
            ]
        );
    }

    #[test]
    fn a_speed_of_data_is_short() {
        crate::i18n::set_french(true);
        assert_eq!([800, 1500, 6000, 25_400].map(rate), ["800 kb/s", "1,5 Mb/s", "6 Mb/s", "25 Mb/s"]);
    }

    #[test]
    fn a_wide_film_keeps_the_name_of_its_format() {
        assert_eq!(
            (resolution(3840, 1600), resolution(1920, 800), resolution(1280, 534)),
            ("4K".into(), "1080p".into(), "720p".into())
        );
    }
}
