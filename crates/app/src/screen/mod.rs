//! The window: turns what the user does into changes of the state, and draws what the springs say.

mod alert;
mod backup;
mod calendar;
mod collections;
mod controls;
mod corner;
mod days;
mod film;
mod find;
mod front;
mod hello;
mod history;
mod home;
mod hop;
mod key;
mod knobs;
mod local;
mod page;
mod parts;
mod pip;
mod player_menu;
mod posters;
mod preview;
mod quick;
mod reminders;
mod requests;
mod settings;
mod setup;
mod shelves;
mod sources;
#[cfg(test)]
mod tests;
mod themes;
mod title;
mod titlebar;
mod together;
mod trailer;
mod walk;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    Context, CursorStyle, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollEvent, Subscription, Task, Window, div, px,
};
use library::{Art, Library};
use silo::events::Notice;
use ui::anim::Entrance;
use ui::input::Changed;
use ui::theme;

use crate::backend::{Asked, Backend, Content, News, Told};
use crate::data;
use crate::data::Home;
use crate::desktop::{self, Desktop};
use crate::engine;
use crate::files::Ask;
use crate::i18n::tr;
use crate::layout::{self, Frame, resist};
use crate::live::{self, Live};
use crate::menu::Sections;
use crate::meter;
use crate::motion::Motion;
use crate::pad;
use crate::picture::{self, Picture};
use crate::report::Fault;
use crate::settings::Settings;
use crate::state::{Page, State, View};
use hello::{Hello, Step};
pub use pip::Seen;
use player_menu::Panel;
pub(crate) use settings::SUBTITLES;

/// Under this distance a press is a click.
const SLOP: f32 = 7.;
/// Between two wheel events that open or close the drawer.
const WHEEL_PAUSE: Duration = Duration::from_millis(500);
/// How long an error stays.
const TROUBLE: Duration = Duration::from_secs(6);
/// Same when there is a button to reach.
const TROUBLE_TOLD: Duration = Duration::from_secs(12);

/// How long the app waits for mpv before it ends.
const GOODBYE: Duration = Duration::from_secs(2);

pub struct Screen {
    library: Library,
    home: Home,
    /// None with the sample content.
    backend: Option<Backend>,
    hello: Hello,
    setup: setup::Setup,
    /// The button that waits for a second press.
    sure: Option<gpui::SharedString>,
    over: Option<sources::Over>,
    backup: Option<backup::Panel>,
    /// The keyboard is on it, rather than on one of its buttons.
    backup_focus: FocusHandle,
    settings: Settings,
    settings_page: settings::Page,
    key: key::Key,
    /// The server does not answer.
    offline: bool,
    /// The desktop asks for less motion.
    calm: bool,
    /// The desktop is light.
    daylight: bool,
    /// Everything there is was read, once at least.
    whole: bool,
    /// Something the user asked for did not work. Goes away by itself.
    trouble: Option<String>,
    /// The same for a report, when it can be a fault of the app.
    fault: Option<Fault>,
    /// The last of them, which still shows while it goes.
    said: String,
    /// The page of the current title, and the work that reads it.
    page: title::Open,
    reading: Task<()>,
    state: State,
    motion: Motion,
    picture: Picture,
    asks: requests::Page,
    find: find::Find,
    /// The room this window is in, with those who watch the same film.
    together: together::Company,
    local: local::Page,
    /// The server lets films be kept on this PC.
    keeps: bool,
    /// How far each line of pictures was scrolled.
    lines: HashMap<&'static str, f32>,
    front: front::Front,
    trailer: Option<trailer::Trailer>,
    /// How much of it shows, and when the last one was closed, while its place fades.
    trailer_lit: f32,
    trailer_gone: Option<Instant>,
    /// Trailers looked for before they are asked for.
    early: Vec<trailer::Early>,
    /// What the home page was made from, to make it again.
    shelves_told: Vec<library::sync::Collection>,
    asked: Asked,
    calendar: calendar::Calendar,
    history: history::History,
    focus: FocusHandle,
    drag: Option<Drag>,
    /// Before the backend: it is told where the film was left.
    spots: walk::Spots,
    playing: Option<film::Playing>,
    /// Media keys, and the screen that stays on. From the first film.
    desktop: Option<Desktop>,
    /// Where there is a card about a match in the corner of the screen, from the top.
    alerts: HashSet<usize>,
    /// The channels, once they were asked for, and whether the window shows them.
    live: Option<Entity<Live>>,
    live_on: bool,
    /// What plays, in a window of its own.
    small: Option<pip::Small>,
    /// The film that runs behind the picture.
    preview: preview::Preview,
    /// Pixels of the screen for one of the layout.
    scale: f32,
    /// Width over height of the film, once known.
    aspect: Option<f32>,
    /// The last picture of a film that was left, while the still comes back.
    leaving: Option<(stage::Picture, Instant)>,
    /// The page the film came back over from the corner, while it goes.
    under: Option<corner::Under>,
    flight: Option<film::Flight>,
    /// The poster on its way to the page of its title or back, and the picture each title was opened from.
    hop: Option<hop::Hop>,
    homes: HashMap<usize, walk::Id>,
    /// The picture that the mouse holds down, or has just let go, and how far it sank.
    held: Option<(walk::Id, bool)>,
    sunk: f32,
    next: Option<film::Next>,
    /// The last film and where it was left: the database learns it a little later.
    left: Option<(String, f64)>,
    /// Changes with whoever watches: an answer that was meant for somebody else is dropped.
    viewer: u32,
    /// Films play without mpv: see [`Screen::play_on`].
    #[cfg(test)]
    pretends: Option<film::Pretence>,
    /// The menu of a poster.
    quick: Option<quick::Quick>,
    hover: Option<Task<()>>,
    /// Name of a collection under the pointer.
    hovered: Option<usize>,
    /// Side the next picture comes from.
    side: f32,
    /// When the title of the picture last changed, and the page of the drawer.
    title_in: Entrance,
    page_in: Entrance,
    last_page: Option<Page>,
    /// Whether the picture behind is the one of the home page, and since when.
    ours: (bool, Instant),
    /// The page last open: what the drawer still shows while it closes.
    shown: Page,
    last_input: Instant,
    last_wheel: Instant,
    pointer: Point<Pixels>,
    _subscriptions: Vec<Subscription>,
    _idle: Task<()>,
    _news: Task<()>,
}

