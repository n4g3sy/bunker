//! Picture in Picture: what plays goes on in a small window over the others, by itself when Bunker is minimised.
//!
//! The window only paints the picture of the player there is: nothing is opened a second time. Where the desktop lets an
//! app put something over everything (layer shell: KDE, COSMIC, Hyprland, Sway and others), that is what it is, and it
//! is moved and sized here. GNOME does not: it is a window like others there, and the user keeps it on top from its menu.
//!
//! A layer-shell window cannot leave its screen. When the hand takes it to another one, a second window opens there and
//! the first, which the desktop tells of the pointer until the button is up, turns invisible. Then only the second stays.

use std::time::{Duration, Instant};

use gpui::layer_shell::{Anchor, KeyboardInteractivity, Layer, LayerShellOptions};
use gpui::prelude::*;
use gpui::{
    AnyElement, AnyWindowHandle, App, Bounds, Context, CursorStyle, DispatchPhase, DisplayId, Edges, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ResizeEdge, Size,
    Subscription, Task, TitlebarOptions, WeakEntity, Window, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowHandle, WindowKind, WindowOptions, WindowVisibility, canvas, div, linear_color_stop,
    linear_gradient, point, px, size,
};
use ui::anim::use_spring;
use ui::night::film;
use ui::spring::Tune;
use ui::theme::{Type, over};
use ui::{Slider, icon};

use super::Screen;
use super::controls::sound_icon;
use super::film::{JUMP, heading};
use crate::i18n::tr;
use crate::live::look::square;
use crate::settings;
use crate::state::View;

/// Some desktops and their rules know these windows by this name.
const TITLE: &str = "Picture-in-Picture";
const NARROWEST: f32 = 240.;
const WIDEST: f32 = 1600.;
/// Under this width there is only room for the buttons.
const ROOMY: f32 = 340.;
const RADIUS: f32 = 14.;
/// How far from its edges the window is taken to be sized.
const GRIP: f32 = 8.;
/// The pointer goes this far before the window follows: under it, it is a click.
const SLACK: f32 = 4.;
/// The window is not moved more often than this.
const PACE: Duration = Duration::from_millis(8);
/// The film is drawn at its new size once the hand rests.
const REST: Duration = Duration::from_millis(150);
/// The controls leave this long after the pointer.
const CALM: Duration = Duration::from_millis(2200);
const BUTTON: f32 = 34.;
/// One press of the arrows, in percent.
const STEP: i32 = 5;

/// What the small window shows of a film or of a channel.
pub struct Seen {
    pub picture: Option<(stage::Picture, f32)>,
    /// Width over height.
    pub aspect: f32,
    pub title: String,
    pub on: bool,
    /// The sound, in percent.
    pub level: u8,
    /// How much was seen. None for a channel, which has no end.
    pub share: Option<f32>,
    /// Why nothing moves.
    pub says: Option<String>,
}

/// The small window, as the big one knows it.
pub(super) struct Small {
    /// None while it opens.
    window: Option<AnyWindowHandle>,
    /// Bunker was minimised: it closes when Bunker is back.
    auto: bool,
    /// It has a channel, not a film.
    live: bool,
    /// Of the picture, in pixels of the screen, and its height in pixels of the layout.
    size: Option<((u32, u32), f32)>,
    opened: Instant,
    _open: Task<()>,
}

/// A screen, where it is among the others.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Room {
    id: DisplayId,
    at: Bounds<Pixels>,
}

fn rooms(cx: &App) -> Vec<Room> {
    let rooms = cx.displays().into_iter().map(|d| Room { id: d.id(), at: d.bounds() });
    rooms.filter(|room| room.at.size.width > px(0.) && room.at.size.height > px(0.)).collect()
}

/// What a screen is called from one day to the next.
fn name_of(id: DisplayId, cx: &App) -> Option<String> {
    Some(cx.displays().into_iter().find(|d| d.id() == id)?.uuid().ok()?.to_string())
}

/// Where a pointer gets to: like that of the desktop, it stays on the screens.
fn walk(to: Point<Pixels>, rooms: &[Room]) -> Option<(Point<Pixels>, Room)> {
    let near = |room: &Room| {
        let end = room.at.bottom_right() - point(px(1.), px(1.));
        point(to.x.clamp(room.at.left(), end.x), to.y.clamp(room.at.top(), end.y))
    };
    let far = |p: Point<Pixels>| (f32::from(p.x - to.x)).hypot(f32::from(p.y - to.y));
    let inside = rooms.iter().find(|room| room.at.contains(&to)).map(|room| (to, *room));
    inside.or_else(|| {
        let all = rooms.iter().map(|room| (near(room), *room));
        all.min_by(|a, b| far(a.0).total_cmp(&far(b.0)))
    })
}

impl Screen {
    pub(super) fn small_channel(&self) -> bool {
        self.small.as_ref().is_some_and(|s| s.live)
    }

    /// The size of the film, when it is the film that is in the small window.
    pub(super) fn small_film(&self) -> Option<((u32, u32), f32)> {
        self.small.as_ref().filter(|s| !s.live)?.size
    }

    /// Bunker was minimised, or is back. Some desktops say the same of a window on another workspace.
    pub(super) fn window_seen(&mut self, seen: WindowVisibility, window: &mut Window, cx: &mut Context<Self>) {
        match seen {
            WindowVisibility::Hidden if self.settings.small => {
                if self.to_show(self.live_on, cx).is_some_and(|seen| seen.on) {
                    self.open_small(true, window, cx);
                }
            }
            WindowVisibility::Visible if self.small.as_ref().is_some_and(|s| s.auto) => {
                self.drop_small(window, cx);
                self.size_film(window);
            }
            _ => {}
        }
    }

