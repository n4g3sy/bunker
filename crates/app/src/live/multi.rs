//! Several channels side by side. Each is one more stream of the provider, so it is off until the user says how many
//! the provider allows. One of them has the sound.

use std::time::Instant;

use feeds::store::Key;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, Focusable, FontWeight, MouseButton, SharedString, Stateful, Task, Window, div, px,
    uniform_list,
};
use library::Art;
use player::{EndReason, PlayerEvent};
use ui::anim::use_spring;
use ui::spring::Tune;
use ui::theme::Type;
use ui::{Slider, icon, night, night::film};

use super::fixtures::MATCHES;
use super::list::{List, Of};
use super::look::{action, logo, press, square};
use super::order::Ghost;
use super::watch::{CALM, Held, Stage, WELL, pause, tv_safe};
use super::{EDGE, GAP, GROUP_H, GROUPS, Live, MENU, Told};
use crate::desktop::{Now, Remote};
use crate::engine::Engine;
use crate::heap;
use crate::settings::{Kept, KeptChannel, MULTIVIEW, Settings, Sight};

/// The most channels at once.
const MOST: usize = 4;
/// Every channel has the shape of its picture, or nearly.
const SHAPE: f32 = 16. / 9.;
/// The bar over the page, and the line with the layouts.
const ABOVE: f32 = 72. + 56.;
const RADIUS: f32 = 18.;
/// Between the channels when they fill the screen.
const SEAM: f32 = 4.;
/// A window narrower than this has its name over its buttons.
const NARROW: f32 = 380.;
/// One step of the volume, in percent.
const STEP: i32 = 5;

/// How the channels share the page. The first window is the large one, when there is one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    Beside,
    Stacked,
    LargeLeft,
    LargeTop,
    Row,
    Grid,
    LargeAndThree,
}

/// A window of a layout, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Place {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Layout {
    const ALL: [Self; 7] =
        [Self::Beside, Self::Stacked, Self::LargeLeft, Self::LargeTop, Self::Row, Self::Grid, Self::LargeAndThree];

    /// What the settings keep.
    fn id(self) -> &'static str {
        match self {
            Self::Beside => "beside",
            Self::Stacked => "stacked",
            Self::LargeLeft => "large-left",
            Self::LargeTop => "large-top",
            Self::Row => "row",
            Self::Grid => "grid",
            Self::LargeAndThree => "large-and-three",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Beside => "Two side by side",
            Self::Stacked => "Two stacked",
            Self::LargeLeft => "One large, two beside it",
            Self::LargeTop => "One large, two under it",
            Self::Row => "Three in a row",
            Self::Grid => "Four",
            Self::LargeAndThree => "One large, three beside it",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|layout| layout.id() == id)
    }

    /// The first one with room for `count`.
    fn of(count: usize) -> Self {
        match count {
            0..=2 => Self::Beside,
            3 => Self::LargeLeft,
            _ => Self::Grid,
        }
    }

    fn windows(self) -> usize {
        match self {
            Self::Beside | Self::Stacked => 2,
            Self::LargeLeft | Self::LargeTop | Self::Row => 3,
            Self::Grid | Self::LargeAndThree => 4,
        }
    }

    fn has_large(self) -> bool {
        matches!(self, Self::LargeLeft | Self::LargeTop | Self::LargeAndThree)
    }

    /// The windows in a page of `w` by `h`, in its middle and as large as they can be.
    fn places(self, w: f32, h: f32, gap: f32) -> Vec<Place> {
        let r = SHAPE;
        // As many equal windows across and down.
        let even = |across: usize, down: usize| {
            let (n, m) = (across as f32, down as f32);
            let wide = ((w - (n - 1.) * gap) / n).min((h - (m - 1.) * gap) / m * r).max(1.);
            let cell = |k: usize| {
                let (x, y) = ((k % across) as f32, (k / across) as f32);
                Place { x: x * (wide + gap), y: y * (wide / r + gap), w: wide, h: wide / r }
            };
            (0..across * down).map(cell).collect::<Vec<_>>()
        };
        // A large one, and `n` beside it that are as high together.
        let beside = |n: f32| {
            let high = ((w - gap + (n - 1.) * gap * r / n) / (r * (1. + 1. / n))).min(h).max(1.);
            let small = ((high - (n - 1.) * gap) / n).max(1.);
            let large = Place { x: 0., y: 0., w: high * r, h: high };
            let others = (0..n as usize).map(|k| Place {
                x: high * r + gap,
                y: k as f32 * (small + gap),
                w: small * r,
                h: small,
            });
            std::iter::once(large).chain(others).collect()
        };
        let mut places = match self {
            Self::Beside => even(2, 1),
            Self::Stacked => even(1, 2),
            Self::Row => even(3, 1),
            Self::Grid => even(2, 2),
            Self::LargeLeft => beside(2.),
            Self::LargeAndThree => beside(3.),
            Self::LargeTop => {
                let wide = ((h - gap + gap / (2. * r)) * r / 1.5).min(w).max(1.);
                let small = ((wide - gap) / 2.).max(1.);
                let under = |k: f32| Place { x: k * (small + gap), y: wide / r + gap, w: small, h: small / r };
                vec![Place { x: 0., y: 0., w: wide, h: wide / r }, under(0.), under(1.)]
            }
        };
        let end = |side: fn(&Place) -> f32| places.iter().map(side).fold(0., f32::max);
        let (left, top) = ((w - end(|p| p.x + p.w)) / 2., (h - end(|p| p.y + p.h)) / 2.);
        for place in &mut places {
            (place.x, place.y) = (place.x + left.max(0.), place.y + top.max(0.));
        }
        places
    }
}

/// A channel in its window, and its player.
struct Seat {
    id: u64,
    held: Held,
    engine: Option<Engine>,
    /// Its player is being made.
    starting: bool,
    stage: Stage,
    since: Instant,
    tries: usize,
    /// Pictures up to this one are of the channel before.
    before: u64,
    aspect: f32,
    size: (u32, u32),
    dressed: Vec<(&'static str, String)>,
    again: Task<()>,
    listening: Vec<Task<()>>,
}

impl Seat {
    fn new(id: u64, held: Held) -> Self {
        Self {
            id,
            held,
            engine: None,
            starting: false,
            stage: Stage::Opening,
            since: Instant::now(),
            tries: 0,
            before: 0,
            aspect: SHAPE,
            size: (0, 0),
            dressed: Vec::new(),
            again: Task::ready(()),
            listening: Vec::new(),
        }
    }