struct Drag {
    from: (f32, f32),
    scroll: (f32, f32),
    axis: Option<Axis>,
    last: f32,
    /// Pixels per second, smoothed.
    velocity: f32,
    at: Instant,
}

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    Page,
    Cards,
    /// The page of a title.
    Low,
}

impl Screen {
    pub fn new(
        library: Library,
        backend: Option<(Backend, flume::Receiver<Told>)>,
        settings: Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let home = Home::new(&library, &[], &Default::default());
        let (backend, news) = backend.unzip();
        let news = cx.spawn_in(window, async move |this, cx| {
            let Some(news) = news else { return };
            while let Ok((library, news)) = news.recv_async().await {
                if this.update_in(cx, |this: &mut Self, window, cx| this.hear(library, news, window, cx)).is_err() {
                    break;
                }
            }
        });
        let row = home.row();
        let mut state = State { row, fill: settings.fill, section: settings::SOURCES, ..Default::default() };
        state.focus(0);
        let size = ui::frame::view(window);
        let frame = Frame { w: size.width.into(), h: size.height.into() };
        let motion = Motion::new(&state, frame, ASPECT);
        let (asks, find) = (requests::Page::new(cx), find::Find::new(cx));
        let local = local::Page::new(cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let subscriptions = vec![
            cx.subscribe(&asks.field, |this: &mut Self, _, _: &Changed, cx| this.asks_typed(cx)),
            cx.subscribe(&local.field, |this: &mut Self, _, _: &Changed, cx| this.match_typed(cx)),
            cx.subscribe(&find.field, |this: &mut Self, _, _: &Changed, cx| this.find_typed(cx)),
            // What had the keyboard is gone, a button for one: the arrows still have to work.
            cx.on_focus_lost(window, |this: &mut Self, window, cx| {
                let focus = this.live.as_ref().filter(|_| this.live_on).map(|live| live.focus_handle(cx));
                window.focus(&focus.unwrap_or_else(|| this.focus.clone()), cx);
            }),
            cx.observe_window_bounds(window, |_, _, cx| cx.notify()),
            window.observe_button_layout_changed(|window, _| window.refresh()),
            cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                this.preview.away = (!window.is_window_active()).then(Instant::now);
                // Back from the browser, where something may have been turned on.
                if window.is_window_active() {
                    this.look_for_extras(cx);
                }
                this.aim_preview(cx);
            }),
            cx.observe_window_visibility(window, Self::window_seen),
            cx.on_app_quit(|this, cx| {
                this.end_film(cx);
                async {}
            }),
        ];
        let idle = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let battery = cx.background_executor().spawn(async { preview::on_battery() }).await;
                let alive = this.update(cx, |this: &mut Self, cx| {
                    this.watch_preview(battery, cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        // Closing the window drops the screen before the app quits, and the graphics device with it.
        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            _ = this.update(cx, |this, cx| this.end_film(cx));
            true
        });
        let mut screen = Self {
            library,
            home,
            backend,
            hello: Hello::new(cx),
            setup: setup::Setup::default(),
            sure: None,
            over: None,
            backup: None,
            backup_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            settings,
            settings_page: settings::Page::default(),
            key: key::Key::new(cx),
            offline: false,
            calm: false,
            daylight: false,
            whole: true,
            trouble: None,
            fault: None,
            said: String::new(),
            page: title::Open::default(),
            reading: Task::ready(()),
            state,
            motion,
            picture: Picture::default(),
            asks,
            find,
            together: together::Company::default(),
            local,
            keeps: false,
            lines: HashMap::new(),
            front: front::Front::default(),
            trailer: None,
            trailer_lit: 0.,
            trailer_gone: None,
            early: Vec::new(),
            shelves_told: Vec::new(),
            asked: Asked::default(),
            calendar: calendar::Calendar::default(),
            history: history::History::default(),
            focus,
            drag: None,
            spots: walk::Spots::default(),
            playing: None,
            desktop: None,
            alerts: HashSet::new(),
            live: None,
            live_on: false,
            small: None,
            preview: preview::Preview::default(),
            scale: 1.,
            aspect: None,
            leaving: None,
            under: None,
            flight: None,
            hop: None,
            homes: HashMap::new(),
            held: None,
            sunk: 0.,
            next: None,
            left: None,
            viewer: 0,
            #[cfg(test)]
            pretends: None,
            quick: None,
            hover: None,
            hovered: None,
            side: 0.,
            title_in: Entrance::now(),
            page_in: Entrance::now(),
            last_page: None,
            ours: (true, Instant::now()),
            shown: Page::Home,
            last_input: Instant::now(),
            last_wheel: Instant::now(),
            pointer: Point::default(),
            _subscriptions: subscriptions,
            _idle: idle,
            _news: news,
        };
        if let Some(backend) = &screen.backend {
            backend.ask_pc(Ask::Folders(screen.settings.folders.clone()));
        }
        screen.make_airing(window, cx);
        screen.dress(window, cx);
        screen.changed(cx);
        screen.resume_session(window, cx);
        // The tests ask nothing of the network.
        if !cfg!(test) {
            screen.watch_updates(cx);
            screen.watch_matches(window, cx);
        }
        screen
    }

    /// The app closes: the server is told where the film was left.
    fn end_film(&mut self, cx: &mut Context<Self>) {
        self.together.party = None;
        self.playing = None;
        self.preview.take_engine();
        self.preview.ahead = None;
        self.leaving = None;
        if let Some(live) = &self.live {
            live.update(cx, |live, _| live.close_player());
        }
        if let Some(backend) = &mut self.backend {
            backend.say_goodbye();
        }
        engine::wait_closed(GOODBYE);
    }