    fn to_show(&self, live: bool, cx: &App) -> Option<Seen> {
        if live {
            return self.live.as_ref()?.read(cx).seen();
        }
        let p = self.playing.as_ref()?;
        Some(Seen {
            picture: p.picture(),
            aspect: self.aspect.unwrap_or(super::ASPECT),
            title: heading(&p.what),
            on: p.on,
            level: if p.mute { 0 } else { self.settings.volume },
            share: Some(p.share()),
            says: p.waiting.then(|| tr("Chargement", "Loading").to_owned()),
        })
    }

    /// What plays leaves the window for a small one. `auto` when it is the desktop that hid Bunker.
    pub(super) fn open_small(&mut self, auto: bool, window: &mut Window, cx: &mut Context<Self>) {
        let live = self.live_on;
        // What comes after a film is chosen in Bunker.
        if self.small.is_some() || (!live && !auto && self.state.view == View::End) {
            return;
        }
        let Some(seen) = self.to_show(live, cx) else { return };
        let open = self.open_window(seen.aspect, Duration::ZERO, window, cx);
        self.small = Some(Small { window: None, auto, live, size: None, opened: Instant::now(), _open: open });
        if live && let Some(live) = self.live.clone() {
            live.update(cx, |live, cx| live.set_small(true, window, cx));
        } else if !auto {
            self.shrink_film(window, cx);
        }
        cx.notify();
    }

    /// Opens the window on the screen where it was left, or else on that of Bunker, or else on any.
    fn open_window(&self, aspect: f32, wait: Duration, window: &Window, cx: &mut Context<Self>) -> Task<()> {
        let (screen, main) = (cx.weak_entity(), window.window_handle());
        // One that is over everything is moved by Bunker, which must know how far the pointer goes.
        let movable = window.pointer_travel().is_some();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            // A desktop may have no screen for a while, when they sleep.
            while movable && cx.update(|_, cx| cx.displays().is_empty()).unwrap_or(false) {
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
            let found = this.update_in(cx, |this, window, cx| {
                let rooms = rooms(cx);
                let left = &this.settings.small_screen;
                let here = window.display(cx).map(|d| d.id());
                let room = (rooms.iter().find(|r| !left.is_empty() && name_of(r.id, cx).as_ref() == Some(left)))
                    .or_else(|| rooms.iter().find(|r| Some(r.id) == here))
                    .or(rooms.first())
                    .copied();
                (settle(this.settings.small_place, aspect, room.map(|r| r.at.size)), room)
            });
            let Ok((place, room)) = found else { return };
            let mut opened = None;
            for layer in [true, false].into_iter().filter(|layer| !layer || movable) {
                let screen = screen.clone();
                let made = cx.update(|_, cx| {
                    cx.open_window(options(layer, place, aspect, room.map(|r| r.id)), move |window, cx| {
                        cx.new(|cx| Pip::new(screen, main, layer, (place, room), aspect, window, cx))
                    })
                });
                let Ok(made) = made else { return };
                match made.await {
                    Ok(window) => {
                        opened = Some(window);
                        break;
                    }
                    Err(error) => log::info!("no small window this way: {error}"),
                }
            }
            _ = this.update_in(cx, |this, window, cx| match (opened, &mut this.small) {
                (Some(opened), Some(small)) => (small.window, small.opened) = (Some(opened.into()), Instant::now()),
                (Some(opened), None) => close(opened.into(), cx),
                (None, _) => {
                    this.small_back(window, cx);
                    let text = tr("La petite fenêtre ne s’ouvre pas ici.", "Picture in Picture does not open here.");
                    this.complain(text, cx);
                }
            });
        })
    }

    /// The desktop closed the window `gone`. One that is over everything has no button for that: its screen went away,
    /// and it opens on another.
    fn small_gone(&mut self, gone: AnyWindowHandle, layer: bool, window: &mut Window, cx: &mut Context<Self>) {
        // It was replaced, or it is Bunker that closed it.
        if !self.small.as_ref().is_some_and(|small| small.window.is_none_or(|w| w == gone)) {
            return;
        }
        let aspect = self.to_show(self.small_channel(), cx).map(|seen| seen.aspect);
        match (aspect, &self.small) {
            (Some(aspect), Some(small)) if layer && small.opened.elapsed() > Duration::from_secs(1) => {
                // The other screens may be moving too.
                let open = self.open_window(aspect, Duration::from_millis(400), window, cx);
                if let Some(small) = &mut self.small {
                    (small.window, small._open) = (None, open);
                }
            }
            _ => self.small_close(window, cx),
        }
    }

    /// The small window goes, and Bunker has the picture again. Nothing stops.
    pub(super) fn drop_small(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(small) = self.small.take() else { return };
        if let Some(window) = small.window {
            close(window, cx);
        }
        match self.live.clone().filter(|_| small.live) {
            Some(live) => live.update(cx, |live, cx| live.set_small(false, window, cx)),
            None => self.playing.iter_mut().for_each(|p| p.forget_size()),
        }
        cx.notify();
    }

    /// A film starts. There is one player, and one thing to look at.
    pub(super) fn small_makes_room(&mut self, corner: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(small) = &self.small else { return };
        if small.live {
            self.small_close(window, cx);
        } else if !corner && !small.auto {
            self.drop_small(window, cx);
        }
    }

    /// Back to Bunker, with what plays.
    pub(super) fn small_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(small) = &self.small else { return };
        let (live, auto) = (small.live, small.auto);
        self.drop_small(window, cx);
        match live {
            true if !self.live_on => self.open_live(window, cx),
            true => {}
            false if auto => self.size_film(window),
            false => self.grow_film(window, cx),
        }
        window.activate_window();
    }

    /// The small window was closed. A film waits in Bunker, where it was left; a channel does not wait.
    pub(super) fn small_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let live = self.small_channel();
        self.drop_small(window, cx);
        if !live {
            // In a room, that would stop everyone.
            if self.playing.as_ref().is_some_and(|p| !p.shared) {
                self.set_playing(false, window, cx);
            }
        } else if let Some(live) = self.live.clone() {
            let open = self.live_on;
            live.update(cx, |live, cx| match open {
                true => live.stop_watching(window, cx),
                false => live.leave(window, cx),
            });
        }
    }

    fn small_toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.live.clone().filter(|_| self.small_channel()) {
            Some(live) => live.update(cx, |live, cx| live.pause_or_go_on(cx)),
            None => self.toggle_play(window, cx),
        }
    }

    fn small_mute(&mut self, cx: &mut Context<Self>) {
        match self.live.clone().filter(|_| self.small_channel()) {
            Some(live) => live.update(cx, |live, cx| live.turn_mute(cx)),
            None => self.toggle_mute(cx),
        }
    }

    fn small_volume(&mut self, level: u8, window: &mut Window, cx: &mut Context<Self>) {
        match self.live.clone().filter(|_| self.small_channel()) {
            Some(live) => live.update(cx, |live, cx| live.set_volume(level, cx)),
            None => self.set_volume(level, window, cx),
        }
    }

    /// Ten seconds of a film, or a channel.
    fn small_step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.live.clone().filter(|_| self.small_channel()) {
            Some(live) => live.update(cx, |live, cx| live.zap(forward, window, cx)),
            None => self.jump(if forward { JUMP } else { -JUMP }, cx),
        }
    }

    fn small_seek(&mut self, share: f32, cx: &mut Context<Self>) {
        if !self.small_channel()
            && let Some(length) = self.playing.as_ref().map(|p| p.duration())
        {
            self.seek(f64::from(share) * length, cx);
        }
    }

    fn small_sized(&mut self, size: (u32, u32), height: f32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(small) = &mut self.small else { return };
        small.size = Some((size, height));
        match self.live.clone().filter(|_| self.small_channel()) {
            Some(live) => live.update(cx, |live, _| live.size_small(size, height)),
            None => self.size_film(window),
        }
    }

    fn small_placed(&mut self, (place, room): (settings::Small, Option<Room>), cx: &mut Context<Self>) {
        self.settings.small_place = place;
        if let Some(name) = room.and_then(|room| name_of(room.id, cx)) {
            self.settings.small_screen = name;
        }
        self.save_settings(cx);
    }
}