    /// Closes its stream at once.
    fn rest(&mut self) {
        self.listening.clear();
        (self.engine, self.again, self.starting) = (None, Task::ready(()), false);
        (self.stage, self.tries, self.before, self.size) = (Stage::Opening, 0, 0, (0, 0));
        self.dressed.clear();
    }
}

pub struct Multi {
    /// It is what the page shows.
    pub on: bool,
    layout: Layout,
    /// Those after the windows of the layout wait for a larger one, without a stream.
    seats: [Option<Seat>; MOST],
    /// The channels of the last time whose playlist was not on screen yet, in the windows they had. Something else in
    /// its window takes the place of one.
    waiting: [Option<KeptChannel>; MOST],
    /// The window that is heard.
    sound: usize,
    /// The window that the next channel goes to.
    aim: Option<usize>,
    /// The channels show on the left, rather than their groups.
    pub listing: bool,
    /// The channels fill the screen.
    pub full: bool,
    moved: Option<Instant>,
    studio: Option<stage::Studio>,
    /// The studio is being made.
    starting: bool,
    /// What the settings kept was looked at.
    restored: bool,
    note: Option<SharedString>,
    last: u64,
}

impl Default for Multi {
    fn default() -> Self {
        Self {
            on: false,
            layout: Layout::default(),
            seats: [const { None }; MOST],
            waiting: [const { None }; MOST],
            sound: 0,
            aim: None,
            listing: false,
            full: false,
            moved: None,
            studio: None,
            starting: false,
            restored: false,
            note: None,
            last: 0,
        }
    }
}

impl Multi {
    /// Closes every player. The channels keep their windows.
    pub fn close(&mut self) {
        self.seats.iter_mut().flatten().for_each(Seat::rest);
        (self.on, self.full, self.studio, self.aim, self.note) = (false, false, None, None, None);
    }

    /// The page shows `list`, another playlist or a newer copy of the same one. A window that plays goes on, and takes
    /// what changed the next time it asks for its channel.
    pub fn follow(&mut self, playlist: Option<i64>, list: &List) {
        self.seats.iter_mut().flatten().for_each(|seat| seat.held.follow(playlist, list));
    }

    /// Forgets the channels of the playlists that are no longer there. Returns whether there were any.
    pub fn forget_others(&mut self, lists: &[(i64, SharedString)]) -> bool {
        let is_gone = |kept: &KeptChannel| !lists.iter().any(|(here, _)| is_of(kept, *here, lists));
        let mut gone = false;
        for (seat, waiting) in self.seats.iter_mut().zip(&mut self.waiting) {
            gone |= seat.take_if(|s| lists.iter().all(|(id, _)| *id != s.held.playlist)).is_some();
            gone |= waiting.take_if(|kept| is_gone(kept)).is_some();
        }
        gone
    }

    /// Gives their windows to the channels that waited for the playlist on screen. Returns whether some have one.
    pub fn seat_waiting(&mut self, lists: &[(i64, SharedString)], here: Option<i64>, list: &List) -> bool {
        let Some(here) = here else { return false };
        let mut some = false;
        for k in 0..MOST {
            let Some(kept) = self.waiting[k].take_if(|kept| is_of(kept, here, lists)) else { continue };
            let key = Key { name: kept.name, guide: kept.guide, nth: kept.nth };
            let held = list.find(&key).and_then(|channel| Held::new(here, list, channel));
            let twice = |held: &Held| {
                self.seats.iter().flatten().any(|s| s.held.playlist == held.playlist && s.held.key == held.key)
            };
            if let Some(held) = held.filter(|held| self.seats[k].is_none() && !twice(held)) {
                self.last += 1;
                self.seats[k] = Some(Seat::new(self.last, held));
                some = true;
            }
        }
        some
    }

    /// What the settings keep of each window.
    fn kept(&mut self, lists: &[(i64, SharedString)]) -> Vec<Option<KeptChannel>> {
        let channel = |held: &Held| KeptChannel {
            playlist: held.playlist,
            list: lists
                .iter()
                .find(|(id, _)| *id == held.playlist)
                .map(|(_, name)| name.to_string())
                .unwrap_or_default(),
            name: held.key.name.clone(),
            guide: held.key.guide.clone(),
            nth: held.key.nth,
        };
        let windows = self.seats.iter().zip(&mut self.waiting);
        windows
            .map(|(seat, waiting)| {
                if seat.is_some() {
                    *waiting = None;
                }
                seat.as_ref().map(|seat| channel(&seat.held)).or_else(|| waiting.clone())
            })
            .collect()
    }

    fn shown(&self) -> &[Option<Seat>] {
        &self.seats[..self.layout.windows()]
    }

    fn playing(&self) -> usize {
        self.shown().iter().flatten().count()
    }

    fn by_id(&mut self, id: u64) -> Option<&mut Seat> {
        self.seats.iter_mut().flatten().find(|seat| seat.id == id)
    }

    fn window_of(&self, channel: usize) -> Option<usize> {
        self.shown().iter().position(|seat| seat.as_ref().is_some_and(|s| s.held.channel == channel))
    }

    /// The sound follows its channel, and goes to another when that one left.
    fn swap(&mut self, a: usize, b: usize) {
        self.seats.swap(a, b);
        self.waiting.swap(a, b);
        self.sound = match self.sound {
            s if s == a => b,
            s if s == b => a,
            s => s,
        };
    }

    /// The one that is heard is among those that show.
    pub fn settle(&mut self) {
        let windows = self.layout.windows();
        if self.sound >= windows && self.seats[self.sound].is_some() {
            // An empty window takes it, rather than the place of another.
            let to = self.shown().iter().position(Option::is_none).unwrap_or(windows - 1);
            self.swap(self.sound, to);
        }
        if self.shown().get(self.sound).is_none_or(Option::is_none) {
            self.sound = self.shown().iter().position(Option::is_some).unwrap_or(0);
        }
        self.aim = self.aim.filter(|k| *k < windows);
        self.seats[windows..].iter_mut().flatten().for_each(Seat::rest);
    }
}

impl Live {
    // ---- the page ------------------------------------------------------------------------

    /// How many the user allows.
    fn most(&self) -> usize {
        usize::from(self.settings.multiview).min(MOST)
    }

    pub(super) fn open_multi(&mut self, cx: &mut Context<Self>) {
        if self.multi.on {
            return;
        }
        self.close_player();
        (self.multi.on, self.multi.listing, self.menu) = (true, false, false);
        if self.sport_on {
            self.matches_to_pick(cx);
        }
        self.restore();
        if self.most() > 0 && self.multi.layout.windows() > self.most() {
            self.multi.layout = Layout::of(self.most());
        }
        self.multi.settle();
        self.start_seats(cx);
        self.tell_desktop(cx);
        cx.notify();
    }

    /// Closes the streams when something else shows.
    pub(super) fn leave_multi(&mut self, cx: &mut Context<Self>) {
        if !self.multi.on {
            return;
        }
        self.multi.close();
        heap::give_back_soon(cx);
        self.tell_desktop(cx);
        cx.notify();
    }

    /// The channel that plays keeps playing here, and the page asks for another.
    pub(super) fn watch_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(channel) = self.watch.as_ref().map(|w| w.held.channel) else { return };
        // The page may show another playlist than the one of the channel.
        if self.list.channels.get(channel).is_none() {
            return;
        }
        self.stop_watching(window, cx);
        self.put_beside(channel, cx);
    }