    fn hear(&mut self, library: u32, news: News, window: &mut Window, cx: &mut Context<Self>) {
        // The session belongs to the server, not to a library.
        let current = self.backend.as_ref().is_some_and(|b| b.is_current(library));
        if !current && !matches!(news, News::Session) {
            return;
        }
        match news {
            News::Content(content) => self.show(*content, cx),
            News::Online(on) => {
                if on {
                    ui::art::retry(cx);
                    self.read_rooms(cx);
                }
                let back = std::mem::replace(&mut self.offline, !on) && on;
                if back && self.state.open && self.state.page == Page::Requests {
                    self.look_for_requests(Duration::ZERO, cx);
                }
                cx.notify();
            }
            News::Session => self.keep_session(cx),
            News::SignedOut => self.session_ended(Step::Browser, window, cx),
            News::Locked => self.session_ended(Step::Pin, window, cx),
            News::Habits(asked, habits) => self.hear_habits(asked, &habits, cx),
            News::Requests(asked) => {
                self.home.hear_requests(&self.library, &asked);
                self.asked = asked;
                self.follow_opened(cx);
                self.changed(cx);
            }
            News::Kept(kept) => {
                self.library.kept = kept;
                cx.notify();
            }
            News::Files(files) => self.hear_files(files, cx),
            News::Scanning(on) => {
                self.local.scanning = on;
                cx.notify();
            }
            News::Opened(file) => self.play_file(&file, window, cx),
            News::Told(notice) => self.announce(notice, window, cx),
            News::Unopened => {
                self.preview.ahead = None;
                if let Some(step) = self.hello.ended.filter(|_| self.playing.is_none()) {
                    self.greet(step, window, cx);
                }
                self.fail(Fault::new(tr("Cette vidéo ne se lit pas.", "This video cannot be read.")), cx);
            }
            News::Unreadable => self.fail(
                Fault::new(tr("La bibliothèque de ce PC ne s’ouvre pas.", "The library on this PC cannot be opened.")),
                cx,
            ),
        }
    }

    fn session_ended(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        (self.hello.ended, self.offline) = (Some(step), true);
        // The film has its own address: it goes on, and signing in comes after it.
        if self.playing.is_some() && !self.state.mini {
            return cx.notify();
        }
        self.greet(step, window, cx);
    }

    /// The library was read again. What is on screen stays where it is: only its numbers change.
    fn show(&mut self, content: Content, cx: &mut Context<Self>) {
        // Without a server there is no listing to wait for.
        let alone = self.backend.as_ref().is_some_and(|b| b.account.as_ref().is_some_and(|a| a.server.is_none()));
        self.whole = content.whole || alone;
        self.keeps = content.keeps;
        let mut library = content.library;
        library.arrange(&self.settings.libraries);
        cx.set_global(Sections(library.shown.clone()));
        let before = std::mem::replace(&mut self.library, library);
        (self.shelves_told, self.asked) = (content.collections, content.requests);

        let chosen = self.state.collection.and_then(|k| self.home.collections.get(k)).map(|c| c.key.clone());
        self.home = Home::new(&self.library, self.shelves(), &self.asked);
        // Without a title there was nothing to look at.
        if self.setup.ratings.is_none() && !self.library.titles.is_empty() {
            self.look_for_extras(cx);
        }
        let chosen = chosen.and_then(|key| self.home.collections.iter().position(|c| c.key == key));
        self.state.collection = chosen;
        let to = |old: usize| self.library.find(&before.titles.get(old)?.id);
        // At rest on the first poster, it stays on the first: what was watched last comes there.
        let first = self.state.focus == 0 && self.state.view == View::Home && self.state.page != Page::Person;
        let empty = self.state.row.is_empty();
        self.state.renumber(to, self.home.row());
        if first {
            self.state.focus(0);
        }
        self.motion.renumber(to);
        self.picture.renumber(to);
        self.held = None;
        self.hop = self.hop.take().and_then(|hop| hop.renumber(to));
        let homes = self.homes.drain().filter_map(|(title, (group, _))| Some((to(title)?, group)));
        self.homes = homes.map(|(title, group)| (title, (group, title))).collect();
        self.under = None;
        self.follow_opened(cx);
        self.find_again(cx);
        self.refresh_weeks();
        self.refresh_history(cx);
        if matches!(self.state.view, View::Title | View::Play | View::End) && !self.page.sheet.id.is_empty() {
            self.read_again(cx);
        }
        if empty {
            self.state.focus(0);
            self.motion.restart();
            self.title_in = Entrance::now();
        } else {
            let (k, count) = (self.state.focus, self.state.row.len());
            self.state.sx = layout::row_follow(self.state.sx, k, count, self.state.mini, self.motion.frame);
        }
        self.changed(cx);
    }

    /// The collections of the server, unless they are not wanted.
    fn shelves(&self) -> &[library::sync::Collection] {
        if self.settings.server_collections { &self.shelves_told } else { &[] }
    }

    /// The user chose where the libraries go.
    pub(super) fn arrange(&mut self, cx: &mut Context<Self>) {
        self.library.arrange(&self.settings.libraries);
        cx.set_global(Sections(self.library.shown.clone()));
        self.home = Home::new(&self.library, self.shelves(), &self.asked);
        self.state.renumber(Some, self.home.row());
        self.state.collection = None;
        self.changed(cx);
    }

    /// The desktop says what came. A click leads to it.
    fn announce(&self, notice: Notice, window: &mut Window, cx: &mut Context<Self>) {
        let id = notice.series_id.clone();
        let known = id.as_ref().and_then(|id| self.library.on_silo(id)).map(|k| self.library.titles[k].title.clone());
        let Some((title, body)) = data::notice(&notice, known).filter(|_| self.settings.notify) else { return };
        cx.spawn_in(window, async move |this, cx| {
            let clicked =
                cx.background_executor().spawn(async move { desktop::announce(&title, &body, None).await }).await;
            let Some(id) = id.filter(|_| clicked) else { return };
            _ = this.update_in(cx, |this, window, cx| {
                window.activate_window();
                // A film that plays is not left for the page of another.
                if matches!(this.state.view, View::Home | View::Title)
                    && let Some(title) = this.library.on_silo(&id)
                {
                    this.open_title(title, window, cx);
                }
            });
        })
        .detach();
    }