/// A window cannot close itself while it is being used.
fn close(window: AnyWindowHandle, cx: &mut App) {
    cx.defer(move |cx| _ = window.update(cx, |_, window, _| window.remove_window()));
}

fn options(layer: bool, place: settings::Small, aspect: f32, display: Option<DisplayId>) -> WindowOptions {
    let bounds = Bounds::new(Point::default(), extent(place, aspect));
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some(TITLE.into()), ..Default::default() }),
        // What is being done goes on.
        focus: false,
        kind: match layer {
            true => WindowKind::LayerShell(LayerShellOptions {
                namespace: "bunker-pip".into(),
                layer: Layer::Overlay,
                anchor: Anchor::BOTTOM | Anchor::RIGHT,
                margin: Some((px(0.), px(place.right), px(place.bottom), px(0.))),
                keyboard_interactivity: KeyboardInteractivity::OnDemand,
                ..Default::default()
            }),
            false => WindowKind::Normal,
        },
        display_id: display,
        app_id: Some(crate::APP_ID.into()),
        window_min_size: Some(size(px(NARROWEST), px(NARROWEST / 2.4))),
        window_background: WindowBackgroundAppearance::Transparent,
        window_decorations: Some(WindowDecorations::Client),
        low_power_frame_interval: None,
        thermal_frame_interval: None,
        inactive_frame_interval: None,
        ..Default::default()
    }
}

fn extent(place: settings::Small, aspect: f32) -> Size<Pixels> {
    size(px(place.width.round()), px((place.width / aspect.max(0.2)).round()))
}

/// A place from another day, on a screen that may be another one.
fn settle(place: settings::Small, aspect: f32, room: Option<Size<Pixels>>) -> settings::Small {
    let sane = |v: f32, least: f32, most: f32| if v.is_finite() { v.clamp(least, most.max(least)) } else { least };
    let (w, h) = room.map_or((f32::INFINITY, f32::INFINITY), |r| (r.width.into(), r.height.into()));
    let width = sane(place.width, NARROWEST, WIDEST.min(w * 0.9).min(h * 0.9 * aspect));
    let tall = width / aspect.max(0.2);
    settings::Small {
        width: width.round(),
        right: sane(place.right, 0., (w - width).min(1e5)).round(),
        bottom: sane(place.bottom, 0., (h - tall).min(1e5)).round(),
    }
}

/// The place on a screen of a window that the hand has by this point of it.
fn carried(start: settings::Small, aspect: f32, grab: (f32, f32), at: Point<Pixels>, room: Room) -> settings::Small {
    // As wide as when it was taken, where there is room.
    let size = extent(settle(start, aspect, Some(room.at.size)), aspect);
    let end = room.at.bottom_right() - at;
    let place = settings::Small {
        width: size.width.into(),
        right: f32::from(end.x) - f32::from(size.width) * (1. - grab.0),
        bottom: f32::from(end.y) - f32::from(size.height) * (1. - grab.1),
    };
    settle(place, aspect, Some(room.at.size))
}