    /// Opens the page with this channel in it.
    pub(super) fn put_beside(&mut self, channel: usize, cx: &mut Context<Self>) {
        self.restore();
        // Before the others start: no more streams than windows.
        let windows = self.multi.layout.windows();
        let at = match self.multi.window_of(channel).or_else(|| self.multi.shown().iter().position(Option::is_none)) {
            Some(at) => at,
            None if windows < self.most() => {
                self.multi.layout = Layout::of(windows + 1);
                windows
            }
            None => self.multi.sound,
        };
        if self.multi.window_of(channel).is_none() {
            self.multi.seats[at] = self.seat(channel);
        }
        self.multi.sound = at;
        self.open_multi(cx);
        self.multi.aim = self.multi.shown().iter().position(Option::is_none);
        self.keep_multi(cx);
    }

    /// The channels of the last time, once.
    fn restore(&mut self) {
        if !self.ready || std::mem::replace(&mut self.multi.restored, true) {
            return;
        }
        let kept = self.settings.multi.clone();
        self.multi.layout = Layout::from_id(&kept.layout).unwrap_or_default();
        for (waiting, kept) in self.multi.waiting.iter_mut().zip(kept.channels) {
            *waiting = kept;
        }
        let names = self.named();
        self.multi.forget_others(&names);
        self.multi.seat_waiting(&names, self.playlist, &self.list);
    }

    pub(super) fn named(&self) -> Vec<(i64, SharedString)> {
        self.playlists.iter().map(|p| (p.id, p.name.clone())).collect()
    }

    pub(super) fn keep_multi(&mut self, cx: &mut Context<Self>) {
        let channels = self.multi.kept(&self.named());
        let kept = Kept { layout: self.multi.layout.id().into(), channels };
        self.settings.multi = kept.clone();
        cx.emit(Told::Multi(self.settings.multiview, kept));
    }

    /// Said on the page, the first time.
    fn allow(&mut self, most: u8, cx: &mut Context<Self>) {
        self.settings.multiview = most;
        self.multi.layout = Layout::of(most.into());
        self.multi.settle();
        self.start_seats(cx);
        self.keep_multi(cx);
        cx.notify();
    }

    /// A layout with more windows than were allowed allows them: who asks for it does not have to go to the settings.
    fn lay_out(&mut self, layout: Layout, cx: &mut Context<Self>) {
        (self.multi.layout, self.multi.note) = (layout, None);
        let windows = layout.windows();
        if windows > self.most() {
            self.settings.multiview = windows as u8;
            self.multi.note = Some(format!("Up to {windows} channels now, if your provider allows them").into());
        }
        self.multi.settle();
        self.start_seats(cx);
        self.keep_multi(cx);
        self.multi_sound();
        self.tell_desktop(cx);
        cx.notify();
    }

    // ---- the channels --------------------------------------------------------------------

    fn seat(&mut self, channel: usize) -> Option<Seat> {
        let held = Held::new(self.playlist?, &self.list, channel)?;
        self.multi.last += 1;
        Some(Seat::new(self.multi.last, held))
    }

    pub(super) fn say_in_multi(&mut self, note: &'static str, cx: &mut Context<Self>) {
        self.multi.note = Some(note.into());
        cx.notify();
    }

    /// Whether a window shows this channel.
    pub(super) fn is_seated(&self, channel: usize) -> bool {
        self.multi.window_of(channel).is_some()
    }

    /// Gives a channel the window that was asked for, a free one, or one more.
    pub(super) fn seat_channel(&mut self, channel: usize, cx: &mut Context<Self>) {
        self.multi.note = None;
        if self.most() == 0 {
            return;
        }
        if let Some(at) = self.multi.window_of(channel) {
            self.multi.aim = None;
            return self.hear(at, cx);
        }
        let free = self.multi.shown().iter().position(Option::is_none);
        let windows = self.multi.layout.windows();
        let at = match self.multi.aim.take().or(free) {
            Some(at) => at,
            None if windows < self.most() => {
                self.multi.layout = Layout::of(windows + 1);
                windows
            }
            None => {
                self.multi.note = Some("Every window is taken. Drag it onto the one it should replace.".into());
                return cx.notify();
            }
        };
        self.seat_at(channel, at, cx);
    }

    fn seat_at(&mut self, channel: usize, at: usize, cx: &mut Context<Self>) {
        if let Some(from) = self.multi.window_of(channel) {
            return self.swap_seats(from, at, cx);
        }
        let Some(mut seat) = self.seat(channel) else { return };
        let first = self.multi.playing() == 0;
        // The player of the channel before takes the next one: that is quicker than another.
        if let Some(old) = self.multi.seats[at].take_if(|old| old.engine.is_some()) {
            seat.before = old.engine.as_ref().and_then(|e| e.film()?.picture()).map_or(0, |p| p.sequence());
            (seat.id, seat.size, seat.dressed) = (old.id, old.size, old.dressed);
            (seat.engine, seat.listening) = (old.engine, old.listening);
        }
        let (id, goes_on) = (seat.id, seat.engine.is_some());
        self.multi.seats[at] = Some(seat);
        if first {
            self.multi.sound = at;
        }
        self.multi.aim = None;
        if goes_on {
            self.load_seat(id, cx)
        } else {
            self.start_seats(cx)
        }
        self.keep_multi(cx);
        self.tell_desktop(cx);
        cx.notify();
    }

    fn swap_seats(&mut self, a: usize, b: usize, cx: &mut Context<Self>) {
        self.multi.aim = None;
        self.multi.swap(a, b);
        self.keep_multi(cx);
        cx.notify();
    }

    fn free_seat(&mut self, at: usize, cx: &mut Context<Self>) {
        (self.multi.seats[at], self.multi.note) = (None, None);
        self.multi.settle();
        self.multi_sound();
        self.keep_multi(cx);
        self.tell_desktop(cx);
        heap::give_back_soon(cx);
        cx.notify();
    }

    fn clear_seats(&mut self, cx: &mut Context<Self>) {
        (self.multi.seats, self.multi.waiting) = Default::default();
        (self.multi.sound, self.multi.aim, self.multi.note) = (0, None, None);
        self.keep_multi(cx);
        self.tell_desktop(cx);
        heap::give_back_soon(cx);
        cx.notify();
    }

    /// Asks for a channel for this window, from the list on the left.
    fn aim_at(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.full_multi(false, window, cx);
        (self.multi.aim, self.multi.note) = (Some(at), None);
        if !self.sport_on && !self.multi.listing && !self.stars.is_empty() {
            self.choose_group(Of::Favourites, window, cx);
        }
        cx.notify();
    }

    // ---- the players ---------------------------------------------------------------------