    /// The state changed: everything it decides follows.
    fn changed(&mut self, cx: &mut Context<Self>) {
        let frame = self.motion.frame;
        self.propose_folders(cx);
        self.refresh_person();
        self.refresh_shelf();
        self.state.refresh(&self.library);
        self.refresh_cards();
        self.motion.aim(&self.state, frame, self.aspect());
        let page = self.state.open.then_some(self.state.page);
        if let Some(backend) = &self.backend {
            backend.watch_requests(self.state.view == View::Home && page == Some(Page::Requests));
        }
        if page != self.last_page {
            self.last_page = page;
            self.page_in = Entrance::now();
            self.shown = page.unwrap_or(self.shown);
        }
        self.page.unfolded = self.state.view == View::Title && (self.page.unfolded || self.state.open);
        let current = self.state.current;
        let ours = current == self.state.current;
        if ours != self.ours.0 {
            self.ours = (ours, Instant::now());
        }
        match self.library.titles.get(current) {
            Some(title) => self.picture.show(current, title.backdrop.clone(), self.side),
            None => self.picture.show(usize::MAX, Some(Art::Welcome), 0.),
        }
        self.aim_preview(cx);
        self.prepare_trailer(cx);
        let home = (self.fronted() && self.state.page == Page::Home && !self.live_on) || self.setup.on;
        if let Some(airing) = self.front.airing.clone() {
            airing.update(cx, |airing, cx| airing.show(home, cx));
        }
        cx.notify();
    }

    fn go(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.state.current;
        self.state.go(page);
        if self.state.current != before {
            (self.side, self.title_in) = (0., Entrance::now());
        }
        self.lines.clear();
        self.state.collection = None;
        self.front.shelves.set_offset(gpui::point(px(0.), px(0.)));
        self.front_top();
        self.state.rail_open = false;
        self.clear_filter(window, cx);
        match page {
            Page::Settings => self.open_section(self.state.section, window, cx),
            Page::Requests => self.open_requests(cx),
            _ => {}
        }
        self.changed(cx);
    }

    /// The channels instead of the pages of the library. A film that plays is left: nothing else plays with a channel.
    pub(super) fn open_live(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.playing.is_some() {
            self.close_film(window, cx);
        }
        let Some(live) = self.make_live(window, cx) else { return };
        // There can be only one player, and a channel makes its own.
        self.close_trailer(cx);
        self.drop_preview();
        (self.live_on, self.state.rail_open) = (true, false);
        let settings = self.settings.clone();
        live.update(cx, |live, cx| live.enter(settings, window, cx));
        self.changed(cx);
    }

    /// The channels, which may not be what shows.
    pub(super) fn make_live(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Live>> {
        let (handle, file) = self.backend.as_ref().and_then(|b| Some((b.handle()?, b.channels_file())))?;
        let live = match &self.live {
            Some(live) => live.clone(),
            None => {
                let live = cx.new(|cx| Live::new(handle, file, cx));
                // The settings and the setup show what is in them.
                self._subscriptions.push(cx.observe_in(&live, window, |this, _, window, cx| {
                    this.setup_hears(window, cx);
                    if !this.live_on {
                        cx.notify();
                    }
                }));
                self._subscriptions.push(cx.subscribe_in(&live, window, |this, _, told, window, cx| match told {
                    live::Told::Go(page) => this.leave_live(*page, window, cx),
                    live::Told::Volume(volume) => {
                        let volume = *volume;
                        this.set(|s| s.volume = volume, window, cx);
                    }
                    live::Told::Small(true) => this.open_small(false, window, cx),
                    live::Told::Small(false) => this.drop_small(window, cx),
                    live::Told::Multi(most, kept) => {
                        let (most, kept) = (*most, kept.clone());
                        this.set(|s| (s.multiview, s.multi) = (most, kept), window, cx);
                    }
                    live::Told::Showing(now) => {
                        this.listen_to_desktop(window, cx);
                        if let Some(desktop) = &this.desktop {
                            desktop.show(now.clone());
                        }
                    }
                }));
                self.live = Some(live.clone());
                live
            }
        };
        Some(live)
    }

    fn leave_live(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.live_on = false;
        if let Some(live) = self.live.clone() {
            live.update(cx, |live, cx| live.leave(window, cx));
        }
        window.focus(&self.focus, cx);
        match page {
            Page::Home => {
                self.state.go(Page::Home);
                self.close(window, cx);
            }
            Page::Calendar | Page::History => self.open_dated(page, window, cx),
            _ => self.go(page, window, cx),
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.close_drawer();
        self.clear_filter(window, cx);
        self.changed(cx);
    }

    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.local.matching = None;
        self.asks.field.update(cx, |field, cx| {
            if !field.text().is_empty() {
                field.set_text("", cx);
            }
        });
        window.focus(&self.focus, cx);
    }

    pub(crate) fn open_title(&mut self, title: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.current != title {
            self.side = 0.;
            self.title_in = Entrance::now();
        }
        if !self.titled() && self.state.page != Page::Person {
            self.page.under.clear();
        }
        self.page.under.push((self.spots.at(), self.page.scroll.offset()));
        self.state.open_title(title);
        self.page.scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.spots.leave();
        self.page.entered = Some(Vec::new());
        self.page.aim = None;
        self.read_sheet(cx);
        window.focus(&self.focus, cx);
        self.changed(cx);
    }

    fn back_up(&mut self, cx: &mut Context<Self>) {
        let before = self.state.current;
        let dated = self.state.view == View::Home && self.state.page.is_dated();
        if self.titled() {
            self.hop_back(before, cx);
            // It was seen a moment ago: it is there at once.
            self.page.entered = None;
            let (spot, offset) = self.page.under.pop().unwrap_or_default();
            self.spots.put(spot);
            self.page.scroll.set_offset(offset);
        }
        self.state.back();
        if dated {
            self.motion.sy.jump(self.state.sy);
        }
        match (self.state.view, self.state.page) {
            (View::Title, _) => self.read_sheet(cx),
            (View::Home, Page::Person) => self.read_person(cx),
            _ => {}
        }
        if self.state.current != before {
            self.side = 0.;
            self.title_in = Entrance::now();
        }
        self.changed(cx);
    }

    /// A sign of the user.
    fn wake(&mut self) {
        self.last_input = Instant::now();
    }

    /// What a game controller acts on.
    pub(crate) fn place(&self) -> pad::Place {
        match self.state.view {
            View::Play if self.state.scenes || self.playing.as_ref().is_some_and(|p| p.menu.is_some()) => {
                pad::Place::OverFilm
            }
            View::Play => pad::Place::Film,
            View::End => pad::Place::OverFilm,
            _ => pad::Place::Library { corner: self.state.mini },
        }
    }

    /// The next page of the rail, or the one before.
    pub(crate) fn turn_page(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.wake();
        if !matches!(self.state.view, View::Home | View::Title) {
            return;
        }
        const ORDER: [Page; 7] =
            [Page::Home, Page::Films, Page::Series, Page::Anime, Page::Collections, Page::Requests, Page::Settings];
        let here = if self.state.open { self.state.page } else { Page::Home };
        let pages: Vec<Page> = ORDER.into_iter().filter(|page| Sections::has(*page, cx)).collect();
        let at = pages.iter().position(|page| *page == here).unwrap_or(0);
        let to = if forward { Some(at + 1) } else { at.checked_sub(1) };
        if let Some(page) = to.and_then(|to| pages.get(to)) {
            self.go(*page, window, cx);
        }
    }

    fn page_max(&self) -> f32 {
        let f = self.motion.frame;
        match self.state.page {
            Page::Person => layout::shelf_max(self.state.starring.len(), f),
            _ => 0.,
        }
    }

    /// Whether what ends is a drag: what is under it was not clicked.
    fn dragged(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.axis.is_some())
    }