/// The edges of the window that the hand has. None of them moves it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Grip {
    left: bool,
    right: bool,
    top: bool,
    bottom: bool,
}

impl Grip {
    fn edge(self) -> Option<ResizeEdge> {
        Some(match (self.left, self.right, self.top, self.bottom) {
            (true, _, true, _) => ResizeEdge::TopLeft,
            (true, _, _, true) => ResizeEdge::BottomLeft,
            (true, ..) => ResizeEdge::Left,
            (_, true, true, _) => ResizeEdge::TopRight,
            (_, true, _, true) => ResizeEdge::BottomRight,
            (_, true, ..) => ResizeEdge::Right,
            (_, _, true, _) => ResizeEdge::Top,
            (_, _, _, true) => ResizeEdge::Bottom,
            _ => return None,
        })
    }

    /// The place of a window that follows the hand by this much. The other side stays where it is, and the shape of the
    /// film is kept.
    fn follow(self, place: settings::Small, aspect: f32, (dx, dy): (f32, f32)) -> settings::Small {
        if self == Self::default() {
            let (right, bottom) = ((place.right - dx).max(0.), (place.bottom - dy).max(0.));
            return settings::Small { right: right.round(), bottom: bottom.round(), ..place };
        }
        let wide = if self.left {
            -dx
        } else if self.right {
            dx
        } else {
            0.
        };
        let tall = aspect
            * if self.top {
                -dy
            } else if self.bottom {
                dy
            } else {
                0.
            };
        let by = if wide.abs() > tall.abs() { wide } else { tall };
        // The screen ends there.
        let most = if self.right { place.width + place.right } else { WIDEST };
        let most = if self.bottom { most.min(place.width + place.bottom * aspect) } else { most };
        let width = (place.width + by).clamp(NARROWEST, most.clamp(NARROWEST, WIDEST)).round();
        let more = width - place.width;
        settings::Small {
            width,
            right: if self.right { (place.right - more).max(0.).round() } else { place.right },
            bottom: if self.bottom { (place.bottom - more / aspect).max(0.).round() } else { place.bottom },
        }
    }
}

struct Hold {
    grip: Grip,
    /// Where the pointer and the window were when it was taken.
    from: Point<Pixels>,
    start: settings::Small,
    moving: bool,
    /// Where the pointer is among the screens, and what `hand` said then.
    at: Point<Pixels>,
    last: Point<Pixels>,
    /// The point of the window that the pointer has, as a share of its size.
    grab: (f32, f32),
}

/// The window on another screen, while the hand has this one.
struct Guest {
    room: Room,
    place: settings::Small,
    /// None while it opens.
    window: Option<WindowHandle<Pip>>,
    _open: Task<()>,
}

pub struct Pip {
    screen: WeakEntity<Screen>,
    main: AnyWindowHandle,
    /// It is over everything, and Bunker moves it. Otherwise the desktop does.
    layer: bool,
    place: settings::Small,
    /// Its screen. Unknown where the desktop places it.
    room: Option<Room>,
    aspect: f32,
    hold: Option<Hold>,
    guest: Option<Guest>,
    /// The window that the hand has, when it has this one through it.
    carrier: Option<WindowHandle<Pip>>,
    /// When the window was last put somewhere.
    put: Instant,
    /// When the pointer last moved over it.
    moved: Instant,
    /// The size the film was last asked to have.
    told: Option<((u32, u32), f32)>,
    telling: Task<()>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl Pip {
    fn new(
        screen: WeakEntity<Screen>,
        main: AnyWindowHandle,
        layer: bool,
        (place, room): (settings::Small, Option<Room>),
        aspect: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (focus, me) = (cx.focus_handle(), window.window_handle());
        window.focus(&focus, cx);
        let mut subscriptions = vec![
            // Closed by the desktop, or with the screen it was on.
            cx.on_release(move |this: &mut Self, cx| {
                if let Some(guest) = this.guest.take().and_then(|guest| guest.window) {
                    close(guest.into(), cx);
                }
                match this.carrier {
                    Some(carrier) => cx.defer(move |cx| _ = carrier.update(cx, |this, _, cx| this.guest_gone(me, cx))),
                    None => this.ask(cx, move |screen, window, cx| screen.small_gone(me, layer, window, cx)),
                }
            }),
        ];
        if layer {
            let this = cx.weak_entity();
            subscriptions.push(cx.observe_displays(move |_, cx| {
                _ = this.update(cx, |this, cx| {
                    let Some(room) = this.room else { return };
                    match rooms(cx).into_iter().find(|r| r.id == room.id) {
                        Some(room) => this.room = Some(room),
                        // Some desktops leave the window of a screen that is switched off as it is, unseen.
                        None => close(me, cx),
                    }
                });
            }));
        }
        if let Some(screen) = screen.upgrade() {
            subscriptions.push(cx.observe(&screen, Self::follow));
            if let Some(live) = screen.read(cx).live.clone() {
                subscriptions.push(cx.observe(&live, |this: &mut Self, _, cx| {
                    if let Some(screen) = this.screen.upgrade() {
                        this.follow(screen, cx);
                    }
                }));
            }
        }
        Self {
            screen,
            main,
            layer,
            place,
            room,
            aspect,
            hold: None,
            guest: None,
            carrier: None,
            put: Instant::now(),
            moved: Instant::now(),
            told: None,
            telling: Task::ready(()),
            focus,
            _subscriptions: subscriptions,
        }
    }

    /// Something changed in Bunker.
    fn follow(&mut self, screen: gpui::Entity<Screen>, cx: &mut Context<Self>) {
        let seen = {
            let screen = screen.read(cx);
            screen.small.as_ref().map(|small| screen.to_show(small.live, cx).is_some())
        };
        // It was stopped from somewhere else.
        if seen == Some(false) {
            self.ask(cx, |screen, window, cx| screen.drop_small(window, cx));
        }
        cx.notify();
    }

    /// Does something in the window of Bunker, once this one is no longer in use.
    fn ask(&self, cx: &mut App, act: impl FnOnce(&mut Screen, &mut Window, &mut Context<Screen>) + 'static) {
        let (screen, main) = (self.screen.clone(), self.main);
        cx.defer(move |cx| {
            _ = main.update(cx, |_, window, cx| screen.update(cx, |screen, cx| act(screen, window, cx)));
        });
    }

    fn take(&mut self, grip: Grip, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        if grip == Grip::default() && event.click_count == 2 {
            return self.ask(cx, Screen::small_back);
        }
        if !self.layer
            && let Some(edge) = grip.edge()
        {
            return window.start_window_resize(edge);
        }
        let (from, view) = (self.hand(event.position, window), window.viewport_size());
        let corner = self.room.map_or(Point::default(), |room| {
            let size = extent(self.place, self.aspect);
            room.at.bottom_right() - point(px(self.place.right) + size.width, px(self.place.bottom) + size.height)
        });
        self.hold = Some(Hold {
            grip,
            from,
            start: self.place,
            moving: false,
            at: corner + event.position,
            last: from,
            grab: (event.position.x / view.width, event.position.y / view.height),
        });
        cx.notify();
    }

    /// Where the pointer is. Its position is measured from the window, by some desktops from where the window was when
    /// the button went down, so a window that moves itself goes by how far the pointer went.
    fn hand(&self, position: Point<Pixels>, window: &Window) -> Point<Pixels> {
        window.pointer_travel().filter(|_| self.layer).unwrap_or(position)
    }

    fn drag(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let hand = self.hand(event.position, window);
        let Some(hold) = &mut self.hold else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            return self.let_go(window, cx);
        }
        let by = hand - hold.from;
        if !hold.moving && f32::from(by.x.abs().max(by.y.abs())) < SLACK {
            return;
        }
        hold.moving = true;
        if !self.layer {
            self.hold = None;
            return window.start_window_move();
        }
        if self.put.elapsed() >= PACE {
            self.go_along(window, cx);
        }
    }