    /// Makes the players that are missing. They all draw in one place: two of them cannot draw at the same time.
    pub(super) fn start_seats(&mut self, cx: &mut Context<Self>) {
        if !self.multi.on || self.most() == 0 || self.multi.playing() == 0 {
            return;
        }
        let Some(studio) = self.multi.studio.clone() else {
            if !std::mem::replace(&mut self.multi.starting, true) {
                let made = cx.background_executor().spawn(async { stage::Studio::new() });
                cx.spawn(async move |this, cx| {
                    let made = made.await;
                    _ = this.update(cx, |this, cx| {
                        this.multi.starting = false;
                        match made {
                            // The page was left while it was made.
                            Ok(_) if !this.multi.on => {}
                            Ok(studio) => {
                                this.multi.studio = Some(studio);
                                this.start_seats(cx);
                            }
                            Err(error) => {
                                log::error!("no place for several players: {error}");
                                this.multi.seats.iter_mut().flatten().for_each(|seat| seat.stage = Stage::Lost);
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            return;
        };
        let windows = self.multi.layout.windows();
        for seat in self.multi.seats[..windows].iter_mut().flatten() {
            if seat.engine.is_some() || std::mem::replace(&mut seat.starting, true) {
                continue;
            }
            let (id, studio) = (seat.id, studio.clone());
            let made = cx.background_executor().spawn(async move { Engine::beside(&studio) });
            cx.spawn(async move |this, cx| {
                let made = made.await;
                _ = this.update(cx, |this, cx| this.seat_ready(id, made, cx));
            })
            .detach();
        }
    }

    fn seat_ready(&mut self, id: u64, made: player::Result<Engine>, cx: &mut Context<Self>) {
        // It may have left meanwhile, or wait for a larger layout.
        let Some(seat) = self.multi.by_id(id).filter(|seat| seat.starting && seat.engine.is_none()) else { return };
        seat.starting = false;
        match made {
            Ok(engine) => {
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
                        if this.update(cx, |this, cx| this.seat_said(id, event, cx)).is_err() {
                            break;
                        }
                    }
                });
                (seat.listening, seat.engine) = (vec![frames, events], Some(engine));
                self.load_seat(id, cx);
            }
            Err(error) => {
                log::error!("no player: {error}");
                seat.stage = Stage::Lost;
            }
        }
        cx.notify();
    }

    fn load_seat(&mut self, id: u64, cx: &mut Context<Self>) {
        let heard = self.multi.seats.get(self.multi.sound).is_some_and(|s| s.as_ref().is_some_and(|s| s.id == id));
        let silent = self.mute || !heard;
        let Some(seat) = self.multi.by_id(id) else { return };
        let Some(engine) = &seat.engine else { return };
        seat.since = Instant::now();
        engine.tell(|p| p.set_mute(silent));
        engine.tell(|p| p.load(&seat.held.request));
        cx.notify();
    }

    fn seat_said(&mut self, id: u64, event: PlayerEvent, cx: &mut Context<Self>) {
        let Some(seat) = self.multi.by_id(id) else { return };
        match event {
            PlayerEvent::VideoSize(w, h) if w > 0 && h > 0 => seat.aspect = w as f32 / h as f32,
            PlayerEvent::Restarted => {
                log::info!("a channel of the multiview plays after {:?}", seat.since.elapsed());
                (seat.stage, seat.since) = (Stage::Playing, Instant::now());
                let (playlist, name) = (seat.held.playlist, seat.held.name.clone());
                self.remember(playlist, name);
            }
            PlayerEvent::Ended(EndReason::Eof) => self.seat_lost(id, "it ended", cx),
            PlayerEvent::Failed(error) => self.seat_lost(id, &error, cx),
            _ => return,
        }
        cx.notify();
    }

    fn seat_lost(&mut self, id: u64, why: &str, cx: &mut Context<Self>) {
        let Some(seat) = self.multi.by_id(id) else { return };
        // Longer than for one channel: a provider that closes the streams too many lets them play for a while, and they
        // would chase each other.
        if seat.stage == Stage::Playing && seat.since.elapsed() > WELL * 6 {
            seat.tries = 0;
        }
        log::info!("a channel of the multiview stopped, try {}: {}", seat.tries, tv_safe(why));
        let Some(wait) = pause(seat.tries) else {
            seat.stage = Stage::Lost;
            return;
        };
        seat.tries += 1;
        if seat.stage != Stage::Opening {
            seat.stage = Stage::Again;
        }
        seat.again = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            _ = this.update(cx, |this, cx| this.load_seat(id, cx));
        });
    }

    /// Asked by the user, after the app gave up.
    fn insist_seat(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(seat) = self.multi.by_id(id) else { return };
        (seat.tries, seat.stage) = (0, Stage::Opening);
        if seat.engine.is_some() {
            self.load_seat(id, cx)
        } else {
            self.start_seats(cx)
        }
        cx.notify();
    }

    // ---- the sound and the keys ----------------------------------------------------------

    /// Only one is heard.
    fn hear(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.multi.seats[at].is_none() {
            return;
        }
        (self.multi.sound, self.mute) = (at, false);
        self.multi_sound();
        self.tell_desktop(cx);
        cx.notify();
    }

    fn hear_next(&mut self, back: bool, cx: &mut Context<Self>) {
        let windows = self.multi.layout.windows();
        let by = if back { windows - 1 } else { 1 };
        let next = (1..=windows).map(|k| (self.multi.sound + k * by) % windows);
        if let Some(at) = next.into_iter().find(|k| self.multi.seats[*k].is_some()) {
            self.hear(at, cx);
        }
    }

    pub(super) fn multi_sound(&self) {
        let volume = self.settings.volume.to_string();
        for (k, seat) in self.multi.seats.iter().enumerate() {
            let Some(engine) = seat.as_ref().and_then(|s| s.engine.as_ref()) else { continue };
            let silent = self.mute || k != self.multi.sound;
            engine.tell(|p| p.set_option("volume", &volume).map(drop));
            engine.tell(|p| p.set_mute(silent));
        }
    }

    /// For the desktop: the channel that is heard.
    pub(super) fn multi_now(&self) -> Option<Now> {
        let seat = self.multi.shown().get(self.multi.sound)?.as_ref()?;
        Some(Now { title: seat.held.name.to_string(), length: 0., position: 0., playing: true })
    }

    pub(super) fn multi_remote(&mut self, remote: Remote, window: &mut Window, cx: &mut Context<Self>) {
        match remote {
            // What is live does not wait, and the others would go on: the sound stops.
            Remote::PlayPause => self.turn_mute(cx),
            Remote::Play | Remote::Pause if self.mute == matches!(remote, Remote::Play) => self.turn_mute(cx),
            Remote::Next => self.hear_next(false, cx),
            Remote::Stop => {
                self.full_multi(false, window, cx);
                self.leave_multi(cx);
            }
            Remote::Play | Remote::Pause | Remote::SeekBy(_) | Remote::SeekTo(_) => {}
        }
    }

    pub(super) fn full_multi(&mut self, full: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.multi.full == full {
            return;
        }
        (self.multi.full, self.multi.moved) = (full, Some(Instant::now()));
        if window.is_fullscreen() != full {
            window.toggle_fullscreen();
        }
        cx.notify();
    }

    /// Something was typed in the search: what it finds shows on the left.
    pub(super) fn multi_searched(&mut self, cx: &mut Context<Self>) {
        if self.multi.on && !self.query.read(cx).text().is_empty() {
            self.multi.listing = true;
        }
    }

    /// From the channels to their groups.
    fn show_groups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |field, cx| field.set_text("", cx));
        self.choose_group(Of::All, window, cx);
        self.multi.listing = false;
        cx.notify();
    }

