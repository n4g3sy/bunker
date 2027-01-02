//! A channel that plays. One at a time, but for [`super::multi`]: most providers count the streams of an account, and
//! close the ones too many.

use std::time::{Duration, Instant};

use feeds::Store;
use feeds::store::Key;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, FontWeight, MouseButton, SharedString, Task, Window, div, linear_color_stop, linear_gradient,
    px,
};
use jiff::Timestamp;
use library::Art;
use player::{EndReason, LoadRequest, PlayerEvent, PlayerStats, Track, TrackKind};
use ui::anim::{use_opening, use_spring};
use ui::spring::Tune;
use ui::theme::Type;
use ui::{Slider, icon, night, night::film};

use super::list::{self, List, share};
use super::look::{around, line, popping, press, square};
use super::{Live, Told};
use crate::desktop::Now;
use crate::engine::Engine;
use crate::heap;
use crate::report::{self, Fault};
use crate::screen::Seen;
use crate::settings::Sight;

/// The controls leave this long after the pointer.
pub(super) const CALM: Duration = Duration::from_millis(2800);
/// A channel that stops is asked for again after these pauses, then not any more. A provider that counts streams needs
/// a moment to see that the last one is closed.
const AGAIN: [u64; 7] = [500, 1000, 2000, 4000, 8000, 15000, 30000];
/// It played this long: the next time it stops, the pauses start again from the first.
pub(super) const WELL: Duration = Duration::from_secs(20);
/// After a longer pause, the channel is opened again rather than going on in the past.
const PAST: Duration = Duration::from_secs(10);
/// One step of the volume, in percent.
const STEP: i32 = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Stage {
    /// Asked for, and nothing came yet.
    Opening,
    Playing,
    /// It stopped, and is asked for again.
    Again,
    /// It was asked for too many times.
    Lost,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Panel {
    Tracks,
    Facts,
}

/// A channel that was asked for, with all it takes to go on while the page shows another playlist, or after it left its
/// own.
pub(super) struct Held {
    /// Its number in the list on screen. None of them while it is not there.
    pub channel: usize,
    pub playlist: i64,
    pub key: Key,
    pub name: SharedString,
    pub logo: Option<Art>,
    pub request: LoadRequest,
}

impl Held {
    pub fn new(playlist: i64, list: &List, channel: usize) -> Option<Self> {
        let item = list.channels.get(channel)?;
        let (key, name, logo) = (item.key(), item.name.clone(), item.logo.clone());
        Some(Self { channel, playlist, key, name, logo, request: request(item) })
    }

    /// Another list is on screen, or a newer copy of the same one: the next time it is asked for is with what its
    /// playlist says now. A channel of another playlist is never taken for it, whatever its name.
    pub fn follow(&mut self, playlist: Option<i64>, list: &List) {
        let here = playlist == Some(self.playlist);
        let found = here.then(|| list.find(&self.key).or_else(|| list.at(&self.request.url))).flatten();
        match found.and_then(|channel| Self::new(self.playlist, list, channel)) {
            Some(held) => *self = held,
            None => self.channel = usize::MAX,
        }
    }
}

pub struct Watch {
    pub(super) held: Held,
    stage: Stage,
    since: Instant,
    tries: usize,
    /// Pictures up to this one are of the channel before.
    before: u64,
    /// Width over height.
    aspect: f32,
    size: (u32, u32),
    dressed: Vec<(&'static str, String)>,
    paused: Option<Instant>,
    tracks: Vec<Track>,
    pub panel: Option<Panel>,
    stats: PlayerStats,
    moved: Instant,
    pub full: bool,
    again: Task<()>,
    /// Once it is lost, when it can be a fault of the app.
    fault: Option<Fault>,
}

/// How long to wait before the channel is asked for again.
pub(super) fn pause(tries: usize) -> Option<Duration> {
    AGAIN.get(tries).copied().map(Duration::from_millis)
}

fn track(track: &Track) -> String {
    let language = track.lang.as_deref().map(crate::data::language);
    let name = track.title.clone().filter(|t| !t.is_empty());
    match (language, name) {
        (Some(language), Some(name)) => format!("{language}, {name}"),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => format!("Track {}", track.id),
    }
}

/// What the player is asked for.
pub(super) fn request(channel: &list::Channel) -> LoadRequest {
    let mut request = LoadRequest::new(channel.address.reveal());
    request.headers = channel.headers.iter().map(|(name, value)| (name.clone(), value.reveal().into())).collect();
    (request.without_subtitles, request.live) = (true, true);
    request
}

impl Live {
    pub(crate) fn watch(&mut self, channel: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(held) = self.playlist.and_then(|playlist| Held::new(playlist, &self.list, channel)) else { return };
        if std::mem::take(&mut self.small) {
            cx.emit(Told::Small(false));
        }
        self.leave_multi(cx);
        let full = self.watch.as_ref().is_some_and(|w| w.full);
        self.watch = Some(Watch {
            held,
            stage: Stage::Opening,
            since: Instant::now(),
            tries: 0,
            before: 0,
            aspect: 16. / 9.,
            size: (0, 0),
            dressed: Vec::new(),
            paused: None,
            tracks: Vec::new(),
            panel: None,
            stats: PlayerStats::default(),
            moved: Instant::now(),
            full,
            again: Task::ready(()),
            fault: None,
        });
        self.hot = self.shown.iter().position(|k| *k == channel);
        self.guide.at = None;
        window.focus(&self.focus, cx);
        self.load(cx);
    }

    /// Asks for the channel, with a new player if there is none yet.
    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(watch) = &mut self.watch else { return };
        let Some(engine) = &self.engine else {
            if !std::mem::replace(&mut self.starting, true) {
                let made = cx.background_executor().spawn(async { Engine::new() });
                cx.spawn(async move |this, cx| {
                    let made = made.await;
                    _ = this.update(cx, |this, cx| {
                        this.starting = false;
                        match made {
                            // The page was left while it was made: a film may be waiting for its turn.
                            Ok(_) if !this.open && !this.small => {}
                            Ok(engine) => {
                                this.listen(&engine, cx);
                                this.engine = Some(engine);
                                this.load(cx);
                            }
                            Err(error) => {
                                log::error!("no player: {error}");
                                if let Some(watch) = &mut this.watch {
                                    watch.stage = Stage::Lost;
                                    watch.fault = Some(Fault::new("Video does not start on this PC."));
                                }
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            return;
        };
        // While it is asked for again, its last picture stays.
        if watch.stage == Stage::Opening {
            watch.before = engine.film().and_then(|f| f.picture()).map_or(0, |p| p.sequence());
        }
        (watch.paused, watch.since) = (None, Instant::now());
        let sound = !self.mute;
        engine.tell(|p| p.set_mute(!sound));
        engine.tell(|p| p.load(&watch.held.request));
        self.tell_desktop(cx);
        cx.notify();
    }

    fn listen(&mut self, engine: &Engine, cx: &mut Context<Self>) {
        let (frames, events) = (engine.frames.clone(), engine.events.clone());
        let frames = cx.spawn(async move |this, cx| {
            while frames.recv_async().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        let events = cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv_async().await {
                if this.update(cx, |this, cx| this.player_said(event, cx)).is_err() {
                    break;
                }
            }
        });
        self.listening = vec![frames, events];
    }

    fn player_said(&mut self, event: PlayerEvent, cx: &mut Context<Self>) {
        let Some(watch) = &mut self.watch else { return };
        match event {
            PlayerEvent::VideoSize(w, h) if w > 0 && h > 0 => watch.aspect = w as f32 / h as f32,
            PlayerEvent::Tracks(tracks) => watch.tracks = tracks,
            PlayerEvent::Restarted => {
                log::info!("the channel plays after {:?}", watch.since.elapsed());
                (watch.stage, watch.since, watch.moved) = (Stage::Playing, Instant::now(), Instant::now());
                let (playlist, name) = (watch.held.playlist, watch.held.name.clone());
                self.remember(playlist, name);
                self.tell_desktop(cx);
            }
            PlayerEvent::Ended(EndReason::Eof) => self.lost("it ended", cx),
            PlayerEvent::Failed(error) => self.lost(&error, cx),
            _ => return,
        }
        cx.notify();
    }

    /// The home page shows the channels that were watched last.
    pub(super) fn remember(&self, source: i64, name: SharedString) {
        let file = self.file.clone();
        drop(self.run_blocking(move || {
            let kept = Store::open(&file).and_then(|store| store.watched(source, &name, Timestamp::now()));
            if let Err(error) = kept {
                log::warn!("the channel is not remembered: {error}");
            }
            Ok(())
        }));
    }

    /// A channel has no end: when it stops, it is asked for again.
    fn lost(&mut self, why: &str, cx: &mut Context<Self>) {
        let Some(watch) = &mut self.watch else { return };
        if watch.stage == Stage::Playing && watch.since.elapsed() > WELL {
            watch.tries = 0;
        }
        log::info!("the channel stopped, try {}: {}", watch.tries, tv_safe(why));
        let Some(wait) = pause(watch.tries) else {
            watch.stage = Stage::Lost;
            watch.fault = Fault::of_channel("A channel does not play.", why);
            return self.tell_desktop(cx);
        };
        watch.tries += 1;
        if watch.stage != Stage::Opening {
            watch.stage = Stage::Again;
        }
        watch.again = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            _ = this.update(cx, |this, cx| this.load(cx));
        });
    }

    /// Asked by the user, after the app gave up.
    fn insist(&mut self, cx: &mut Context<Self>) {
        if let Some(watch) = &mut self.watch {
            (watch.tries, watch.stage) = (0, Stage::Again);
        }
        self.load(cx);
    }

    /// Closes the stream at once: the account may have only one.
    pub fn stop_watching(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(watch) = self.watch.take() else { return };
        if watch.full && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        if let Some(engine) = &self.engine {
            engine.tell(|p| p.stop());
        }
        heap::give_back_soon(cx);
        self.idle = Instant::now();
        self.tell_desktop(cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn pause_or_go_on(&mut self, cx: &mut Context<Self>) {
        let Some(watch) = &mut self.watch else { return };
        watch.moved = Instant::now();
        match (watch.stage, watch.paused) {
            (Stage::Lost, _) => return self.insist(cx),
            (Stage::Playing, None) => {
                watch.paused = Some(Instant::now());
                if let Some(engine) = &self.engine {
                    engine.tell(|p| p.pause());
                }
            }
            (_, Some(since)) if since.elapsed() > PAST => {
                watch.stage = Stage::Again;
                return self.load(cx);
            }
            (_, Some(_)) => {
                watch.paused = None;
                if let Some(engine) = &self.engine {
                    engine.tell(|p| p.play());
                }
            }
            _ => {}
        }
        self.tell_desktop(cx);
        cx.notify();
    }

    /// The next channel of the list on screen, or the one before.
    pub fn zap(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        // From the sport page, between the channels of the match.
        let shown = if self.sport_on { self.sport.channels() } else { self.shown.clone() };
        let count = shown.len();
        let Some(at) = self.watch.as_ref().and_then(|w| shown.iter().position(|k| *k == w.held.channel)) else {
            return;
        };
        let to = if forward { (at + 1) % count } else { (at + count - 1) % count };
        if to != at {
            // It stays in the window it is in.
            let small = std::mem::take(&mut self.small);
            self.watch(shown[to], window, cx);
            self.small = small;
        }
    }

    pub fn set_volume(&mut self, volume: u8, cx: &mut Context<Self>) {
        self.settings.volume = volume.min(100);
        self.mute = false;
        self.tell_sound(cx);
    }

    pub(super) fn turn_volume(&mut self, by: i32, cx: &mut Context<Self>) {
        let volume = (i32::from(self.settings.volume) + by).clamp(0, 100);
        self.set_volume(volume as u8, cx);
    }

    pub fn turn_mute(&mut self, cx: &mut Context<Self>) {
        self.mute = !self.mute;
        self.tell_sound(cx);
    }

    fn tell_sound(&mut self, cx: &mut Context<Self>) {
        if let Some(watch) = &mut self.watch {
            watch.moved = Instant::now();
        }
        if let Some(engine) = &self.engine {
            let (volume, mute) = (self.settings.volume, self.mute);
            engine.tell(|p| p.set_option("volume", &volume.to_string()).map(drop));
            engine.tell(|p| p.set_mute(mute));
        }
        self.multi_sound();
        cx.emit(Told::Volume(self.settings.volume));
        cx.notify();
    }

    fn toggle_full(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(watch) = &mut self.watch {
            watch.full = !window.is_fullscreen();
            watch.moved = Instant::now();
        }
        window.toggle_fullscreen();
        cx.notify();
    }

    fn toggle_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        if let Some(watch) = &mut self.watch {
            watch.panel = (watch.panel != Some(panel)).then_some(panel);
            watch.moved = Instant::now();
        }
        self.read_stats();
        cx.notify();
    }

    fn read_stats(&mut self) {
        if let Some(watch) = self.watch.as_mut().filter(|w| w.panel == Some(Panel::Facts))
            && let Some(player) = self.engine.as_ref().and_then(|e| e.player())
        {
            watch.stats = player.stats();
        }
    }

    /// Twice a second while a channel plays: the controls leave, and the numbers follow.
    pub(super) fn follow_watch(&mut self, cx: &mut Context<Self>) {
        self.read_stats();
        if self.watch.is_some() || self.multi.on {
            cx.notify();
        }
    }

    /// What the small window shows. None when no channel plays.
    pub fn seen(&self) -> Option<Seen> {
        let watch = self.watch.as_ref()?;
        let picture = self.engine.as_ref().and_then(|e| e.film()?.picture()).filter(|p| p.sequence() > watch.before);
        let name = watch.held.name.to_string();
        let says = match watch.stage {
            Stage::Opening => Some("Opening the channel…"),
            Stage::Again => Some("Trying again…"),
            Stage::Lost => Some("This channel is not answering."),
            Stage::Playing => None,
        };
        Some(Seen {
            picture: picture.map(|p| (p, 1.)),
            aspect: watch.aspect,
            title: self.list.on(watch.held.channel, &self.on).map_or(name, |p| p.title.clone()),
            on: watch.paused.is_none() && watch.stage != Stage::Lost,
            level: if self.mute { 0 } else { self.settings.volume },
            share: None,
            says: says.map(Into::into),
        })
    }

    /// The channel goes to its own window, or this page has it again.
    pub fn set_small(&mut self, small: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.small = small;
        if let Some(watch) = &mut self.watch {
            watch.panel = None;
            // The next size is given to mpv at once.
            watch.size = (0, 0);
            if small && std::mem::take(&mut watch.full) && window.is_fullscreen() {
                window.toggle_fullscreen();
            }
        }
        cx.notify();
    }

    /// The size of the picture in its own window, in pixels of the screen, and its height in those of the layout.
    pub fn size_small(&mut self, size: (u32, u32), height: f32) {
        let Some((watch, engine)) = self.watch.as_mut().zip(self.engine.as_ref()).filter(|_| self.small) else {
            return;
        };
        if let Some(film) = engine.film().filter(|_| watch.size != size) {
            watch.size = size;
            film.set_size(size.0, size.1);
            if let Some(player) = engine.player() {
                let sight = Sight { window: height, picture: height, covered: 0. };
                self.settings.apply(player, sight, &mut watch.dressed);
            }
        }
    }

    pub(super) fn tell_desktop(&self, cx: &mut Context<Self>) {
        if self.multi.on {
            return cx.emit(Told::Showing(self.multi_now()));
        }
        let now = self.watch.as_ref().map(|w| {
            let playing = w.paused.is_none() && w.stage != Stage::Lost;
            Now { title: w.held.name.to_string(), length: 0., position: 0., playing }
        });
        cx.emit(Told::Showing(now));
    }

    /// Returns whether the key means something.
    pub(super) fn watch_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "escape" if self.watch.as_ref().is_some_and(|w| w.panel.is_some()) => {
                if let Some(watch) = &mut self.watch {
                    watch.panel = None;
                }
                cx.notify();
            }
            "escape" if window.is_fullscreen() => self.toggle_full(window, cx),
            "escape" | "backspace" => self.stop_watching(window, cx),
            "space" => self.pause_or_go_on(cx),
            "f" => self.toggle_full(window, cx),
            "v" => cx.emit(Told::Small(true)),
            "m" => self.turn_mute(cx),
            "+" | "=" | "add" => self.turn_volume(STEP, cx),
            "-" | "subtract" => self.turn_volume(-STEP, cx),
            "up" | "pageup" => self.zap(false, window, cx),
            "down" | "pagedown" => self.zap(true, window, cx),
            "c" => self.toggle_panel(Panel::Tracks, cx),
            "i" => self.toggle_panel(Panel::Facts, cx),
            _ => return false,
        }
        true
    }

    pub(super) fn watch_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.small {
            return None;
        }
        let view = ui::frame::view(window);
        let (vw, vh) = (f32::from(view.width), f32::from(view.height));
        let watch = self.watch.as_mut()?;
        let (w, h) = if vw / vh > watch.aspect { (vh * watch.aspect, vh) } else { (vw, vw / watch.aspect) };
        let scale = window.scale_factor();
        let size = ((w * scale).round() as u32, (h * scale).round() as u32);
        if let Some(engine) = &self.engine
            && (size != watch.size || watch.dressed.is_empty())
        {
            watch.size = size;
            if let Some(film) = engine.film() {
                film.set_size(size.0, size.1);
            }
            if let Some(player) = engine.player() {
                self.settings.apply(player, Sight { window: vh, picture: h, covered: 0. }, &mut watch.dressed);
            }
        }
        let before = watch.before;
        let picture = self.engine.as_ref().and_then(|e| e.film()?.picture()).filter(|p| p.sequence() > before);
        let shown = picture.is_some();
        let film = picture.map(|picture| {
            div().absolute().left(px((vw - w) / 2.)).top(px((vh - h) / 2.)).w(px(w)).h(px(h)).child(stage::film(
                picture,
                stage::Fit::Cover,
                px(0.),
            ))
        });
        let up = watch.stage != Stage::Playing
            || watch.paused.is_some()
            || watch.panel.is_some()
            || watch.moved.elapsed() < CALM;
        if !up {
            cx.hide_cursor_until_mouse_moves();
        }
        let watch = self.watch.as_ref()?;
        let page = div()
            .id("watch")
            .absolute()
            .inset_0()
            .bg(gpui::black())
            .on_mouse_move(cx.listener(|this, _, _, cx| {
                if let Some(watch) = &mut this.watch {
                    watch.moved = Instant::now();
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    let Some(watch) = &mut this.watch else { return };
                    if watch.panel.take().is_none() && event.click_count == 2 {
                        this.toggle_full(window, cx);
                    }
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _, cx| {
                let by = f32::from(event.delta.pixel_delta(px(20.)).y);
                if by.abs() >= 1. {
                    this.turn_volume(if by > 0. { STEP } else { -STEP }, cx);
                }
            }))
            .children(film)
            .children(self.waiting(watch, shown, cx));
        // They come quickly, and take their time to leave.
        let tune = if up { Tune::FADE } else { Tune::CONTROLS };
        let there = use_spring("watch-controls", f32::from(up), tune, window, cx).clamp(0., 1.);
        let controls = (up || there > 0.02).then(|| self.watch_controls(watch, window, cx));
        let controls = controls.map(|c| div().absolute().inset_0().opacity(there).child(c));
        Some(page.children(controls).into_any_element())
    }

    /// In the middle, while there is nothing to look at.
    fn waiting(&self, watch: &Watch, shown: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = match watch.stage {
            Stage::Playing if shown => return None,
            // Sound without a picture: a radio.
            Stage::Playing => "Sound only",
            Stage::Opening if watch.tries == 0 => "Opening the channel…",
            Stage::Opening | Stage::Again => "The channel stopped. Trying again…",
            Stage::Lost => "This channel is not answering.",
        };
        let again = (watch.stage == Stage::Lost).then(|| {
            let _dark = night::on_side(false);
            super::look::action("again", "Try again", false).on_click(cx.listener(|this, _, _, cx| this.insist(cx)))
        });
        let fault = watch.fault.clone().filter(|_| watch.stage == Stage::Lost);
        let report = fault.map(|fault| report::link("report-channel", fault).text_color(film::ink()));
        let panel = div()
            .flex()
            .items_center()
            .gap(px(16.))
            .px(px(20.))
            .py(px(14.))
            .rounded(px(16.))
            .bg(film::glass())
            .medium(15.)
            .text_color(film::ink())
            .child(text)
            .children(report)
            .children(again);
        Some(div().absolute().inset_0().flex().items_center().justify_center().child(panel).into_any_element())
    }

    fn watch_controls(&self, watch: &Watch, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let glass = (film::glass(), film::control(), film::ink());
        let now = Timestamp::now();
        let programme = self.list.on(watch.held.channel, &self.on);
        let name = watch.held.name.clone();
        let (title, below): (SharedString, SharedString) = match programme {
            Some(p) => (p.title.clone().into(), name),
            None => (name, "Live".into()),
        };
        let clear = film::shade(0.);
        let head = div()
            .absolute()
            .left_0()
            .right_0()
            .top_0()
            .h(px(150.))
            .bg(linear_gradient(180., linear_color_stop(film::shade(0.7), 0.), linear_color_stop(clear, 1.)))
            .child(
                div()
                    .absolute()
                    .left(px(24.))
                    .right(px(24.))
                    .top(px(22.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(
                        square("watch-back", "Back", "left", 44., glass)
                            .on_click(cx.listener(|this, _, window, cx| this.stop_watching(window, cx))),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .child(div().medium(18.).font_weight(FontWeight::BOLD).truncate().child(title))
                            .child(div().body(13.5).text_color(film::muted()).truncate().child(below)),
                    ),
            );
        let time = programme.map(|p| {
            let clock = |at: Timestamp| at.to_zoned(jiff::tz::TimeZone::system()).strftime("%-I:%M %P").to_string();
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .medium(14.)
                .child(clock(p.start))
                .child(div().flex_1().child(line(share(p, now), 5., film::track(), film::ink())))
                .child(clock(p.stop))
        });
        let white = (film::ink(), film::muted(), film::bg());
        let on = watch.paused.is_none() && watch.stage != Stage::Lost;
        let panel_button = |panel, id, name, glyph, cx: &mut Context<Self>| {
            let colors =
                if watch.panel == Some(panel) { (film::control(), film::control(), film::ink()) } else { glass };
            square(id, name, glyph, 48., colors)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_panel(panel, cx)))
        };
        let level = if self.mute { 0 } else { self.settings.volume };
        let live = cx.entity().downgrade();
        let slider = Slider::new("live-volume", "Volume", f32::from(level) / 100., move |share, _, cx| {
            _ = live.update(cx, |this, cx| this.set_volume((share * 100.).round() as u8, cx));
        });
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                square("watch-play", if on { "Pause" } else { "Play" }, if on { "pause" } else { "play" }, 48., white)
                    .on_click(cx.listener(|this, _, _, cx| this.pause_or_go_on(cx))),
            )
            .child(
                square("watch-prev", "Previous channel", "prev", 48., glass)
                    .on_click(cx.listener(|this, _, window, cx| this.zap(false, window, cx))),
            )
            .child(
                square("watch-next", "Next channel", "next", 48., glass)
                    .on_click(cx.listener(|this, _, window, cx| this.zap(true, window, cx))),
            )
            .child(
                square("watch-mute", "Mute", if level == 0 { "mute" } else { "vol" }, 48., glass)
                    .on_click(cx.listener(|this, _, _, cx| this.turn_mute(cx))),
            )
            .child(slider.width(110.).over_film())
            .child(live_mark(watch.stage == Stage::Playing && watch.paused.is_none()))
            .child(div().flex_1())
            .children(self.list.channels.get(watch.held.channel).map(|_| {
                let channel = watch.held.channel;
                let on = self.stars.contains(&channel);
                let (name, glyph) =
                    if on { ("Remove from favourites", "star") } else { ("Add to favourites", "unstar") };
                let ink = if on { film::warning() } else { film::ink() };
                let glyph = popping(format!("pop-{channel}"), on, icon(glyph, 20., ink));
                around("watch-star", name, glyph, 48., (film::glass(), film::control()))
                    .on_click(cx.listener(move |this, _, _, cx| this.star(channel, cx)))
            }))
            .children((self.settings.multiview > 0 && watch.held.channel < self.list.channels.len()).then(|| {
                square("watch-beside", "Watch another channel beside it", "multi", 48., glass)
                    .on_click(cx.listener(|this, _, window, cx| this.watch_beside(window, cx)))
            }))
            .child(panel_button(Panel::Facts, "watch-facts", "Stream details", "info", cx))
            .child(panel_button(Panel::Tracks, "watch-tracks", "Audio and subtitles", "cc", cx))
            .child(
                square("watch-small", "Picture in Picture", "pip", 48., glass)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Told::Small(true)))),
            )
            .child(
                square("watch-full", "Full screen", if watch.full { "min" } else { "max" }, 48., glass)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_full(window, cx))),
            );
        let foot = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .pt(px(110.))
            .pb(px(22.))
            .px(px(24.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .bg(linear_gradient(0., linear_color_stop(film::shade(0.88), 0.), linear_color_stop(clear, 1.)))
            .children(time)
            .child(buttons);
        let panel = watch.panel.map(|panel| match panel {
            Panel::Tracks => self.tracks_panel(watch, cx),
            Panel::Facts => facts_panel(&watch.stats),
        });
        div()
            .absolute()
            .inset_0()
            .text_color(film::ink())
            .child(head)
            .child(foot)
            .children(panel.map(|panel| {
                // From the button under it.
                let name = if watch.panel == Some(Panel::Facts) { "facts" } else { "tracks" };
                let (shown, away) = use_opening(name, 8., window, cx);
                div()
                    .absolute()
                    .right(px(24.))
                    .bottom(px(124. - away))
                    .opacity(shown)
                    .p(px(18.))
                    .rounded(px(20.))
                    .bg(film::sheet())
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(panel)
            }))
            .into_any_element()
    }

    fn tracks_panel(&self, watch: &Watch, cx: &mut Context<Self>) -> AnyElement {
        let line = |id: SharedString, label: String, on: bool| {
            press(id, label.clone())
                .h(px(40.))
                .px(px(12.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .rounded(px(10.))
                .when(on, |d| d.bg(film::control()))
                .hover(|s| s.bg(film::raised()))
                .medium(14.)
                .child(div().min_w_0().truncate().child(label))
                .children(on.then(|| icon("check", 16., film::ink())))
        };
        let column = |name: &'static str, kind: TrackKind, cx: &mut Context<Self>| {
            let of: Vec<_> = watch.tracks.iter().filter(|t| t.kind == kind).collect();
            let off = (kind == TrackKind::Subtitle).then(|| {
                line("sub-off".into(), "Off".into(), !of.iter().any(|t| t.selected))
                    .on_click(cx.listener(move |this, _, _, cx| this.choose_track(kind, None, cx)))
            });
            let none = (of.is_empty() && kind != TrackKind::Subtitle)
                .then(|| div().px(px(12.)).body(14.).text_color(film::muted()).child("None"));
            let lines: Vec<_> = of
                .iter()
                .map(|t| {
                    let id = t.id;
                    line(format!("{name}-{id}").into(), track(t), t.selected)
                        .on_click(cx.listener(move |this, _, _, cx| this.choose_track(kind, Some(id), cx)))
                })
                .collect();
            div()
                .w(px(185.))
                .child(
                    div()
                        .pl(px(12.))
                        .pb(px(8.))
                        .medium(14.)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(film::muted())
                        .child(name),
                )
                .children(off)
                .children(none)
                .children(lines)
        };
        div()
            .flex()
            .gap(px(14.))
            .child(column("Audio", TrackKind::Audio, cx))
            .child(column("Subtitles", TrackKind::Subtitle, cx))
            .into_any_element()
    }

    fn choose_track(&mut self, kind: TrackKind, id: Option<i64>, cx: &mut Context<Self>) {
        if let Some(engine) = &self.engine {
            engine.tell(|p| if kind == TrackKind::Subtitle { p.select_subtitle(id) } else { p.select_audio(id) });
        }
        cx.notify();
    }
}

fn live_mark(on: bool) -> impl IntoElement {
    div()
        .ml(px(10.))
        .h(px(24.))
        .px(px(9.))
        .flex()
        .items_center()
        .rounded(px(7.))
        .bg(if on { film::live() } else { film::control() })
        .medium(12.5)
        .font_weight(FontWeight::BOLD)
        .child("Live")
}

fn facts_panel(stats: &PlayerStats) -> AnyElement {
    let or = |text: Option<String>| text.unwrap_or_else(|| "Unknown".into());
    let size = stats.width.zip(stats.height).map(|(w, h)| format!("{w} × {h}"));
    let decoder = match stats.hwdec.as_deref() {
        None | Some("no") => "Processor".to_owned(),
        Some(name) => format!("Graphics card ({name})"),
    };
    let lost = stats.dropped_output.unwrap_or(0) + stats.dropped_decoder.unwrap_or(0);
    let facts = [
        ("Picture", or(size)),
        // `H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10`: its first name is enough.
        ("Video", or(stats.video_codec.as_ref().and_then(|c| c.split(" / ").next()).map(str::to_owned))),
        ("Frame rate", or(stats.container_fps.map(|f| format!("{f:.0} fps")))),
        ("Decoded by", decoder),
        ("Lost frames", lost.to_string()),
        ("Sound", or(stats.audio_codec.clone())),
        ("Read ahead", or(stats.cache_secs.map(|s| format!("{s:.0} s")))),
    ];
    let lines = facts.map(|(name, value)| {
        div()
            .flex()
            .justify_between()
            .gap(px(20.))
            .child(div().flex_none().text_color(film::muted()).child(name))
            .child(div().min_w_0().truncate().child(value))
    });
    div().w(px(384.)).flex().flex_col().gap(px(10.)).medium(14.).children(lines).into_any_element()
}

/// What the player says can repeat the address, and the login in it.
pub(super) fn tv_safe(text: &str) -> &str {
    if text.contains("://") { "it cannot be opened" } else { text }
}

/// For the page of the channels.
pub(super) fn on_card(programme: &tv::guide::Programme, now: Timestamp) -> (String, f32) {
    (list::left(programme, now), share(programme, now))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_that_stops_is_asked_for_less_and_less_often() {
        let pauses: Vec<_> = (0..).map_while(pause).collect();
        assert_eq!(pauses.len(), AGAIN.len());
        assert!(pauses.is_sorted());
    }

    fn list(text: &str) -> List {
        let mut store = Store::in_memory().unwrap();
        let id = store.add("l", &feeds::Origin::Playlist(feeds::Place::File("l".into()))).unwrap();
        store.put_channels(id, &tv::playlist::parse(text), &feeds::fetch::Version::default()).unwrap();
        List::read(&store, id).unwrap()
    }

    #[test]
    fn a_channel_goes_on_without_its_list() {
        let mine = list("#EXTM3U\n#EXTINF:-1,One\nhttp://h/old/1\n#EXTINF:-1,Two\nhttp://h/old/2\n");
        let other = list("#EXTM3U\n#EXTINF:-1,Two\nhttp://other/2\n");
        let mut held = Held::new(1, &mine, 1).unwrap();
        held.follow(Some(2), &other);
        assert_eq!((held.channel, held.request.url.as_str()), (usize::MAX, "http://h/old/2"), "the name is not enough");
        held.follow(Some(1), &mine);
        assert_eq!(held.channel, 1, "back in its own list");

        let login = list("#EXTM3U\n#EXTINF:-1,Two\nhttp://h/new/2\n#EXTINF:-1,One\nhttp://h/new/1\n");
        held.follow(Some(1), &login);
        assert_eq!((held.channel, held.request.url.as_str()), (0, "http://h/new/2"));
        let renamed = list("#EXTM3U\n#EXTINF:-1,Two: a match\nhttp://h/new/2\n");
        held.follow(Some(1), &renamed);
        assert_eq!((held.channel, held.name.as_ref()), (0, "Two: a match"));
        held.follow(Some(1), &list("#EXTM3U\n#EXTINF:-1,One\nhttp://h/new/1\n"));
        assert_eq!((held.channel, held.request.url.as_str()), (usize::MAX, "http://h/new/2"), "it left its playlist");
    }

    #[test]
    fn the_log_never_holds_an_address() {
        assert_eq!(tv_safe("Failed to open http://h/user/password/1.ts."), "it cannot be opened");
        assert_eq!(tv_safe("loading failed"), "loading failed");
    }
}