    /// The window goes where the hand is.
    fn go_along(&mut self, window: &Window, cx: &mut Context<Self>) {
        let now = self.hand(Point::default(), window);
        let Some(hold) = &mut self.hold else { return };
        if hold.grip != Grip::default() {
            let by = now - hold.from;
            let place = hold.grip.follow(hold.start, self.aspect, (by.x.into(), by.y.into()));
            if place != self.place {
                self.put(place, window);
            }
            return;
        }
        let Some((at, room)) = walk(hold.at + now - hold.last, &rooms(cx)) else { return };
        (hold.at, hold.last) = (at, now);
        let place = carried(hold.start, self.aspect, hold.grab, at, room);
        if self.room.is_none_or(|here| here.id == room.id) {
            if self.guest.take().and_then(|guest| guest.window).is_some_and(|guest| {
                close(guest.into(), cx);
                true
            }) {
                // It shows again: the film takes the size it has here.
                self.told = None;
                cx.notify();
            }
            if place != self.place {
                self.put(place, window);
            }
        } else {
            self.visit(room, place, window, cx);
        }
    }

    /// The hand is over another screen, and the window shows there.
    fn visit(&mut self, room: Room, place: settings::Small, window: &Window, cx: &mut Context<Self>) {
        self.put = Instant::now();
        if let Some(guest) = self.guest.as_mut().filter(|guest| guest.room.id == room.id) {
            guest.place = place;
            if let Some(guest) = guest.window {
                _ = guest.update(cx, |guest, window, cx| guest.carry(place, window, cx));
            }
            return;
        }
        let (screen, main, aspect) = (self.screen.clone(), self.main, self.aspect);
        let me = window.window_handle().downcast::<Self>();
        let open = cx.spawn(async move |this, cx| {
            let made = cx.update(|cx| {
                cx.open_window(options(true, place, aspect, Some(room.id)), move |window, cx| {
                    cx.new(|cx| {
                        let mut guest = Self::new(screen, main, true, (place, Some(room)), aspect, window, cx);
                        guest.carrier = me;
                        guest
                    })
                })
            });
            let made = match made.await {
                Ok(made) => made,
                Err(error) => return log::warn!("no small window on that screen: {error}"),
            };
            let kept = this.update(cx, |this, cx| {
                let Some(guest) = this.guest.as_mut().filter(|guest| guest.room.id == room.id) else { return false };
                guest.window = Some(made);
                let place = guest.place;
                _ = made.update(cx, |guest, window, cx| guest.carry(place, window, cx));
                if this.hold.is_none() {
                    this.hand_over(cx);
                }
                cx.notify();
                true
            });
            if !kept.unwrap_or(false) {
                cx.update(|cx| close(made.into(), cx));
            }
        });
        // The one of a third screen goes.
        if let Some(old) = self.guest.replace(Guest { room, place, window: None, _open: open })
            && let Some(old) = old.window
        {
            close(old.into(), cx);
        }
        cx.notify();
    }

    fn carry(&mut self, place: settings::Small, window: &Window, cx: &mut Context<Self>) {
        self.moved = Instant::now();
        if place != self.place {
            self.put(place, window);
        }
        cx.notify();
    }