    /// Whether a click here would do something.
    fn pointed(&self) -> bool {
        let (x, y) = (self.pointer.x.into(), self.pointer.y.into());
        match self.state.view {
            View::Play => {
                let line = self.playing.as_ref().is_some_and(|p| p.line.busy());
                line || self.state.scenes && self.motion.card_at(x, y).is_some()
            }
            _ if self.fronted() => false,
            View::Title | View::End | View::Find | View::Hello => false,
            _ => self.motion.poster_at(x, y).is_some(),
        }
    }

    /// Says what went wrong, for a few seconds.
    fn complain(&mut self, text: &str, cx: &mut Context<Self>) {
        self.complain_with(text, None, cx);
    }

    /// Same for what can be a fault of the app: it can be reported from there.
    fn fail(&mut self, fault: Fault, cx: &mut Context<Self>) {
        self.complain_with(fault.said(), Some(fault), cx);
    }

    /// Same for what the server answered. It is not always a fault.
    fn silo_failed(&mut self, text: &'static str, error: &silo::Error, cx: &mut Context<Self>) {
        self.complain_with(text, Fault::of_silo(text, error), cx);
    }

    fn complain_with(&mut self, text: &str, fault: Option<Fault>, cx: &mut Context<Self>) {
        let time = if fault.is_some() { TROUBLE_TOLD } else { TROUBLE };
        self.fault = fault;
        self.trouble = Some(text.to_owned());
        self.said.replace_range(.., text);
        cx.notify();
        let text = text.to_owned();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            _ = this.update(cx, |this, cx| {
                if this.trouble.as_ref() == Some(&text) {
                    this.trouble = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ---- pointer -------------------------------------------------------------------------

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let at = ui::frame::inside(event.position, window);
        self.wake();
        if self.state.view == View::Find {
            return self.close_find(window, cx);
        }
        window.focus(&self.focus, cx);
        self.hover = None;
        self.fold_company(cx);
        if self.press_line(at, cx) {
            return;
        }
        if self.titled() {
            return;
        }
        self.drag = Some(Drag {
            from: (at.x.into(), at.y.into()),
            scroll: (
                self.motion.tx.get(),
                if self.state.view == View::Title { self.motion.ly.get() } else { self.motion.sy.get() },
            ),
            axis: None,
            last: 0.,
            velocity: 0.,
            at: Instant::now(),
        });
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let at = ui::frame::inside(event.position, window);
        if at == self.pointer {
            return;
        }
        self.pointer = at;
        self.wake();
        if self.spots.leave() {
            cx.notify();
        }
        if self.move_on_line(at, event.dragging(), cx) {
            return;
        }
        if self.drag.is_some() && !event.dragging() {
            // The button was released outside of the window.
            self.release(cx);
        }
        if self.drag.is_some() {
            self.drag_to(at, cx);
        } else {
            self.hover_at(at, cx);
        }
    }

    fn drag_to(&mut self, to: Point<Pixels>, cx: &mut Context<Self>) {
        let f = self.motion.frame;
        let page_max = if self.state.view == View::Title { self.low_max() } else { self.page_max() };
        let s = &mut self.state;
        let Some(drag) = self.drag.as_mut().filter(|_| matches!(s.view, View::Home | View::Title) || s.scenes) else {
            return;
        };
        let (dx, dy) = (f32::from(to.x) - drag.from.0, f32::from(to.y) - drag.from.1);
        let axis = *match &mut drag.axis {
            Some(axis) => axis,
            None if dx.hypot(dy) < SLOP => return,
            axis if s.view == View::Title && dy.abs() > dx.abs() => axis.insert(Axis::Low),
            axis if s.view != View::Home => axis.insert(Axis::Cards),
            axis => axis.insert(Axis::Page),
        };
        let moved = if axis == Axis::Cards { dx } else { dy };
        let dt = drag.at.elapsed().as_secs_f32().max(0.001);
        drag.velocity = 0.6 * drag.velocity + 0.4 * (moved - drag.last) / dt;
        (drag.last, drag.at) = (moved, Instant::now());
        match axis {
            Axis::Cards => {
                s.tx = resist(drag.scroll.0 - dx, layout::cards_max(s.strip, f));
                self.motion.tx.jump(s.tx);
            }
            Axis::Page => {
                let to = drag.scroll.1 - dy;
                // Pulled below its top, the page takes the drawer along.
                s.sy = if to < 0. { 0. } else { resist(to, page_max) };
                self.motion.sy.jump(s.sy);
                self.motion.hold_drawer(-to.min(0.));
            }
            Axis::Low if s.open => {
                s.ly = resist(drag.scroll.1 - dy, page_max);
                self.motion.ly.jump(s.ly);
            }
            Axis::Low => {}
        }
        self.motion.aim(&self.state, f, self.aspect());
        cx.notify();
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.release_line(cx) {
            return;
        }
        let clicked = self.drag.as_ref().is_some_and(|d| d.axis.is_none());
        self.release(cx);
        if clicked {
            self.click(event.click_count, window, cx);
        }
    }

    fn release(&mut self, cx: &mut Context<Self>) {
        let Some(Drag { axis: Some(axis), last, velocity, .. }) = self.drag.take() else { return };
        let f = self.motion.frame;
        let page_max = if self.state.view == View::Title { self.low_max() } else { self.page_max() };
        let s = &mut self.state;
        match axis {
            Axis::Cards => {
                s.tx = (s.tx - velocity * 0.24).clamp(0., layout::cards_max(s.strip, f));
                self.motion.tx.kick(-velocity);
            }
            Axis::Page => {
                let pulled = self.motion.lift.get();
                if pulled > 90. || (pulled > 10. && velocity > 600.) {
                    s.close_drawer();
                } else {
                    s.sy = (s.sy - velocity * 0.26).clamp(0., page_max);
                }
                if pulled > 0. {
                    self.motion.release_drawer(velocity);
                } else {
                    self.motion.sy.kick(-velocity);
                }
            }
            Axis::Low if s.open && s.ly < -40. => return self.unfold(false, cx),
            Axis::Low if s.open => {
                s.ly = (s.ly - velocity * 0.26).clamp(0., page_max);
                self.motion.ly.kick(-velocity);
            }
            Axis::Low if last < -60. => return self.unfold(true, cx),
            Axis::Low => {}
        }
        self.changed(cx);
    }

    /// `count` is 2 for the second click of a double one.
    fn click(&mut self, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (x, y) = (self.pointer.x.into(), self.pointer.y.into());
        let card = self.motion.card_at(x, y);
        match (self.state.view, card) {
            (View::Play, Some(k)) if self.state.scenes => return self.open_card(k, window, cx),
            (View::Play, _) => return self.click_film(y, count, window, cx),
            (View::Title | View::End, _) => return,
            _ => {}
        }
        let Some(title) = self.motion.poster_at(x, y) else { return };
        if self.state.view == View::Home {
            self.open_title(title, window, cx);
        }
    }

    // ---- over a film ---------------------------------------------------------------------

    fn controls_on(&self) -> bool {
        self.state.view == View::Play && !self.state.scenes
    }

    fn press_line(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let b = layout::timeline(self.motion.frame);
        let on = self.controls_on();
        let Some(p) = self.playing.as_mut().filter(|_| on) else { return false };
        let before = p.position();
        let held = p.menu.is_none() && !p.keys && p.line.press(at.x.into(), at.y.into(), b);
        if held {
            p.taken = Some(before);
            let share = p.line.held().unwrap_or(0.);
            let to = f64::from(share) * p.duration();
            self.seek_to(to, true, cx);
        }
        held
    }

    /// Returns whether the pointer is busy with the line of time.
    fn move_on_line(&mut self, at: Point<Pixels>, pressed: bool, cx: &mut Context<Self>) -> bool {
        if self.playing.as_ref().is_some_and(|p| p.line.held().is_some()) && !pressed {
            // The button was released outside of the window.
            self.release_line(cx);
        }
        let b = layout::timeline(self.motion.frame);
        let on = self.controls_on() && self.drag.is_none();
        let Some(p) = self.playing.as_mut().filter(|_| on) else { return false };
        cx.notify();
        let seek = p.line.point(at.x.into(), at.y.into(), b).map(|share| f64::from(share) * p.duration());
        let held = p.line.held().is_some();
        if let Some(to) = seek {
            self.seek_to(to, true, cx);
        }
        held
    }

    fn release_line(&mut self, cx: &mut Context<Self>) -> bool {
        let released = self.playing.as_mut().and_then(|p| Some(f64::from(p.line.release()?) * p.duration()));
        if let Some(to) = released {
            self.seek(to, cx);
        }
        released.is_some()
    }

    fn click_film(&mut self, y: f32, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.scenes {
            if y < self.motion.drawer.get() {
                self.show_scenes(false, cx);
            }
            return;
        }
        self.click_picture(count, window, cx);
    }

    fn wheel_on_film(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        if self.state.scenes && dx.abs() > dy.abs() {
            return self.scroll_cards(dx, cx);
        }
        if dy.abs() > 4. && self.last_wheel.elapsed() > WHEEL_PAUSE {
            self.show_scenes(dy > 0., cx);
        }
        self.last_wheel = Instant::now();
    }

    /// Returns whether the key means something.
    fn film_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (end, scenes) = (self.state.view == View::End, self.state.scenes);
        if !scenes && !end && self.menu_key(key, window, cx) {
            return true;
        }
        match key {
            "escape" if scenes => self.show_scenes(false, cx),
            "escape" if self.playing.as_ref().is_some_and(|p| p.keys) => self.toggle_keys(cx),
            "escape" if !end && self.leave_panel(cx) => {}
            "escape" => self.leave_film(window, cx),
            "enter" if end => self.play_next(window, cx),
            _ if end => return false,
            "enter" if scenes => match self.state.hot_card {
                Some(k) => self.open_card(k, window, cx),
                None => return false,
            },
            "right" | "left" if scenes => self.walk_cards(key == "right", cx),
            "space" => self.toggle_play(window, cx),
            "f" => self.toggle_full(window, cx),
            "r" => self.shrink_film(window, cx),
            "v" => self.open_small(false, window, cx),
            // The rest is about the film alone.
            _ if scenes => return false,
            "right" => self.jump_said(film::JUMP, cx),
            "left" => self.jump_said(-film::JUMP, cx),
            "down" | "up" => self.show_scenes(key == "down", cx),
            "," | "." => self.step_image(key == ".", window, cx),
            "pageup" | "pagedown" => self.step_chapter(key == "pagedown", cx),
            "p" | "n" => self.go_episode(key == "n", window, cx),
            "+" | "=" | "add" | "-" | "subtract" => self.turn_volume(!matches!(key, "-" | "subtract"), window, cx),
            "m" => self.mute_said(cx),
            "<" | "[" | ">" | "]" => self.speed_said(matches!(key, ">" | "]"), cx),
            "g" | "h" => self.delay_said(key == "h", cx),
            "x" => self.keep_image(cx),
            "c" => self.toggle_menu(Panel::Tracks, cx),
            "s" => self.toggle_menu(Panel::Root, cx),
            "q" => self.toggle_menu(Panel::Quality, cx),
            "i" => self.toggle_menu(Panel::Facts, cx),
            "?" => self.toggle_keys(cx),
            "t" => self.show_company(window, cx),
            _ => return false,
        }
        true
    }

    fn aspect(&self) -> f32 {
        // Stretched, a film has the shape of the window.
        if self.settings.stretch && self.playing.is_some() {
            return self.motion.frame.w / self.motion.frame.h.max(1.);
        }
        self.aspect.unwrap_or(ASPECT)
    }

    fn hover_at(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.state.scenes {
            let under = self.motion.card_at(at.x.into(), at.y.into());
            if under != self.state.hot_card {
                self.state.hot_card = under;
                self.changed(cx);
            }
            return;
        }
        if self.state.view != View::Home {
            return;
        }
        let under = self.motion.poster_at(at.x.into(), at.y.into());
        if under != self.state.hot {
            self.state.hot = under;
            self.changed(cx);
        }
    }

    fn wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.wake();
        if !matches!(self.state.view, View::Home | View::Title | View::Play) || self.drag.is_some() {
            return;
        }
        let delta = event.delta.pixel_delta(px(40.));
        let (dx, dy) = (-f32::from(delta.x), -f32::from(delta.y));
        if self.state.view == View::Play {
            return self.wheel_on_film(dx, dy, cx);
        }
        // Those pages scroll by themselves.
        if self.state.view == View::Title || self.fronted() {
            return;
        }
        let rested = self.last_wheel.elapsed();
        {
            if self.state.sy <= 0. && dy < 0. {
                // Only a new gesture closes it, not the end of the one that reached the top.
                if rested > WHEEL_PAUSE / 2 {
                    self.close(window, cx);
                }
                self.last_wheel = Instant::now();
                return;
            }
            self.last_wheel = Instant::now();
            self.state.sy = (self.state.sy + dy).clamp(0., self.page_max());
            self.state.hot = None;
            self.changed(cx);
        }
    }

    // ---- keyboard ------------------------------------------------------------------------

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.wake();
        let stroke = &event.keystroke;
        if self.backup_key(event, window, cx) {
            return;
        }
        if self.setup.on {
            return self.setup_key(event, window, cx);
        }
        if self.sources_key(event, window, cx) {
            return;
        }
        if self.quick_key(&stroke.key, window, cx) || self.company_key(event, window, cx) {
            return cx.stop_propagation();
        }
        if stroke.modifiers.control && stroke.key == "k" {
            match self.state.view {
                View::Find => self.close_find(window, cx),
                _ => self.open_find("", window, cx),
            }
            return cx.stop_propagation();
        }
        if stroke.modifiers.control && self.state.mini && matches!(stroke.key.as_str(), "r" | "space") {
            match stroke.key.as_str() {
                "r" => self.grow_film(window, cx),
                _ => self.toggle_play(window, cx),
            }
            return cx.stop_propagation();
        }
        if stroke.modifiers.control && matches!(stroke.key.as_str(), "pageup" | "pagedown") {
            self.turn_page(stroke.key == "pagedown", window, cx);
            return cx.stop_propagation();
        }
        if stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform {
            return;
        }
        if stroke.key == "tab" && !matches!(self.state.view, View::Hello | View::Find) {
            match stroke.modifiers.shift {
                true => window.focus_prev(cx),
                false => window.focus_next(cx),
            }
            return cx.stop_propagation();
        }
        let typing = [&self.asks.field, &self.local.field, &self.key.field]
            .into_iter()
            .any(|field| field.focus_handle(cx).is_focused(window));
        let (view, open) = (self.state.view, self.state.open);
        // The arrows and Escape are not for the button that has the keyboard: it gives it back.
        let leaves = matches!(stroke.key.as_str(), "left" | "right" | "up" | "down" | "escape");
        if leaves && !typing && !matches!(view, View::Hello | View::Find) {
            window.focus(&self.focus, cx);
        }
        match (view, stroke.key.as_str()) {
            (View::Hello, "enter") => self.hello_enter(window, cx),
            (View::Hello, "escape") => self.hello_back(window, cx),
            (View::Hello, "up" | "down") => self.hello_walk(stroke.key == "down", cx),
            (View::Hello, "tab") => self.hello_tab(window, cx),
            (View::Find, key) => {
                if !self.find_key(key, window, cx) {
                    return;
                }
            }
            // A button that has the keyboard answers by itself.
            (_, "enter" | "space") if !typing && !self.focus.is_focused(window) => return,
            (View::Title, key) if self.page_key(key, window, cx) => {}
            (View::Play | View::End, _) => {
                if !self.film_key(&stroke.key, window, cx) {
                    return;
                }
            }
            (View::Home, "escape") if open && (self.state.page == Page::Person || self.state.page.is_dated()) => {
                self.back_up(cx);
            }
            (View::Home, "escape") if open && self.state.page == Page::Requests && self.leave_request(window, cx) => {}
            (View::Home, "escape") if open && self.local.matching.is_some() => self.leave_match(window, cx),
            (View::Home, "enter") if typing && self.local.matching.is_some() => self.take_match(0, window, cx),
            (View::Home, "escape" | "enter") if self.typing_key(window, cx) => match stroke.key.as_str() {
                "enter" => self.take_key(window, cx),
                _ => window.focus(&self.focus, cx),
            },
            (View::Home, "escape") if !self.fronted() => self.close(window, cx),
            (View::Home, "enter" | "down") if typing && self.state.page == Page::Requests => {
                window.focus(&self.focus, cx);
                self.walk_home("down", window, cx);
                cx.notify();
            }
            _ if typing => return,
            (View::Home, key) if self.fronted() && self.front_key(key, window, cx) => {}
            (View::Home | View::Title, "menu") => self.quick_from_keys(window, cx),
            (View::Home, key @ ("right" | "left" | "down" | "up" | "enter"))
                if self.walks() && self.walk_page(key, window, cx) => {}
            (View::Home, "down") => self.scroll_by(200., cx),
            (View::Home, "up") if open && self.state.sy > 0. => self.scroll_by(-200., cx),
            (View::Home, "up") if open => self.close(window, cx),
            (View::Home | View::Title, _) => {
                let letter = stroke.key_char.as_ref();
                let Some(letter) = letter.filter(|c| !c.is_empty() && c.chars().all(char::is_alphanumeric)) else {
                    return;
                };
                let field = match self.state.page {
                    _ if view == View::Title || !open => None,
                    Page::Requests => Some(&self.asks.field),
                    _ => None,
                };
                match field.cloned() {
                    Some(field) => {
                        field.update(cx, |field, cx| field.set_text(letter.clone(), cx));
                        window.focus(&field.focus_handle(cx), cx);
                    }
                    None => self.open_find(letter, window, cx),
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn scroll_by(&mut self, by: f32, cx: &mut Context<Self>) {
        self.state.sy = (self.state.sy + by).clamp(0., self.page_max());
        self.changed(cx);
    }
}

impl Screen {
    /// What hears the mouse and the keyboard, on every page.
    fn root(&self, _: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        div()
            .id("root")
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(theme(cx).bg)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.right_click(ui::frame::inside(event.position, window), window, cx);
                }),
            )
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            // Wherever it is let go.
            .capture_any_mouse_up(cx.listener(|this, _, _, cx| this.let_go(cx)))
            .on_scroll(cx.listener(Self::wheel))
            .on_drop(cx.listener(|this, files: &gpui::ExternalPaths, window, cx| {
                this.open_paths(files.paths(), window, cx);
            }))
    }
}

/// Until a film says otherwise.
const ASPECT: f32 = 2.39;

impl Focusable for Screen {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Screen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.page(window, cx);
        titlebar::around(page, window, cx)
    }
}