    /// Returns whether the key means something.
    pub(super) fn multi_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.typing(window, cx) {
            let found = key == "enter" && self.query.focus_handle(cx).is_focused(window);
            if let Some(&channel) = self.shown.first().filter(|_| found) {
                window.focus(&self.focus, cx);
                self.seat_channel(channel, cx);
            }
            return found;
        }
        match key {
            "escape" if self.menu => return false,
            "escape" if self.multi.full => self.full_multi(false, window, cx),
            "escape" if self.multi.aim.take().is_some() => cx.notify(),
            "escape" if self.sport_on => self.leave_multi(cx),
            "escape" if self.multi.listing => self.show_groups(window, cx),
            "escape" => self.show_guide(false, cx),
            "f" if self.most() > 0 => self.full_multi(!self.multi.full, window, cx),
            "m" | "space" => self.turn_mute(cx),
            "+" | "=" | "add" => self.turn_volume(STEP, cx),
            "-" | "subtract" => self.turn_volume(-STEP, cx),
            "left" => self.hear_next(true, cx),
            "right" => self.hear_next(false, cx),
            "1" | "2" | "3" | "4" => {
                let at = key.parse::<usize>().unwrap_or(1) - 1;
                if at < self.multi.layout.windows() {
                    self.hear(at, cx);
                }
            }
            // The cards these are about do not show.
            "up" | "down" | "pageup" | "pagedown" | "home" | "end" | "h" | "enter" => {}
            _ => return false,
        }
        true
    }

    // ---- drawing -------------------------------------------------------------------------

    pub(super) fn multi_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let bar = match self.sport_on {
            true => self.sport_bar(window, cx).into_any_element(),
            false => self.bar(window, cx).into_any_element(),
        };
        let page = div().flex_1().min_w_0().h_full().flex().flex_col().child(bar);
        if self.most() == 0 {
            return page.child(self.multi_off(cx));
        }
        let head = self.multi_head(cx).into_any_element();
        let tiles = self.multi_tiles(window, cx);
        page.child(head).child(div().relative().flex_1().min_h_0().child(tiles))
    }

    /// Before the user allows it.
    fn multi_off(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let choices = MULTIVIEW.into_iter().filter(|n| *n > 0).map(|n| {
            let (id, label) = match n {
                2 => ("allow-2", "Up to two"),
                3 => ("allow-3", "Up to three"),
                _ => ("allow-4", "Up to four"),
            };
            action(id, label, false).on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.allow(n, cx);
            }))
        });
        let choices: Vec<_> = choices.collect();
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .px(px(EDGE))
            .child(icon("multi", 40., night::faint()))
            .child(
                div()
                    .medium(22.)
                    .font_weight(FontWeight::BOLD)
                    .text_color(night::ink())
                    .child("Watch several channels at once"),
            )
            .child(div().max_w(px(520.)).body(15.).text_center().text_color(night::muted()).child(
                "Each channel counts as one stream, and many providers allow only one or two. Choose how many yours \
                 allows. You can change it later.",
            ))
            .child(div().pt(px(6.)).flex().gap(px(10.)).children(choices))
    }

    fn multi_head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let most = self.most();
        let layouts = Layout::ALL.into_iter().enumerate().map(|(k, layout)| {
            let on = layout == self.multi.layout;
            // Those of two, of three and of four windows are apart.
            let apart = k > 0 && Layout::ALL[k - 1].windows() != layout.windows();
            let ink = if on { night::bg() } else { night::muted() };
            let windows = layout.places(26., 16., 2.).into_iter().map(|place| {
                let window = div().absolute().left(px(place.x)).top(px(place.y)).w(px(place.w)).h(px(place.h));
                window.rounded(px(1.5)).bg(ink)
            });
            press(layout.id(), layout.name())
                .w(px(46.))
                .h(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(10.))
                .when(apart, |d| d.ml(px(10.)))
                .when(on, |d| d.bg(night::ink()))
                .when(!on, |d| d.hover(|s| s.bg(night::raised())))
                .child(div().relative().w(px(26.)).h(px(16.)).children(windows))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.lay_out(layout, cx);
                }))
        });
        let layouts: Vec<_> = layouts.collect();
        let (text, color) = match &self.multi.note {
            Some(note) => (note.clone(), night::warning()),
            None => (format!("{} of {most} channels", self.multi.playing()).into(), night::muted()),
        };
        let quiet = (night::card(), night::raised(), night::muted());
        let level = if self.mute { 0 } else { self.settings.volume };
        let live = cx.entity().downgrade();
        let slider = Slider::new("multi-volume", "Volume", f32::from(level) / 100., move |share, _, cx| {
            _ = live.update(cx, |this, cx| this.set_volume((share * 100.).round() as u8, cx));
        });
        div()
            .flex_none()
            .h(px(56.))
            .pb(px(12.))
            .px(px(EDGE))
            .flex()
            .items_center()
            .gap(px(14.))
            .child(div().flex_none().flex().gap(px(2.)).p(px(4.)).rounded(px(13.)).bg(night::card()).children(layouts))
            .child(div().flex_1().min_w_0().truncate().body(14.).text_color(color).child(text))
            .child(
                square("multi-mute", "Mute", if level == 0 { "mute" } else { "vol" }, 42., quiet)
                    .on_click(cx.listener(|this, _, _, cx| this.turn_mute(cx))),
            )
            .child(slider.width(100.))
            .child(
                square("multi-full", "Full screen", "max", 42., quiet)
                    .on_click(cx.listener(|this, _, window, cx| this.full_multi(true, window, cx))),
            )
            .children((self.multi.playing() > 0).then(|| {
                action("multi-clear", "Clear", false).on_click(cx.listener(|this, _, _, cx| this.clear_seats(cx)))
            }))
    }

    /// What is left of the windows: the groups and their channels, or the matches.
    fn side_width(&self) -> f32 {
        if self.sport_on { MATCHES } else { GROUPS }
    }

    /// The windows, in the page or over the whole screen.
    pub(super) fn multi_tiles(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = ui::frame::view(window);
        let (vw, vh) = (f32::from(view.width), f32::from(view.height));
        let full = self.multi.full;
        let (w, h, gap) = match full {
            true => (vw, vh, SEAM),
            false => (vw - MENU - self.side_width() - 2. * EDGE, vh - ABOVE - EDGE, GAP),
        };
        let places = self.multi.layout.places(w, h, gap);
        let up = self.multi.moved.is_some_and(|at| at.elapsed() < CALM);
        if full && !up {
            cx.hide_cursor_until_mouse_moves();
        }
        let tiles: Vec<_> = places
            .into_iter()
            .enumerate()
            .map(|(k, place)| match self.multi.seats[k] {
                Some(_) => self.tile(k, place, up, window, cx),
                None => self.free_tile(k, place, cx),
            })
            .collect();
        div()
            .id("multi")
            .absolute()
            .top_0()
            .left(px(if full { 0. } else { EDGE }))
            .w(px(w))
            .h(px(h))
            .when(full, |d| d.bg(gpui::black()))
            .on_mouse_move(cx.listener(|this, _, _, cx| {
                this.multi.moved = Some(Instant::now());
                cx.notify();
            }))
            .children(tiles)
            .into_any_element()
    }

    /// A window takes the channel, or the other window, that is let go over it.
    fn takes(&self, tile: Stateful<Div>, k: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        tile.drag_over::<Moved>(|s, _, _, _| s.opacity(0.7))
            .drag_over::<Chosen>(|s, _, _, _| s.opacity(0.7))
            .on_drop(cx.listener(move |this, from: &Moved, _, cx| this.swap_seats(from.0, k, cx)))
            .on_drop(cx.listener(move |this, chosen: &Chosen, _, cx| this.seat_at(chosen.0, k, cx)))
    }

    fn free_tile(&self, k: usize, place: Place, cx: &mut Context<Self>) -> AnyElement {
        let aimed = self.multi.aim == Some(k);
        let (title, below) = match aimed {
            true if self.sport_on => ("Choose a match on the left", "Or drag one here"),
            false if self.sport_on => ("Add a match", "Or drag one here from the list"),
            true if self.multi.listing => ("Choose a channel on the left", "Or search for it above"),
            true => ("Choose a group on the left", "Or search for a channel above"),
            false => ("Add a channel", "Or drag one here from the list"),
        };
        let tile = press(("seat-add", k), "Add a channel")
            .absolute()
            .left(px(place.x))
            .top(px(place.y))
            .w(px(place.w))
            .h(px(place.h))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .overflow_hidden()
            .rounded(px(if self.multi.full { 0. } else { RADIUS }))
            .bg(night::card())
            .border_2()
            .border_color(if aimed { night::accent() } else { night::card() })
            .hover(|s| s.bg(night::raised()))
            .child(
                div()
                    .size(px(48.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(night::control())
                    .child(icon("plus", 22., night::ink())),
            )
            .child(div().medium(15.).font_weight(FontWeight::SEMIBOLD).text_color(night::ink()).child(title))
            .child(div().body(13.5).text_color(night::muted()).child(below))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.aim_at(k, window, cx);
            }));
        self.takes(tile, k, cx).into_any_element()
    }

    fn tile(&mut self, k: usize, place: Place, up: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (full, heard, aimed) = (self.multi.full, self.multi.sound == k, self.multi.aim == Some(k));
        let others = self.multi.playing() > 1;
        // When one does, the provider is there.
        let plays = self.multi.shown().iter().flatten().any(|seat| seat.stage == Stage::Playing);
        let settings = &self.settings;
        let Some(seat) = self.multi.seats[k].as_mut() else { return div().into_any_element() };
        // The picture is whole, whatever its shape.
        let (w, h) = match place.w / place.h > seat.aspect {
            true => (place.h * seat.aspect, place.h),
            false => (place.w, place.w / seat.aspect),
        };
        let scale = window.scale_factor();
        let size = (((w * scale).round() as u32).max(2), ((h * scale).round() as u32).max(2));
        if let Some(engine) = &seat.engine
            && (size != seat.size || seat.dressed.is_empty())
        {
            seat.size = size;
            if let Some(film) = engine.film() {
                film.set_size(size.0, size.1);
            }
            if let Some(player) = engine.player() {
                // An output that gets the sound as it is takes that of one film only.
                let plain = Settings { passthrough: false, ..settings.clone() };
                plain.apply(player, Sight { window: h, picture: h, covered: 0. }, &mut seat.dressed);
            }
        }
        let before = seat.before;
        let picture = seat.engine.as_ref().and_then(|e| e.film()?.picture()).filter(|p| p.sequence() > before);
        let (id, name, art, stage, tries) =
            (seat.id, seat.held.name.clone(), seat.held.logo.clone(), seat.stage, seat.tries);
        let programme = self.list.on(seat.held.channel, &self.on).map(|p| SharedString::from(p.title.clone()));
        let shown = picture.is_some();
        let radius = if full { 0. } else { RADIUS };
        // From one layout to the next, with the picture already at its last size.
        let mut way = |part: &str, goal: f32| {
            use_spring(SharedString::from(format!("seat-{id}-{part}")), goal, Tune::PANEL, window, cx)
        };
        let now = Place { x: way("x", place.x), y: way("y", place.y), w: way("w", place.w), h: way("h", place.h) };
        let (pw, ph) = (w / place.w * now.w, h / place.h * now.h);
        let whole = (place.w - w).abs() < 1. && (place.h - h).abs() < 1.;
        let film = picture.map(|picture| {
            div()
                .absolute()
                .left(px((now.w - pw) / 2.))
                .top(px((now.h - ph) / 2.))
                .w(px(pw))
                .h(px(ph))
                .child(stage::film(picture, stage::Fit::Cover, px(if whole { radius } else { 0. })))
        });
        let waiting = match stage {
            Stage::Playing if shown => None,
            Stage::Playing => Some("Sound only"),
            Stage::Opening if tries == 0 => Some("Opening the channel…"),
            Stage::Opening | Stage::Again => Some("The channel stopped. Trying again…"),
            Stage::Lost if plays => Some("Not answering. Your provider may not allow this many at once."),
            Stage::Lost => Some("This channel is not answering."),
        };
        let waiting = waiting.map(|text| {
            let narrow = place.w < NARROW;
            let again = (stage == Stage::Lost && !narrow).then(|| {
                let _dark = night::on_side(false);
                action("seat-again", "Try again", false)
                    .id(("seat-again", k))
                    .on_click(cx.listener(move |this, _, _, cx| this.insist_seat(id, cx)))
            });
            // Over the bar with the buttons.
            let middle =
                div().absolute().inset_0().pb(px(if narrow { 84. } else { 56. })).px(px(16.)).flex().flex_col();
            middle
                .items_center()
                .justify_center()
                .gap(px(12.))
                .medium(14.)
                .text_center()
                .text_color(film::ink())
                .child(text)
                .children(again)
        });
        let there = use_spring(
            SharedString::from(format!("seat-{id}-bar")),
            f32::from(up || stage != Stage::Playing),
            if up { Tune::FADE } else { Tune::CONTROLS },
            window,
            cx,
        );
        let there = there.clamp(0., 1.);
        let bar = (there > 0.02).then(|| {
            let bar = self.tile_bar(k, (programme, name.clone(), art.as_ref()), place.w, window, cx);
            div().absolute().left(px(12.)).right(px(12.)).bottom(px(12.)).opacity(there).child(bar)
        });
        // In full screen it only shows with the buttons.
        let ring = (heard && !self.mute && others || aimed).then(|| {
            let ring = div().absolute().inset_0().rounded(px(radius)).border_2().border_color(night::accent());
            ring.when(full, |d| d.opacity(there))
        });
        let (ghost, art) = (name.clone(), art.clone());
        let tile = press(("seat", k), name)
            .absolute()
            .left(px(now.x))
            .top(px(now.y))
            .w(px(now.w))
            .h(px(now.h))
            .active(|s| s)
            .rounded(px(radius))
            .bg(gpui::black())
            .children(film)
            .children(waiting)
            .children(bar)
            .children(ring)
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                match event.click_count() {
                    2 => this.full_multi(!this.multi.full, window, cx),
                    _ => this.hear(k, cx),
                }
            }))
            .on_drag(Moved(k), move |_, offset, window, cx| {
                let start = window.mouse_position();
                cx.new(|_| Ghost::new(ghost.clone(), art.clone(), start, offset))
            });
        self.takes(tile, k, cx).into_any_element()
    }

    /// What a window shows, and what can be done with it.
    fn tile_bar(
        &self,
        k: usize,
        (programme, name, art): (Option<SharedString>, SharedString, Option<&Art>),
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let narrow = width < NARROW;
        let (title, below) = match programme {
            Some(programme) => (programme, Some(name)),
            None => (name, None),
        };
        let heard = self.multi.sound == k && !self.mute;
        let (id, lost) = self.multi.seats[k].as_ref().map_or((0, false), |s| (s.id, s.stage == Stage::Lost));
        let button = |id: &'static str, label: &'static str, glyph, on: bool| {
            let back = if on { night::accent() } else { film::control() };
            press((id, k), label)
                .size(px(if narrow { 32. } else { 36. }))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(11.))
                .bg(back)
                .when(!on, |d| d.hover(|s| s.bg(film::raised())))
                .child(icon(glyph, 18., if on { night::on_accent() } else { film::ink() }))
        };
        let sound = if heard { ("Sound on", "vol") } else { ("Play this sound", "mute") };
        let buttons = div()
            .flex_none()
            .flex()
            .gap(px(8.))
            .child(button("seat-sound", sound.0, sound.1, heard).on_click(cx.listener(move |this, _, _, cx| {
                match this.multi.sound == k && !this.mute {
                    true => this.turn_mute(cx),
                    false => this.hear(k, cx),
                }
            })))
            .children((self.multi.layout.has_large() && k > 0).then(|| {
                button("seat-large", "Make it the large one", "enlarge", false)
                    .on_click(cx.listener(move |this, _, _, cx| this.swap_seats(k, 0, cx)))
            }))
            .children((narrow && lost).then(|| {
                button("seat-again", "Try again", "refresh", false)
                    .on_click(cx.listener(move |this, _, _, cx| this.insist_seat(id, cx)))
            }))
            .child(button("seat-change", "Change channel", "swap", self.multi.aim == Some(k)).on_click(cx.listener(
                move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.aim_at(k, window, cx);
                },
            )))
            .child(
                button("seat-remove", "Remove", "close", false)
                    .on_click(cx.listener(move |this, _, _, cx| this.free_seat(k, cx))),
            );
        let picture = (!narrow).then(|| logo(art, 36., 28., window, cx)).flatten();
        let picture = picture.map(|picture| {
            let back = div().w(px(46.)).h(px(38.)).flex_none().flex().items_center().justify_center();
            back.rounded(px(9.)).bg(film::control()).child(picture)
        });
        let words = div()
            .min_w_0()
            .when(!narrow, |d| d.flex_1())
            .child(div().medium(14.).font_weight(FontWeight::SEMIBOLD).truncate().child(title))
            .children(
                below
                    .filter(|_| !narrow)
                    .map(|below| div().body(13.).text_color(film::muted()).truncate().child(below)),
            );
        div()
            .p(px(8.))
            .flex()
            .gap(px(if narrow { 6. } else { 11. }))
            .when(narrow, |d| d.flex_col())
            .when(!narrow, |d| d.items_center())
            .rounded(px(14.))
            .bg(film::sheet())
            .text_color(film::ink())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(picture)
            .child(words)
            .child(buttons)
    }

    /// The channels of a group, or what the search finds, instead of the groups.
    pub(super) fn choices_column(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let title: SharedString = match self.group {
            Of::Group(group) => self.list.groups.get(group).map(|g| g.name.clone()).unwrap_or_default(),
            Of::Favourites => "Favourites".into(),
            Of::All => "All channels".into(),
        };
        let rows = uniform_list(
            "choices",
            self.shown.len(),
            cx.processor(|this: &mut Self, range: std::ops::Range<usize>, window, cx| {
                range.filter_map(|k| this.choice(k, window, cx)).collect::<Vec<_>>()
            }),
        );
        let back = press("choices-back", "Back to the groups")
            .h(px(40.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(12.))
            .hover(|s| s.bg(night::raised()))
            .child(icon("left", 18., night::muted()))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .medium(14.5)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(night::ink())
                    .child(title),
            )
            .on_click(cx.listener(|this, _, window, cx| this.show_groups(window, cx)));
        let nothing = self.shown.is_empty().then(|| {
            div().px(px(8.)).pt(px(8.)).body(14.).text_color(night::muted()).child("No channel here has that name.")
        });
        div()
            .w(px(GROUPS))
            .h_full()
            .flex_none()
            .pt(px(16.))
            .px(px(10.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .border_r_1()
            .border_color(night::line())
            .child(back)
            .children(nothing)
            .child(rows.track_scroll(&self.guide.scroll).flex_1().min_h_0())
    }

    fn choice(&self, k: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let channel = *self.shown.get(k)?;
        let item = self.list.channels.get(channel)?;
        let picture = logo(item.logo.as_ref(), 26., 24., window, cx);
        let glyph = picture.is_none().then(|| icon("live", 18., night::faint()));
        let on = self.list.on(channel, &self.on).map(|p| SharedString::from(p.title.clone()));
        let (name, art) = (item.name.clone(), item.logo.clone());
        let here = self.multi.window_of(channel).is_some();
        let row = press(("choice", k), item.name.clone())
            .w_full()
            .h(px(GROUP_H))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(12.))
            .hover(|s| s.bg(night::raised()))
            .child(
                div()
                    .size(px(34.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(9.))
                    .bg(night::raised())
                    .children(picture)
                    .children(glyph),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium(14.).text_color(night::ink()).truncate().child(item.name.clone()))
                    .children(on.map(|on| div().body(12.5).text_color(night::faint()).truncate().child(on))),
            )
            .children(here.then(|| icon("check", 16., night::ink())))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.seat_channel(channel, cx);
            }))
            .on_drag(Chosen(channel), move |_, offset, window, cx| {
                let start = window.mouse_position();
                cx.new(|_| Ghost::new(name.clone(), art.clone(), start, offset))
            });
        Some(row.into_any_element())
    }
}