    /// The screen the hand was over went away: this window shows again, where it was.
    fn guest_gone(&mut self, gone: AnyWindowHandle, cx: &mut Context<Self>) {
        if self
            .guest
            .as_ref()
            .and_then(|guest| guest.window)
            .is_some_and(|window| AnyWindowHandle::from(window) == gone)
        {
            (self.guest, self.hold, self.told) = (None, None, None);
            cx.notify();
        }
    }

    /// The button is up over another screen: the window there is the one that stays.
    fn hand_over(&mut self, cx: &mut Context<Self>) {
        let Some((room, place, next)) = self.guest.as_ref().and_then(|g| Some((g.room, g.place, g.window?))) else {
            // Once it is open.
            return;
        };
        self.guest = None;
        _ = next.update(cx, |next, _, cx| {
            next.carrier = None;
            cx.notify();
        });
        self.ask(cx, move |screen, _, cx| {
            let old = screen.small.as_mut().and_then(|small| {
                small.opened = Instant::now();
                small.window.replace(next.into())
            });
            // All was closed meanwhile.
            if let Some(old) = old.or(screen.small.is_none().then(|| next.into())) {
                close(old, cx);
            }
            screen.small_placed((place, Some(room)), cx);
        });
    }

    fn put(&mut self, place: settings::Small, window: &Window) {
        self.put = Instant::now();
        self.place = place;
        let margin = Edges { top: px(0.), right: px(place.right), bottom: px(place.bottom), left: px(0.) };
        window.set_layer_place(extent(place, self.aspect), margin);
    }

    fn let_go(&mut self, window: &Window, cx: &mut Context<Self>) {
        let moved = self.hold.as_ref().is_some_and(|hold| hold.moving);
        if moved {
            self.go_along(window, cx);
        }
        self.hold = None;
        if self.guest.is_some() {
            self.hand_over(cx);
        } else if moved {
            let to = (self.place, self.room);
            self.ask(cx, move |screen, _, cx| screen.small_placed(to, cx));
        }
        cx.notify();
    }

    /// The film may say its shape only once it is open.
    fn shape(&mut self, aspect: f32, window: &mut Window) {
        if (aspect / self.aspect - 1.).abs() < 0.01 {
            return;
        }
        self.aspect = aspect;
        match self.layer {
            true => self.put(self.place, window),
            false => {
                let width = f32::from(window.viewport_size().width);
                window.resize(extent(settings::Small { width, ..self.place }, aspect));
            }
        }
    }