impl Screen {
    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let started = Instant::now();
        ui::anim::start_frame(cx);
        if let Some(live) = self.live.clone().filter(|_| self.live_on) {
            return live.into_any_element();
        }
        if self.setup.on {
            return self.setup_page(window, cx);
        }
        let now = ui::anim::now(cx);
        let hopping = self.step_hop(now);
        self.spots.start_frame();
        self.step_held(window, cx);
        let reduced = cx.reduce_motion();
        let size = ui::frame::view(window);
        let frame = Frame { w: size.width.into(), h: size.height.into() };
        self.scale = window.scale_factor();
        if self.motion.density != self.scale {
            self.motion.density = self.scale;
            self.changed(cx);
        }
        if frame != self.motion.frame {
            self.motion.aim(&self.state, frame, self.aspect());
            self.changed(cx);
        }
        if self.page.play && self.state.view == View::Title {
            if self.what(self.state.current).is_some() {
                self.watch(window, cx);
            } else if !self.unread() {
                self.page.play = false;
            }
        }
        let moving = self.motion.step(&self.state, now, reduced) | self.picture.step(reduced, window, cx);
        let moving = moving | self.step_film(reduced, cx) | self.preview.fading() | hopping;
        let moving = moving | (!reduced && ui::anim::since(self.ours.1) < film::FADE);
        let still = self.title_in.done(600) && self.page_in.done(1300);
        let entering = !reduced && !still;
        if moving || entering {
            window.request_animation_frame();
        }
        if self.under().is_none() {
            self.under = None;
        }
        if self.fronted() || self.titled() {
            let page = self.front_page(window, cx);
            let hop = self.hopping(window, cx);
            let root = self
                .root(window, cx)
                .child(page)
                .children(hop)
                .children(self.trailer_panel(window, cx))
                .children(self.corner(cx))
                .children(self.company_panel(window, cx))
                .children(self.quick_menu(window, cx))
                .children(self.find_panel(window, cx))
                .children(self.sources_panel(window, cx))
                .children(self.backup_panel(window, cx))
                .children(self.notice(window, cx))
                .children(self.hello_panel(window, cx))
                .children(meter::probe(started, !self.library.titles.is_empty(), moving || entering));
            // The pictures are asked for by the last element of the page.
            ui::line::start_frame(cx);
            return root.into_any_element();
        }
        let black = self.motion.black.alpha();
        let film = self.playing.as_ref().filter(|_| !self.state.mini).and_then(|p| p.picture());
        // The film of the home page goes with its picture.
        let (ours, turned) = self.ours;
        let part =
            if reduced { 1. } else { (ui::anim::since(turned).as_secs_f32() / film::FADE.as_secs_f32()).min(1.) };
        let part = if ours { part } else { 1. - part };
        let run = || self.preview.picture().map(|(picture, opacity)| (picture, opacity * part));
        let film = film.or_else(|| run().filter(|(_, opacity)| *opacity > 0.));
        // Under a film that comes in, the last picture stays whole. Over a still, it goes.
        let last = self.leaving.as_ref().map(|(picture, since)| {
            let gone = (ui::anim::since(*since).as_secs_f32() / film::FADE.as_secs_f32()).min(1.);
            (picture.clone(), if film.is_some() { 1. } else { 1. - gone })
        });
        let films: Vec<_> = last.into_iter().chain(film).collect();
        let pointing = self.drag.is_none() && self.pointed();
        let picture = self.picture.render(self.motion.picture(), films, reduced, window, cx).into_any_element();
        // The film that comes back from the corner was over the page, and stays there until it covers it.
        let (picture, over) = if self.under.is_some() { (None, Some(picture)) } else { (Some(picture), None) };
        let root = self
            .root(window, cx)
            .when(pointing, |d| d.cursor(CursorStyle::PointingHand))
            .children(self.under_still(window, cx))
            .children((black > 0.01).then(|| div().absolute().inset_0().bg(gpui::black()).opacity(black)))
            .children(picture)
            .child(picture::shade(self.motion.shade.alpha(), layout::shaded(self.motion.frame)))
            .children(self.motion.head_shade().map(|dark| div().absolute().inset_0().bg(gpui::black()).opacity(dark)))
            .child(self.title_block(window, cx))
            .children(self.open_actions(cx))
            .child(self.drawer(window, cx))
            .child(self.posters(window, cx))
            .children(self.cards(window, cx))
            .children(self.flying_card(window, cx))
            .children(over)
            .children(self.next_block(cx))
            .children(self.player_controls(window, cx))
            .child(self.rail(cx))
            .children(self.back(cx))
            .children(self.corner(cx))
            .children(self.company_panel(window, cx))
            .children(self.quick_menu(window, cx))
            .children(self.find_panel(window, cx))
            .children(self.notice(window, cx))
            .children(self.hello_panel(window, cx))
            .children(meter::probe(started, !self.library.titles.is_empty(), moving || entering));
        self.expect_titles(window, cx);
        ui::art::end_frame(window, cx);
        ui::line::start_frame(cx);
        root.into_any_element()
    }
}