/// Whether a channel was kept from the playlist `here`. Its name counts first, then its number: a restored backup
/// changes the number, and the user can change the name.
fn is_of(kept: &KeptChannel, here: i64, lists: &[(i64, SharedString)]) -> bool {
    let (mut named, mut same) = (Vec::new(), false);
    for (id, name) in lists {
        if name.as_ref() == kept.list {
            named.push(*id);
        }
        same |= *id == kept.playlist;
    }
    match (named.contains(&kept.playlist), named.is_empty()) {
        (true, _) => here == kept.playlist,
        (false, false) => named.contains(&here),
        (false, true) => same && here == kept.playlist,
    }
}

/// A window that is dragged to another.
struct Moved(usize);

/// A channel that is dragged to a window.
pub(super) struct Chosen(pub usize);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_fit_and_keep_the_shape_of_a_picture() {
        for (w, h) in [(1092., 748.), (2560., 1440.), (700., 900.), (1900., 400.)] {
            for layout in Layout::ALL {
                let places = layout.places(w, h, 12.);
                assert_eq!(places.len(), layout.windows());
                for (k, a) in places.iter().enumerate() {
                    assert!((a.w / a.h - SHAPE).abs() < 0.01, "{layout:?} {a:?}");
                    assert!(a.x > -0.1 && a.y > -0.1 && a.x + a.w < w + 0.1 && a.y + a.h < h + 0.1, "{layout:?} {a:?}");
                    for b in &places[k + 1..] {
                        let apart = |a: f32, al: f32, b: f32, bl: f32| a + al + 11.9 <= b || b + bl + 11.9 <= a;
                        assert!(apart(a.x, a.w, b.x, b.w) || apart(a.y, a.h, b.y, b.h), "{layout:?} {a:?} {b:?}");
                    }
                }
                let fills = |end: f32, side: f32| (end - side).abs() < 0.1;
                let end = |f: fn(&Place) -> f32| places.iter().map(f).fold(0., f32::max);
                let start = |f: fn(&Place) -> f32| places.iter().map(f).fold(f32::MAX, f32::min);
                let (across, down) = (end(|p| p.x + p.w) - start(|p| p.x), end(|p| p.y + p.h) - start(|p| p.y));
                assert!(fills(across, w) || fills(down, h), "{layout:?} could be larger in {w} x {h}");
                assert_eq!(places.iter().skip(1).all(|p| p.w < places[0].w - 1.), layout.has_large());
            }
        }
    }

    fn names(lists: &[(i64, &str)]) -> Vec<(i64, SharedString)> {
        lists.iter().map(|(id, name)| (*id, SharedString::from(name.to_string()))).collect()
    }

    fn list(names: &[&str]) -> List {
        let text: String = names.iter().map(|n| format!("#EXTINF:-1,{n}\nhttp://h/{n}\n")).collect();
        let mut store = feeds::Store::in_memory().unwrap();
        let id = store.add("l", &feeds::Origin::Playlist(feeds::Place::File("l".into()))).unwrap();
        let text = tv::playlist::parse(&format!("#EXTM3U\n{text}"));
        store.put_channels(id, &text, &feeds::fetch::Version::default()).unwrap();
        List::read(&store, id).unwrap()
    }

    #[test]
    fn channels_wait_for_their_playlist() {
        let lists = names(&[(1, "Home"), (2, "Other")]);
        let (home, other) = (list(&["One", "Two"]), list(&["Three", "Four"]));
        let kept = |playlist, list: &str, name: &str| {
            Some(KeptChannel { playlist, list: list.into(), name: name.into(), guide: String::new(), nth: 0 })
        };
        let all = [kept(1, "Home", "One"), kept(2, "Other", "Three"), kept(2, "Other", "Four"), None];
        let titles = |multi: &mut Multi| -> Vec<String> {
            multi.kept(&lists).into_iter().map(|k| k.map(|k| k.name).unwrap_or_default()).collect()
        };
        let mut multi = Multi { waiting: all, ..Multi::default() };
        assert!(multi.seat_waiting(&lists, Some(1), &home));
        assert_eq!(multi.seats.iter().filter(|s| s.is_some()).count(), 1);
        assert_eq!(titles(&mut multi), ["One", "Three", "Four", ""], "nothing is lost when it is kept again");

        // The user puts another channel in the second window.
        multi.seats[1] = Some(Seat::new(9, Held::new(1, &home, 1).unwrap()));
        assert_eq!(titles(&mut multi), ["One", "Two", "Four", ""]);
        assert!(multi.seat_waiting(&lists, Some(2), &other));
        assert_eq!(titles(&mut multi), ["One", "Two", "Four", ""]);
        assert!(multi.seats[2].is_some() && !multi.seat_waiting(&lists, Some(2), &other));

        multi.waiting[3] = kept(2, "Other", "Three");
        assert!(!multi.forget_others(&lists));
        assert!(multi.forget_others(&names(&[(1, "Home")])));
        assert_eq!(titles(&mut multi), ["One", "Two", "", ""]);
    }

    #[test]
    fn a_kept_channel_finds_its_playlist_again() {
        let of = |list: &str, here, lists: &[(i64, &str)]| {
            let kept = KeptChannel { playlist: 1, list: list.into(), name: "One".into(), guide: String::new(), nth: 0 };
            is_of(&kept, here, &names(lists))
        };
        let before = [(1, "Home"), (2, "Other")];
        assert!(of("Home", 1, &before) && !of("Home", 2, &before));
        // Restored: the numbers are others, and the one of before may be of another playlist.
        let after = [(1, "Other"), (3, "Home")];
        assert!(of("Home", 3, &after) && !of("Home", 1, &after));
        // Renamed, or kept without a name.
        assert!(of("Old name", 1, &before) && of("", 1, &before));
        // Two of the same name: the number tells.
        assert!(!of("Home", 2, &[(1, "Home"), (2, "Home")]));
        assert!(!of("Gone", 2, &[(2, "Other")]));
    }

    #[test]
    fn a_layout_is_found_again_by_its_name() {
        assert!(Layout::ALL.into_iter().all(|layout| Layout::from_id(layout.id()) == Some(layout)));
        assert_eq!(Layout::from_id("from a newer version"), None);
        assert!((2..=MOST).all(|n| Layout::of(n).windows() == n));
    }
}