    /// The film is drawn at the size it has here: at once the first time, then when the hand rests.
    fn measure(&mut self, window: &Window, cx: &mut Context<Self>) {
        let view = window.viewport_size();
        let (w, h) = (f32::from(view.width), f32::from(view.height));
        let (w, h) = if w / h.max(1.) > self.aspect { (h * self.aspect, h) } else { (w, w / self.aspect) };
        let scale = window.scale_factor();
        let size = (((w * scale).round() as u32).max(2), ((h * scale).round() as u32).max(2));
        if self.told.is_some_and(|(told, _)| told == size) {
            return;
        }
        let wait = if self.told.is_some() { REST } else { Duration::ZERO };
        self.told = Some((size, h));
        self.telling = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            _ = this.update(cx, |this, cx| {
                this.ask(cx, move |screen, window, cx| screen.small_sized(size, h, window, cx));
            });
        });
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform {
            return;
        }
        self.moved = Instant::now();
        match stroke.key.as_str() {
            "space" => self.ask(cx, Screen::small_toggle),
            "m" => self.ask(cx, |screen, _, cx| screen.small_mute(cx)),
            "left" | "right" => {
                let forward = stroke.key == "right";
                self.ask(cx, move |screen, window, cx| screen.small_step(forward, window, cx));
            }
            "up" | "down" => self.louder(if stroke.key == "up" { STEP } else { -STEP }, cx),
            "v" | "escape" | "f" => self.ask(cx, Screen::small_back),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn louder(&mut self, by: i32, cx: &mut Context<Self>) {
        self.moved = Instant::now();
        self.ask(cx, move |screen, window, cx| {
            let level = (i32::from(screen.settings.volume) + by).clamp(0, 100) as u8;
            screen.small_volume(level, window, cx);
        });
    }

    fn button(
        &self,
        (id, name, glyph): (&'static str, &'static str, &'static str),
        cx: &mut Context<Self>,
        act: impl Fn(&mut Screen, &mut Window, &mut Context<Screen>) + Copy + 'static,
    ) -> AnyElement {
        square(id, name, glyph, BUTTON, (film::glass(), film::control(), film::ink()))
            .on_click(cx.listener(move |this, _, _, cx| this.ask(cx, act)))
            .into_any_element()
    }

    fn controls(&self, seen: &Seen, live: bool, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let clear = film::shade(0.);
        let pin = (!self.layer).then(|| {
            // Only the user may ask this of GNOME, from the menu of the window.
            let name = tr("Garder au premier plan", "Always on top");
            square("small-pin", name, "pin", BUTTON, (film::glass(), film::control(), film::ink())).on_click(
                cx.listener(|_, event: &gpui::ClickEvent, window, _| window.show_window_menu(event.position())),
            )
        });
        let head = div()
            .absolute()
            .left_0()
            .right_0()
            .top_0()
            .p(px(10.))
            .pb(px(26.))
            .flex()
            .items_center()
            .gap(px(6.))
            .bg(linear_gradient(180., linear_color_stop(film::shade(0.7), 0.), linear_color_stop(clear, 1.)))
            .child(div().flex_1().min_w_0().pl(px(4.)).medium(13.5).truncate().child(seen.title.clone()))
            .children(pin)
            .child(self.button(("small-back", tr("Revenir à Bunker", "Back to Bunker"), "max"), cx, Screen::small_back))
            .child(self.button(("small-close", tr("Fermer", "Close"), "close"), cx, Screen::small_close));
        let (play, name) = if seen.on { ("pause", tr("Pause", "Pause")) } else { ("play", tr("Lecture", "Play")) };
        let [before, after] = match live {
            true => [("small-before", "Previous channel", "prev"), ("small-after", "Next channel", "next")],
            false => [
                ("small-before", tr("Reculer de 10 s", "Back 10 s"), "back"),
                ("small-after", tr("Avancer de 10 s", "Forward 10 s"), "fwd"),
            ],
        };
        let pip = cx.entity().downgrade();
        let slider =
            Slider::new("small-volume", tr("Volume", "Volume"), f32::from(seen.level) / 100., move |share, _, cx| {
                _ = pip.update(cx, |this, cx| {
                    this.moved = Instant::now();
                    let level = (share * 100.).round() as u8;
                    this.ask(cx, move |screen, window, cx| screen.small_volume(level, window, cx));
                });
            });
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(self.button(("small-play", name, play), cx, Screen::small_toggle))
            .child(self.button(before, cx, |screen, window, cx| screen.small_step(false, window, cx)))
            .child(self.button(after, cx, |screen, window, cx| screen.small_step(true, window, cx)))
            .child(div().flex_1())
            .child(self.button(
                ("small-mute", tr("Couper le son", "Mute"), sound_icon(seen.level)),
                cx,
                |screen, _, cx| screen.small_mute(cx),
            ))
            .children((width >= ROOMY).then(|| slider.width(84.).over_film()));
        let foot = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .p(px(10.))
            .pt(px(26.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .bg(linear_gradient(0., linear_color_stop(film::shade(0.8), 0.), linear_color_stop(clear, 1.)))
            .child(buttons)
            .children(seen.share.map(|share| self.line(share, width - 20., cx)));
        div().absolute().inset_0().text_color(film::ink()).child(head).child(foot).into_any_element()
    }

    /// How much of the film was seen. A press goes there.
    fn line(&self, share: f32, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .id("small-line")
            .debug_selector(|| "small-line".into())
            .h(px(14.))
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let to = ((f32::from(event.position.x) - 10.) / width.max(1.)).clamp(0., 1.);
                    this.ask(cx, move |screen, _, cx| screen.small_seek(to, cx));
                }),
            )
            .child(
                div()
                    .w_full()
                    .h(px(4.))
                    .rounded(px(2.))
                    .bg(over::track())
                    .child(div().h_full().rounded(px(2.)).w(gpui::relative(share.clamp(0., 1.))).bg(over::primary())),
            )
    }

    /// The edges of the window, to size it.
    fn grips(&self, view: Size<Pixels>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (w, h) = (f32::from(view.width), f32::from(view.height));
        // The corners are wider than the edges: they are harder to find.
        let (far, thin) = (GRIP * 2., GRIP);
        let all = [
            ((true, false, false, false), (0., far, thin, h - 2. * far), CursorStyle::ResizeLeftRight),
            ((false, true, false, false), (w - thin, far, thin, h - 2. * far), CursorStyle::ResizeLeftRight),
            ((false, false, true, false), (far, 0., w - 2. * far, thin), CursorStyle::ResizeUpDown),
            ((false, false, false, true), (far, h - thin, w - 2. * far, thin), CursorStyle::ResizeUpDown),
            ((true, false, true, false), (0., 0., far, far), CursorStyle::ResizeUpLeftDownRight),
            ((false, true, false, true), (w - far, h - far, far, far), CursorStyle::ResizeUpLeftDownRight),
            ((false, true, true, false), (w - far, 0., far, far), CursorStyle::ResizeUpRightDownLeft),
            ((true, false, false, true), (0., h - far, far, far), CursorStyle::ResizeUpRightDownLeft),
        ];
        let strip = |((left, right, top, bottom), (x, y, w, h), cursor)| {
            let grip = Grip { left, right, top, bottom };
            let strip = div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).cursor(cursor);
            strip
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event, window, cx| this.take(grip, event, window, cx)),
                )
                .into_any_element()
        };
        all.into_iter().map(strip).collect()
    }

    /// While the hand has the window, it is followed wherever it goes.
    fn held(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(carrier) = self.carrier {
            return Some(handed(carrier).absolute().inset_0().into_any_element());
        }
        self.hold.as_ref()?;
        let pip = cx.entity();
        let follow = canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let moved = pip.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        moved.update(cx, |this, cx| this.drag(event, window, cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        pip.update(cx, |this, cx| this.let_go(window, cx));
                    }
                });
            },
        );
        Some(follow.absolute().inset_0().into_any_element())
    }
}

/// Some desktops tell the window under the pointer, not the one where the button went down.
fn handed(carrier: WindowHandle<Pip>) -> gpui::Canvas<()> {
    // Not at once: the carrier will want to move the window that is being told.
    canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let event = event.clone();
                    cx.defer(move |cx| _ = carrier.update(cx, |this, window, cx| this.drag(&event, window, cx)));
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    cx.defer(move |cx| _ = carrier.update(cx, |this, window, cx| this.let_go(window, cx)));
                }
            });
        },
    )
}

impl Render for Pip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = self.screen.upgrade();
        let seen = screen.as_ref().and_then(|screen| {
            let screen = screen.read(cx);
            let live = screen.small_channel();
            Some((screen.to_show(live, cx)?, live))
        });
        if self.guest.as_ref().is_some_and(|guest| guest.window.is_some()) {
            return div().id("small").size_full().children(self.held(cx));
        }
        let root = div().id("small").size_full().relative().rounded(px(RADIUS)).overflow_hidden().bg(gpui::black());
        let Some((seen, live)) = seen else {
            // It opened too late.
            if screen.is_some_and(|screen| screen.read(cx).small.is_none()) {
                close(window.window_handle(), cx);
            }
            return root;
        };
        self.shape(seen.aspect, window);
        self.measure(window, cx);
        let view = window.viewport_size();
        let near = window.is_window_hovered() && self.moved.elapsed() < CALM;
        let up = near || !seen.on || self.hold.is_some() || self.carrier.is_some();
        let there = use_spring("small-controls", f32::from(up), Tune::FADE, window, cx).clamp(0., 1.);
        let picture = seen.picture.as_ref().map(|(picture, opacity)| {
            let film = stage::film(picture.clone(), stage::Fit::Contain, px(RADIUS));
            div().absolute().inset_0().opacity(*opacity).child(film)
        });
        // Nothing has come yet, or it stopped.
        let says = seen.says.clone().map(|text| {
            let text = div().px(px(14.)).py(px(8.)).rounded(px(12.)).bg(film::glass()).medium(13.5).child(text);
            div().absolute().inset_0().flex().items_center().justify_center().text_color(film::ink()).child(text)
        });
        let controls = (up || there > 0.02).then(|| {
            div().absolute().inset_0().opacity(there).child(self.controls(&seen, live, view.width.into(), cx))
        });
        root.track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .cursor(CursorStyle::Arrow)
            .on_mouse_move(cx.listener(|this, _, _, cx| {
                this.moved = Instant::now();
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event, window, cx| this.take(Grip::default(), event, window, cx)),
            )
            .on_scroll(cx.listener(|this, event: &gpui::ScrollEvent, _, cx| {
                let by = f32::from(event.delta.pixel_delta(px(20.)).y);
                if by.abs() >= 1. {
                    this.louder(if by > 0. { STEP } else { -STEP }, cx);
                }
            }))
            .children(picture)
            .children((seen.picture.is_none() && seen.says.is_none()).then(|| {
                div().absolute().inset_0().flex().items_center().justify_center().child(icon(
                    "logo",
                    48.,
                    film::control(),
                ))
            }))
            .children(says)
            .children(controls)
            .children(self.grips(view, cx))
            .children(self.held(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: f32 = 2.;

    fn at(width: f32, right: f32, bottom: f32) -> settings::Small {
        settings::Small { width, right, bottom }
    }

    #[test]
    fn the_hand_moves_it_up_to_the_edge_of_the_screen() {
        let moved = Grip::default().follow(at(400., 20., 20.), WIDE, (-100., 50.));
        assert_eq!(moved, at(400., 120., 0.));
    }

    #[test]
    fn the_side_that_is_not_held_stays() {
        let left = Grip { left: true, ..Grip::default() };
        assert_eq!(left.follow(at(400., 20., 20.), WIDE, (-100., 3.)), at(500., 20., 20.));
        let corner = Grip { right: true, bottom: true, ..Grip::default() };
        // 60 wider, so 30 taller.
        assert_eq!(corner.follow(at(400., 100., 100.), WIDE, (60., 10.)), at(460., 40., 70.));
        assert_eq!(corner.follow(at(400., 100., 30.), WIDE, (500., 0.)), at(460., 40., 0.), "the screen ends");
        assert_eq!(left.follow(at(400., 20., 20.), WIDE, (900., 0.)).width, NARROWEST);
    }

    fn room(k: u64, x: f32, y: f32, w: f32, h: f32) -> Room {
        Room { id: DisplayId::new(k), at: Bounds::new(point(px(x), px(y)), size(px(w), px(h))) }
    }

    #[test]
    fn the_hand_goes_from_screen_to_screen() {
        // A wide one, a small one higher on its right, and one on its left, turned.
        let all =
            [room(1, 0., 0., 2560., 1440.), room(2, 2560., -300., 1280., 720.), room(3, -1080., 0., 1080., 1920.)];
        let to = |x: f32, y: f32| walk(point(px(x), px(y)), &all).map(|(at, room)| (at, u64::from(room.id)));
        assert_eq!(to(2600., 100.), Some((point(px(2600.), px(100.)), 2)));
        assert_eq!(to(-10., 1900.), Some((point(px(-10.), px(1900.)), 3)));
        assert_eq!(to(2570., 1000.), Some((point(px(2559.), px(1000.)), 1)), "nothing is there");
        assert_eq!(walk(Point::default(), &[]), None);
        // Held by its middle, it is under the hand, and whole.
        let start = at(480., 24., 24.);
        let there = |x: f32, y: f32, k: usize| carried(start, WIDE, (0.5, 0.5), point(px(x), px(y)), all[k]);
        assert_eq!(there(3200., 60., 1), at(480., 400., 240.));
        assert_eq!(there(2561., -299., 1), at(480., 800., 480.));
        assert_eq!(carried(at(1600., 0., 0.), WIDE, (0.5, 0.5), point(px(3200.), px(60.)), all[1]).width, 1152.);
    }

    #[test]
    fn a_place_from_another_screen_is_brought_back() {
        let room = Some(size(px(1280.), px(720.)));
        assert_eq!(settle(at(480., 3000., 2000.), WIDE, room), at(480., 800., 480.));
        assert_eq!(settle(at(f32::NAN, 0., 0.), WIDE, room).width, NARROWEST);
        assert_eq!(settle(at(480., 24., 24.), WIDE, None), at(480., 24., 24.));
    }
}
