//! Live TV: the channels of the playlists, what is on, and the one that plays. The first page of the new design.
//!
//! It has its own database and needs no server. The window around it is the one of [`crate::screen::Screen`], which
//! shows this instead of its own pages while it is open.

mod add;
pub mod airing;
mod choose;
pub mod fixtures;
mod games;
mod guide;
mod hide;
mod list;
pub mod look;
pub mod manage;
mod multi;
mod order;
mod teams;
mod watch;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use feeds::store::{Hidden, Order};
use feeds::{Origin, Refreshed, Store};
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, EventEmitter, FocusHandle, Focusable, Font, FontWeight, KeyDownEvent, Render,
    ScrollStrategy, SharedString, Subscription, Task, UniformListScrollHandle, Window, div, px, uniform_list,
};
use jiff::{SignedDuration, Timestamp};
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tv::guide::Window as Hours;
use ui::anim::{use_opening, use_spring};
use ui::input::Changed;
use ui::spring::Tune;
use ui::theme::{Type, mix};
use ui::tooltip::Tip;
use ui::{TextField, icon, night};

use crate::desktop::{Now, Remote};
use crate::engine::Engine;
use crate::heap;
use crate::menu::{self, To};
use crate::report::{self, Fault};
use crate::settings::{Kept, Settings};
use crate::state::Page;
pub use choose::MANY;
use list::{List, Of, On, thousands};
use look::{Last, line, logo, popping, press, search, square};

/// Playlists and guides are read again after this long.
const FRESH: SignedDuration = SignedDuration::from_hours(12);
/// A refresh that nobody asked for and that failed is tried again after this long, then twice that…
const RETRY: SignedDuration = SignedDuration::from_mins(5);
/// …and no less often than this.
const LAST_RETRY: SignedDuration = SignedDuration::from_hours(2);
/// What is on is looked at again this often.
const LOOK: Duration = Duration::from_secs(30);
const BEAT: Duration = Duration::from_millis(500);
/// The player is closed this long after the last channel.
const REST: Duration = Duration::from_secs(60);

const MENU: f32 = menu::NARROW;
const GROUPS: f32 = 228.;
const EDGE: f32 = 24.;
const GAP: f32 = 12.;
/// Under this width, the bar over the channels has no room for the names of the views.
const NAMED: f32 = 820.;
/// Narrower than this, one channel less in a line.
const CARD: f32 = 240.;
const CARD_H: f32 = 158.;
const LOGO_H: f32 = 86.;
/// A row of the groups.
const GROUP_H: f32 = 48.;

/// What the window has to do.
pub enum Told {
    /// Another page was asked for.
    Go(Page),
    Volume(u8),
    /// How many channels may play at once, and those of the multiview.
    Multi(u8, Kept),
    /// For the media keys, and for the screen that stays on.
    Showing(Option<Now>),
    /// The channel goes to a small window of its own, or comes back from it.
    Small(bool),
}

/// When the playlists and the guides have to be read again. By the clock of the PC: it goes on while the PC sleeps.
#[derive(Default)]
struct Due {
    /// When the first of them is too old. None while there are none.
    at: Option<Timestamp>,
    failures: u32,
    /// Not before this, after a failure.
    rest: Option<Timestamp>,
}

impl Due {
    fn is_now(&self, now: Timestamp) -> bool {
        self.at.is_some_and(|at| now >= at) && self.rest.is_none_or(|rest| now >= rest)
    }

    fn done(&mut self, well: bool, now: Timestamp) {
        if well {
            (self.failures, self.rest) = (0, None);
        } else {
            let wait = (0..self.failures.min(8)).fold(RETRY, |wait, _| wait + wait).min(LAST_RETRY);
            (self.failures, self.rest) = (self.failures + 1, Some(now + wait));
        }
    }
}

struct Playlist {
    id: i64,
    name: SharedString,
    origin: Origin,
    /// Another playlist can have the same.
    guide: Option<i64>,
    /// It waits for its login, or for its file.
    lost: bool,
}

pub struct Live {
    focus: FocusHandle,
    handle: Handle,
    file: PathBuf,
    settings: Settings,
    /// It is what the window shows.
    open: bool,
    playlists: Vec<Playlist>,
    guides: Vec<manage::Guide>,
    playlist: Option<i64>,
    list: Arc<List>,
    on: Arc<On>,
    /// The database was read, once at least.
    ready: bool,
    group: Of,
    /// The channels with a star.
    stars: HashSet<usize>,
    /// What is hidden of each playlist that was read. What the database has is older, or the same.
    hidden: HashMap<i64, Hidden>,
    away: hide::Away,
    /// The order given to the lists of each playlist that was read, like `hidden`.
    orders: HashMap<i64, Order>,
    lineup: order::Lineup,
    dragging: Option<order::Dragging>,
    /// What was hidden before each change, or the order, to take it back.
    past: Vec<(i64, hide::Before)>,
    picker: choose::Picker,
    /// A playlist that was just added: with many channels, one starts by choosing.
    greet: Option<i64>,
    saving: Option<JoinHandle<()>>,
    guide: guide::Guide,
    /// A channel that was asked for before its playlist was read.
    wanted: Option<(i64, SharedString)>,
    shown: Vec<usize>,
    groups: Vec<usize>,
    query: Entity<TextField>,
    filter: Entity<TextField>,
    hot: Option<usize>,
    columns: usize,
    scroll: UniformListScrollHandle,
    /// Of the groups.
    side: UniformListScrollHandle,
    /// The list of playlists is open.
    menu: bool,
    /// The matches are shown instead of the channels.
    sport_on: bool,
    sport: fixtures::Fixtures,
    form: Option<add::Form>,
    due: Due,
    /// The channels changed while something was dragged or chosen: they are read again after it.
    unread: bool,
    /// What runs for a while.
    doing: Option<SharedString>,
    trouble: Option<Trouble>,
    watch: Option<watch::Watch>,
    /// The channel plays in a window of its own.
    small: bool,
    multi: multi::Multi,
    engine: Option<Engine>,
    starting: bool,
    listening: Vec<Task<()>>,
    mute: bool,
    idle: Instant,
    looked: Instant,
    _beat: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Told> for Live {}

/// An error of the crate below, for people.
fn sentence(error: &feeds::Error) -> SharedString {
    let text = error.to_string();
    let mut letters = text.chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    format!("{first}{}.", letters.as_str()).into()
}

/// What went wrong, and its report when it can be a fault of the app.
#[derive(Clone)]
pub struct Trouble {
    pub text: SharedString,
    pub fault: Option<Fault>,
}

impl Trouble {
    /// `lead` says what was not done, for people and for the report.
    fn of(lead: &'static str, error: &feeds::Error) -> Self {
        Self { text: format!("{lead} {}", sentence(error)).into(), fault: Fault::of_feed(lead, error) }
    }

    /// Same where the page tells what was not done. The report has to say it.
    fn plain(lead: &'static str, error: &feeds::Error) -> Self {
        Self { text: sentence(error), fault: Fault::of_feed(lead, error) }
    }

    /// On one line, with a way to report it.
    fn line(self, id: &'static str) -> gpui::Div {
        div()
            .min_w_0()
            .flex()
            .gap(px(10.))
            .child(div().min_w_0().truncate().text_color(night::warning()).child(self.text))
            .children(self.fault.map(|fault| report::link(id, fault)))
    }
}

/// The programmes to keep: enough for a guide of the week, and for what has just been on.
fn week() -> Hours {
    let now = Timestamp::now();
    Hours { from: now - SignedDuration::from_hours(24), to: now + SignedDuration::from_hours(24 * 7) }
}

/// Brings a playlist, and the guide that goes with it. Nothing of a playlist that cannot be read is kept.
async fn bring(file: PathBuf, wanted: add::Wanted) -> feeds::Result<(i64, Option<i64>)> {
    let client = feeds::fetch::client()?;
    let id = Store::open(&file)?.add(&wanted.name, &wanted.list)?;
    let guides = match feeds::refresh(&client, &file, id, week()).await {
        Ok(Refreshed::Channels { guides, .. }) => guides,
        Ok(_) => Vec::new(),
        Err(error) => {
            Store::open(&file)?.remove(id)?;
            return Err(error);
        }
    };
    let named = guides.into_iter().next().map(|guide| Origin::Guide(feeds::Place::Web(guide)));
    let guide = wanted.guide.or(named);
    Ok((id, Store::open(&file)?.use_guide(id, &wanted.name, guide.as_ref())?))
}

/// Reads again what is older than [`FRESH`], or everything. Answers with the first thing that went wrong.
async fn renew(file: PathBuf, all: bool) -> feeds::Result<()> {
    let client = feeds::fetch::client()?;
    let now = Timestamp::now();
    let mut wrong = None;
    for source in Store::open(&file)?.sources()? {
        if source.is_lost() {
            continue;
        }
        let old = source.refreshed.is_none_or(|at| now.duration_since(at) >= FRESH);
        if !all && !old {
            continue;
        }
        match feeds::refresh(&client, &file, source.id, week()).await {
            // It was changed or removed meanwhile, and that counts.
            Ok(_) | Err(feeds::Error::Gone) => {}
            Err(error) => {
                log::warn!("a playlist or a guide is not up to date: {error}");
                wrong.get_or_insert(error);
            }
        }
    }
    wrong.map_or(Ok(()), Err)
}

struct Read {
    playlists: Vec<Playlist>,
    guides: Vec<manage::Guide>,
    playlist: Option<i64>,
    list: List,
    stars: HashSet<usize>,
    hidden: Hidden,
    order: Order,
    on: On,
    due: Option<Timestamp>,
}

fn read(file: &std::path::Path, wanted: Option<i64>) -> feeds::Result<Read> {
    let store = Store::open(file)?;
    let sources = store.sources()?;
    let now = Timestamp::now();
    let due = |s: &feeds::store::Source| s.refreshed.map_or(Timestamp::UNIX_EPOCH, |at| at + FRESH);
    let due = sources.iter().filter(|s| !s.is_lost()).map(due).min();
    let (guides, lists): (Vec<_>, Vec<_>) = sources.into_iter().partition(|s| matches!(s.origin, Origin::Guide(_)));
    let guides =
        guides.into_iter().map(|s| manage::Guide { id: s.id, name: s.name.into(), origin: s.origin }).collect();
    let playlists: Vec<_> = lists
        .into_iter()
        .map(|s| {
            let guide = store.guide_of(s.id)?.flatten();
            Ok(Playlist { id: s.id, lost: s.is_lost(), name: s.name.into(), origin: s.origin, guide })
        })
        .collect::<feeds::Result<_>>()?;
    let known = wanted.filter(|id| playlists.iter().any(|p| p.id == *id));
    let playlist = known.or(playlists.first().map(|p| p.id));
    let list = playlist.map(|id| List::read(&store, id)).transpose()?.unwrap_or_default();
    let on = list::on_at(&store, &list, now)?;
    let stars = playlist.map(|id| store.favourites(id)).transpose()?.unwrap_or_default();
    let stars = list.starred(&stars);
    let hidden = playlist.map(|id| store.hidden(id)).transpose()?.unwrap_or_default();
    let order = playlist.map(|id| store.order(id)).transpose()?.unwrap_or_default();
    Ok(Read { playlists, guides, playlist, list, stars, hidden, order, on, due })
}

impl Live {
    pub fn new(handle: Handle, file: PathBuf, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| TextField::new("Search channels and programmes", cx));
        let filter = cx.new(|cx| TextField::new("Filter groups", cx));
        let find = cx.new(|cx| TextField::new("Search categories and channels", cx));
        let subscriptions = vec![
            cx.subscribe(&query, |this: &mut Self, _, _: &Changed, cx| {
                this.hot = None;
                this.multi_searched(cx);
                this.pick(cx);
                this.to_top();
            }),
            cx.subscribe(&filter, |this: &mut Self, _, _: &Changed, cx| this.pick(cx)),
            cx.subscribe(&find, |this: &mut Self, _, _: &Changed, cx| this.arrange(cx)),
        ];
        let beat = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BEAT).await;
                if this.update(cx, |this: &mut Self, cx| this.beat(cx)).is_err() {
                    break;
                }
            }
        });
        // Beside the channels, but on its own: it holds nothing secret.
        let matches = file.with_file_name("matches.db");
        let mut live = Self {
            focus: cx.focus_handle(),
            handle,
            file,
            settings: Settings::default(),
            open: false,
            playlists: Vec::new(),
            guides: Vec::new(),
            playlist: None,
            list: Arc::default(),
            on: Arc::default(),
            ready: false,
            group: Of::All,
            stars: HashSet::new(),
            hidden: HashMap::new(),
            away: hide::Away::default(),
            orders: HashMap::new(),
            lineup: order::Lineup::default(),
            dragging: None,
            past: Vec::new(),
            picker: choose::Picker::new(find),
            greet: None,
            saving: None,
            guide: guide::Guide::default(),
            wanted: None,
            shown: Vec::new(),
            groups: Vec::new(),
            query,
            filter,
            hot: None,
            columns: 1,
            scroll: UniformListScrollHandle::new(),
            side: UniformListScrollHandle::new(),
            menu: false,
            sport_on: false,
            sport: fixtures::Fixtures::new(matches),
            form: None,
            due: Due::default(),
            unread: false,
            doing: None,
            trouble: None,
            watch: None,
            small: false,
            multi: multi::Multi::default(),
            engine: None,
            starting: false,
            listening: Vec::new(),
            mute: false,
            idle: Instant::now(),
            looked: Instant::now(),
            _beat: beat,
            _subscriptions: subscriptions,
        };
        live.read(true, cx);
        live
    }

    /// The window shows this page.
    pub fn enter(&mut self, settings: Settings, window: &mut Window, cx: &mut Context<Self>) {
        // Others than those that were left: a backup was restored.
        if settings.multi != self.settings.multi {
            self.multi = multi::Multi::default();
        }
        (self.open, self.settings, self.sport_on) = (true, settings, false);
        self.picker.open = false;
        window.focus(&self.focus, cx);
        self.look(cx);
        cx.notify();
    }

    /// And no longer does: nothing plays behind the other pages. The player goes too: there can be only one, and a film
    /// that is asked for next would not start while this one rests.
    pub fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        self.drag_nothing(cx);
        // A channel in its own window does not need the page.
        if self.small {
            return;
        }
        self.stop_watching(window, cx);
        self.full_multi(false, window, cx);
        self.leave_multi(cx);
        self.close_player();
    }

    /// The app closes, or a film needs the only player.
    pub fn close_player(&mut self) {
        self.watch = None;
        self.multi.close();
        self.listening.clear();
        self.engine = None;
    }

    pub fn remote(&mut self, remote: Remote, window: &mut Window, cx: &mut Context<Self>) {
        if self.multi.on {
            return self.multi_remote(remote, window, cx);
        }
        match remote {
            Remote::PlayPause | Remote::Play | Remote::Pause => self.pause_or_go_on(cx),
            Remote::Stop => self.stop_watching(window, cx),
            Remote::Next => self.zap(true, window, cx),
            Remote::SeekBy(_) | Remote::SeekTo(_) => {}
        }
    }

    fn beat(&mut self, cx: &mut Context<Self>) {
        if self.watch.is_none() && self.engine.is_some() && self.idle.elapsed() >= REST {
            self.close_player();
        }
        if self.unread && !self.is_handled() {
            self.read(false, cx);
        }
        if self.due.is_now(Timestamp::now()) {
            self.renew(false, false, cx);
        }
        if !self.open && !self.small {
            return;
        }
        if self.looked.elapsed() >= LOOK {
            self.look(cx);
        }
        if self.open {
            self.sport_beat(cx);
        }
        self.follow_watch(cx);
    }

    // ---- the database --------------------------------------------------------------------

    /// Runs `work` away from the window.
    fn run<T: Send + 'static, F: Future<Output = feeds::Result<T>> + Send + 'static>(
        &self,
        work: F,
    ) -> impl Future<Output = feeds::Result<T>> + use<T, F> {
        let task = self.handle.spawn(work);
        async move { task.await.map_err(|e| feeds::Error::Io(std::io::Error::other(e)))? }
    }

    fn run_blocking<T: Send + 'static, F: FnOnce() -> feeds::Result<T> + Send + 'static>(
        &self,
        work: F,
    ) -> impl Future<Output = feeds::Result<T>> + use<T, F> {
        let task = self.handle.spawn_blocking(work);
        async move { task.await.map_err(|e| feeds::Error::Io(std::io::Error::other(e)))? }
    }

    /// Reads the channels again. `renews` also brings what is out of date.
    fn read(&mut self, renews: bool, cx: &mut Context<Self>) {
        self.unread = false;
        let (file, wanted) = (self.file.clone(), self.playlist);
        let work = self.run_blocking(move || {
            let read = read(&file, wanted);
            heap::give_back();
            read
        });
        cx.spawn(async move |this, cx| {
            let read = work.await;
            _ = this.update(cx, |this, cx| {
                this.ready = true;
                match read {
                    Ok(read) => {
                        this.show(read, cx);
                        if renews && this.due.is_now(Timestamp::now()) {
                            this.renew(false, true, cx);
                        }
                    }
                    Err(error) => {
                        log::error!("channels: {error}");
                        this.trouble = Some(Trouble::plain("The channels could not be read.", &error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Plays a channel of a playlist, by its name.
    pub fn play(&mut self, playlist: i64, name: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        (self.form, self.menu, self.group) = (None, false, Of::All);
        self.query.update(cx, |field, cx| field.set_text("", cx));
        self.wanted = Some((playlist, name));
        match self.playlist == Some(playlist) {
            true if self.ready => self.play_wanted(window, cx),
            _ => {
                (self.playlist, self.ready) = (Some(playlist), false);
                self.read(false, cx);
                // It plays once its playlist is read: see `render`.
            }
        }
    }

    fn play_wanted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, name)) = self.wanted.take_if(|(playlist, _)| self.playlist == Some(*playlist)) else { return };
        if let Some(channel) = self.list.channels.iter().position(|c| c.name == name) {
            self.watch(channel, window, cx);
        }
    }

    fn show(&mut self, read: Read, cx: &mut Context<Self>) {
        let Read { playlists, guides, playlist, list, stars, hidden, order, on, due } = read;
        self.due.at = due;
        // The numbers of the channels change with the playlist: what is on screen is found again by its name.
        if let Of::Group(group) = self.group {
            let old = self.list.groups.get(group);
            let same = old.and_then(|old| list.groups.iter().position(|g| g.name == old.name));
            self.group = same.map_or(Of::All, Of::Group);
        }
        if let Some(watch) = &mut self.watch {
            watch.held.follow(playlist, &list);
        }
        self.multi.follow(playlist, &list);
        (self.playlists, self.playlist, self.list, self.on) = (playlists, playlist, Arc::new(list), Arc::new(on));
        (self.hot, self.looked, self.stars, self.guides) = (None, Instant::now(), stars, guides);
        if let Some(id) = playlist {
            self.hidden.entry(id).or_insert(hidden);
            self.orders.entry(id).or_insert(order);
            self.meet_groups(id, cx);
        }
        self.dragging = None;
        self.line_up();
        self.picker.forget(&self.list);
        self.sort_out(cx);
        self.guide.forget();
        self.search_again(cx);
        self.pick(cx);
        let names = self.named();
        let forgotten = self.multi.forget_others(&names);
        if self.multi.seat_waiting(&names, self.playlist, &self.list) {
            self.multi.settle();
            self.start_seats(cx);
        }
        if forgotten {
            self.keep_multi(cx);
        }
        if self.list.channels.is_empty() {
            self.leave_multi(cx);
        }
    }

    /// Reads what is on now.
    fn look(&mut self, cx: &mut Context<Self>) {
        self.looked = Instant::now();
        let (file, list) = (self.file.clone(), self.list.clone());
        let of = list.clone();
        let work = self.run_blocking(move || list::on_at(&Store::open(&file)?, &list, Timestamp::now()));
        cx.spawn(async move |this, cx| {
            let on = work.await;
            _ = this.update(cx, |this, cx| match on {
                // Another list came meanwhile, with what is on.
                Ok(_) if !Arc::ptr_eq(&this.list, &of) => {}
                Ok(on) => {
                    this.on = Arc::new(on);
                    // What was found by its programme changes with it.
                    if !this.query.read(cx).text().is_empty() {
                        this.pick(cx);
                    }
                    cx.notify();
                }
                Err(error) => log::warn!("what is on cannot be read: {error}"),
            });
        })
        .detach();
    }

    /// Something is being dragged, or groups are being chosen: other channels would take it out of the hand.
    fn is_handled(&self) -> bool {
        self.dragging.is_some() || self.picker.open
    }

    /// Nobody waits for one that is not `asked`: when it fails, it is tried again later.
    fn renew(&mut self, all: bool, asked: bool, cx: &mut Context<Self>) {
        if self.doing.is_some() || self.playlists.is_empty() {
            return;
        }
        self.doing = Some("Refreshing channels and guide…".into());
        if asked {
            self.trouble = None;
        }
        let work = self.run(renew(self.file.clone(), all));
        cx.spawn(async move |this, cx| {
            let done = work.await;
            _ = this.update(cx, |this, cx| {
                this.doing = None;
                this.due.done(done.is_ok(), Timestamp::now());
                if asked {
                    this.trouble = done.err().map(|e| Trouble::of("Not everything was refreshed.", &e));
                }
                if asked || !this.is_handled() {
                    this.read(false, cx);
                } else {
                    this.unread = true;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn add(&mut self, wanted: add::Wanted, cx: &mut Context<Self>) {
        let work = self.run(bring(self.file.clone(), wanted));
        cx.spawn(async move |this, cx| {
            let added = work.await;
            _ = this.update(cx, |this, cx| {
                match added {
                    Ok((playlist, guide)) => {
                        (this.form, this.playlist, this.group) = (None, Some(playlist), Of::All);
                        this.greet = Some(playlist);
                        this.read(false, cx);
                        if let Some(guide) = guide {
                            this.bring_guide(guide, true, cx);
                        }
                    }
                    Err(error) => {
                        if let Some(form) = &mut this.form {
                            (form.busy, form.trouble) =
                                (false, Some(Trouble::plain("The playlist was not added.", &error)));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The channels are there before their guide, which takes longer.
    /// One that is `new` is not kept when it cannot be read.
    fn bring_guide(&mut self, guide: i64, new: bool, cx: &mut Context<Self>) {
        self.doing = Some("Reading the TV guide…".into());
        let file = self.file.clone();
        let work = self.run(async move {
            let done = feeds::refresh(&feeds::fetch::client()?, &file, guide, week()).await;
            if done.is_err() && new {
                Store::open(&file)?.remove(guide)?;
            }
            done
        });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            _ = this.update(cx, |this, cx| {
                this.doing = None;
                match done {
                    Ok(_) => this.read(false, cx),
                    Err(error) => {
                        this.trouble = Some(Trouble::of("The TV guide was not added.", &error));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Removes a playlist, or a guide.
    pub fn forget(&mut self, playlist: i64, cx: &mut Context<Self>) {
        self.menu = false;
        self.hidden.remove(&playlist);
        self.orders.remove(&playlist);
        self.past.retain(|(of, _)| *of != playlist);
        let file = self.file.clone();
        let work = self.run_blocking(move || {
            let mut store = Store::open(&file)?;
            store.remove(playlist)?;
            // The guides came with the playlists: without any, they serve nobody.
            let sources = store.sources()?;
            if sources.iter().all(|s| matches!(s.origin, Origin::Guide(_))) {
                for source in sources {
                    store.remove(source.id)?;
                }
            }
            Ok(())
        });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            _ = this.update(cx, |this, cx| {
                this.trouble = done.err().map(|e| Trouble::plain("The playlist was not removed.", &e));
                this.read(false, cx);
            });
        })
        .detach();
        cx.notify();
    }

    // ---- what is shown -------------------------------------------------------------------

    fn pick(&mut self, cx: &mut Context<Self>) {
        if matches!(self.group, Of::Group(group) if self.away.groups.contains(&group)) {
            self.group = Of::All;
            self.to_top();
        }
        self.shown = self.list.pick(self.lineup.channels(&self.list, self.group), self.query.read(cx).text(), &self.on);
        self.groups = self.list.groups(&self.lineup.groups, self.filter.read(cx).text());
        self.shown.retain(|k| !self.away.channels.contains(k));
        self.groups.retain(|g| !self.away.groups.contains(g));
        self.hot = self.hot.filter(|k| *k < self.shown.len());
        cx.notify();
    }

    fn to_top(&self) {
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        self.guide.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
    }

    /// Gives a channel a star, or takes it back.
    fn star(&mut self, channel: usize, cx: &mut Context<Self>) {
        let Some((source, item)) = self.playlist.zip(self.list.channels.get(channel)) else { return };
        let (file, key, on) = (self.file.clone(), item.key(), !self.stars.contains(&channel));
        match on {
            true => self.stars.insert(channel),
            false => self.stars.remove(&channel),
        };
        let work = self.run_blocking(move || Store::open(&file)?.favour(source, &key, on));
        cx.spawn(async move |this, cx| {
            if let Err(error) = work.await {
                _ = this.update(cx, |this, cx| {
                    this.trouble = Some(Trouble::of("The favourite was not saved.", &error));
                    cx.notify();
                });
            }
        })
        .detach();
        self.line_up();
        self.sort_out(cx);
        self.pick(cx);
    }

    /// The star of a channel, to press.
    fn star_button(
        &self,
        id: impl Into<gpui::ElementId>,
        channel: usize,
        side: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let on = self.stars.contains(&channel);
        let name = if on { "Remove from favourites" } else { "Add to favourites" };
        let (glyph, color) = if on { ("star", night::warning()) } else { ("unstar", night::faint()) };
        press(id, name)
            .tab_stop(false)
            .size(px(side))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(9.))
            .hover(|s| s.bg(night::control()))
            .child(popping(format!("pop-{channel}"), on, icon(glyph, 17., color)))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                window.focus(&this.focus, cx);
                this.star(channel, cx);
            }))
    }

    fn choose_group(&mut self, group: Of, window: &mut Window, cx: &mut Context<Self>) {
        (self.group, self.hot, self.multi.listing) = (group, None, true);
        self.to_top();
        window.focus(&self.focus, cx);
        self.pick(cx);
    }

    pub fn typing(&self, window: &Window, cx: &gpui::App) -> bool {
        [&self.query, &self.filter, &self.picker.find].iter().any(|f| f.focus_handle(cx).is_focused(window))
            || self.form.as_ref().is_some_and(|form| form.typing(window, cx))
            || self.teams_typing(window, cx)
    }

    fn walk(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.guide.on {
            return self.walk_guide(key, cx);
        }
        let (count, columns) = (self.shown.len(), self.columns.max(1));
        if count == 0 {
            return;
        }
        let to = match (key, self.hot) {
            (_, None) => 0,
            ("right", Some(k)) => k + 1,
            ("left", Some(k)) => k.saturating_sub(1),
            ("down", Some(k)) => k + columns,
            ("pagedown", Some(k)) => k + columns * 4,
            ("pageup", Some(k)) => k.checked_sub(columns * 4).unwrap_or(k % columns),
            ("up", Some(k)) => k.checked_sub(columns).unwrap_or(k),
            ("end", _) => count - 1,
            _ => 0,
        };
        let to = to.min(count - 1);
        self.hot = Some(to);
        self.scroll.scroll_to_item(to / columns, ScrollStrategy::Top);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.key == "escape" && self.drag_nothing(cx) {
            cx.stop_active_drag(window);
            return cx.stop_propagation();
        }
        let listing =
            self.watch.is_none() && !self.multi.on && !self.sport_on && self.form.is_none() && !self.typing(window, cx);
        if listing && stroke.modifiers.control && stroke.key == "z" {
            self.undo(cx);
            return cx.stop_propagation();
        }
        if listing && !self.picker.open && stroke.modifiers.alt && self.nudge(&stroke.key, cx) {
            return cx.stop_propagation();
        }
        if stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform {
            return;
        }
        if stroke.key == "tab" {
            match stroke.modifiers.shift {
                true => window.focus_prev(cx),
                false => window.focus_next(cx),
            }
            return cx.stop_propagation();
        }
        let ours = self.focus.is_focused(window);
        let key = stroke.key.as_str();
        // A button that has the keyboard answers by itself.
        if !ours && !self.typing(window, cx) && matches!(key, "enter" | "space") {
            return;
        }
        if self.watch.is_some() && !self.small {
            let key = stroke.key_char.as_deref().filter(|c| *c == "+").unwrap_or(key);
            if self.watch_key(key, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.sport_on && self.multi.on {
            if self.multi_key(key, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.sport_on {
            let done = match key {
                "escape" if !ours && self.typing(window, cx) => {
                    window.focus(&self.focus, cx);
                    true
                }
                "escape" if self.sport_back(window, cx) => true,
                "escape" => {
                    cx.emit(Told::Go(Page::Home));
                    true
                }
                _ if self.typing(window, cx) => false,
                _ => self.sport_key(key, window, cx),
            };
            if done {
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if self.picker.open {
            if self.picker_key(key, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.multi.on && self.form.is_none() && self.multi_key(key, window, cx) {
            return cx.stop_propagation();
        }
        match key {
            "escape" if self.form.is_some() => {
                self.form = None;
                window.focus(&self.focus, cx);
            }
            "enter" if self.form.is_some() => self.send_form(cx),
            _ if self.form.is_some() => return,
            "escape" if self.menu => self.menu = false,
            "escape" if !self.query.read(cx).text().is_empty() => {
                self.query.update(cx, |field, cx| field.set_text("", cx));
                window.focus(&self.focus, cx);
            }
            "escape" if !ours => window.focus(&self.focus, cx),
            "escape" if self.guide.close_days() => {}
            "escape" => cx.emit(Told::Go(Page::Home)),
            "enter" if self.guide.on => self.watch_chosen(window, cx),
            "enter" => {
                if let Some(&channel) = self.shown.get(self.hot.unwrap_or(0)) {
                    self.watch(channel, window, cx);
                }
            }
            "down" if self.typing(window, cx) => {
                window.focus(&self.focus, cx);
                self.walk("down", cx);
            }
            _ if self.typing(window, cx) => return,
            "/" => {
                self.query.update(cx, |field, cx| field.select_all(cx));
                window.focus(&self.query.focus_handle(cx), cx);
            }
            "g" => self.show_guide(!self.guide.on, cx),
            "n" if self.guide.on => self.guide.back_to_now(),
            "s" => {
                if let Some(&channel) = self.shown.get(self.hot.unwrap_or(0)) {
                    self.star(channel, cx);
                }
            }
            "h" => {
                // Only what is pointed at: the star can be taken back where it is, and this is gone.
                if let Some(&channel) = self.hot.and_then(|k| self.shown.get(k)) {
                    self.hide(channel, cx);
                }
            }
            "right" | "left" | "down" | "up" | "pagedown" | "pageup" | "home" | "end" => self.walk(key, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    // ---- drawing -------------------------------------------------------------------------

    fn main_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let live = cx.entity().downgrade();
        menu::menu(
            if self.sport_on { To::Sport } else { To::Live },
            false,
            None,
            move |to, window, cx| {
                _ = live.update(cx, |this, cx| match to {
                    To::Page(page) => cx.emit(Told::Go(page)),
                    To::Live => this.close_sport(window, cx),
                    To::Sport => this.open_sport(window, cx),
                });
            },
            cx,
        )
    }

    fn groups_column(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // The favourites and every channel, then the groups.
        let count = self.groups.len() + 2;
        let rows = uniform_list(
            "groups",
            count,
            cx.processor(|this: &mut Self, range: std::ops::Range<usize>, window, cx| {
                range.filter_map(|k| this.group_row(k, window, cx)).collect::<Vec<_>>()
            }),
        );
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
            .child(
                div().flex_none().flex().gap(px(8.)).child(search(&self.filter, 40.).flex_1().min_w_0()).child(
                    square("choose", "Choose channels", "eye", 40., (night::card(), night::raised(), night::muted()))
                        .on_click(cx.listener(|this, _, window, cx| this.open_picker(Default::default(), window, cx))),
                ),
            )
            .child(rows.track_scroll(&self.side).flex_1().min_h_0())
    }

    fn group_row(&self, k: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (name, count, picture, glyph, group) = match k {
            0 => (
                "Favourites".into(),
                self.stars.difference(&self.away.channels).count(),
                None,
                ("star", night::warning()),
                Of::Favourites,
            ),
            1 => (
                "All channels".into(),
                self.list.channels.len() - self.away.channels.len(),
                None,
                ("stack", night::muted()),
                Of::All,
            ),
            _ => {
                let at = *self.groups.get(k - 2)?;
                let group = self.list.groups.get(at)?;
                let logo = group.logo.as_ref();
                (
                    group.name.clone(),
                    self.away.left.get(at).copied().unwrap_or_default(),
                    logo,
                    ("live", night::faint()),
                    Of::Group(at),
                )
            }
        };
        let picture = logo(picture, 24., 24., window, cx);
        let glyph = picture.is_none().then(|| icon(glyph.0, 18., glyph.1));
        let eye = match group {
            Of::Group(at) => Some(self.group_eye(k, at, cx)),
            _ => None,
        };
        // Under the pointer, the eye takes the place of the count.
        let hover: SharedString = format!("group-row-{k}").into();
        let (covered, over) = (eye.is_some(), hover.clone());
        let eye = eye.map(|eye| {
            let eye = eye.absolute().top(px(8.)).right(px(4.));
            eye.invisible().group_hover(hover.clone(), |s| s.visible())
        });
        let row = press(("group", k), name.clone())
            .group(hover.clone())
            .relative()
            .w_full()
            .h(px(GROUP_H))
            .pl(px(8.))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(12.))
            .when(self.group == group, |d| d.bg(night::raised()))
            .hover(|s| s.bg(night::raised()))
            .medium(14.)
            .text_color(night::ink())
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
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(
                div()
                    .flex_none()
                    .body(12.5)
                    .text_color(night::faint())
                    .when(covered, |d| d.group_hover(over, |s| s.invisible()))
                    .child(thousands(count)),
            )
            .children(eye)
            .on_click(cx.listener(move |this, _, window, cx| this.choose_group(group, window, cx)));
        let Of::Group(at) = group else { return Some(row.into_any_element()) };
        let item = order::Item::Group(at);
        let (shows, _, down) = self.drawn(item, order::Place::Side, (0, k), window, cx);
        let row = row.top(px(down * GROUP_H)).when(shows < 1., |d| d.opacity(shows));
        Some(self.draggable(row, item, order::Place::Side, cx).into_any_element())
    }

    fn bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.playlists.iter().find(|p| Some(p.id) == self.playlist).map(|p| p.name.clone());
        let quiet = (night::card(), night::raised(), night::muted());
        let slim = slim(window);
        div()
            .flex_none()
            .px(px(EDGE))
            .py(px(14.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                press("playlists", "Playlists")
                    .h(px(44.))
                    .max_w(px(320.))
                    .when(slim, |d| d.flex_shrink(1.).min_w_0())
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(13.))
                    .bg(night::card())
                    .hover(|s| s.bg(night::raised()))
                    .medium(14.5)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(night::ink())
                    .child(icon("stack", 18., night::muted()))
                    .child(div().min_w_0().truncate().child(name.unwrap_or_default()))
                    .children(
                        (!slim).then(|| div().text_color(night::faint()).child(thousands(self.list.channels.len()))),
                    )
                    .child(icon("fold", 16., night::faint()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = !this.menu;
                        cx.notify();
                    })),
            )
            .child(
                square("refresh", "Refresh playlist and guide", "refresh", 44., quiet)
                    .on_click(cx.listener(|this, _, _, cx| this.renew(true, true, cx))),
            )
            .child(search(&self.query, 44.).flex_1())
            .child(self.views(window, cx))
    }

    /// The channels, their guide, or several side by side.
    fn views(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        const SPACE: f32 = 2.;
        const VIEWS: [(&str, &str, &str); 3] = [
            ("view-channels", "Channels", "grid"),
            ("view-guide", "Guide", "guide"),
            ("view-multi", "Multiview", "multi"),
        ];
        const SPORT: [(&str, &str, &str); 2] =
            [("view-matches", "Matches", "grid"), ("view-sport-multi", "Multiview", "multi")];
        let sport = self.sport_on;
        let views = if sport { &SPORT[..] } else { &VIEWS[..] };
        let font = Font { weight: FontWeight::SEMIBOLD, ..gpui::font(ui::theme::SANS) };
        // On the Sport page, what is next to them makes room.
        let slim = !sport && slim(window);
        let width = |(_, label, _): &(&'static str, &'static str, &'static str)| {
            if slim {
                return 2. * 15. + 17.;
            }
            (ui::controls::text_width(&(*label).into(), font.clone(), 14., window) + 2. * 15. + 17. + 8.).ceil()
        };
        let widths: Vec<_> = views.iter().map(width).collect();
        let here = if self.multi.on { views.len() - 1 } else { usize::from(self.guide.on && !sport) };
        // The light part goes from one to the other.
        let left = widths[..here].iter().map(|w| w + SPACE).sum();
        let left = use_spring(("view-left", usize::from(sport)), left, Tune::PANEL, window, cx);
        let width = use_spring(("view-width", usize::from(sport)), widths[here], Tune::PANEL, window, cx);
        let light =
            div().absolute().top(px(4.)).left(px(4. + left)).w(px(width)).h(px(36.)).rounded(px(10.)).bg(night::ink());
        let views = views.iter().enumerate().map(|(k, &(id, label, glyph))| {
            let on = here == k;
            let under = use_spring((id, 1usize), f32::from(on), Tune::PANEL, window, cx).clamp(0., 1.);
            let ink = mix(night::muted(), night::bg(), under);
            let view = press(id, label)
                .relative()
                .w(px(widths[k]))
                .h(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .rounded(px(10.))
                .when(!on, |d| d.hover(|s| s.bg(night::raised())))
                .medium(14.)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink)
                .child(icon(glyph, 17., ink))
                .when(!slim, |d| d.child(label))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    match k {
                        _ if id.ends_with("multi") => this.open_multi(cx),
                        _ if this.sport_on => this.leave_multi(cx),
                        _ => this.show_guide(k == 1, cx),
                    }
                }));
            match slim {
                true => Tip::new(label).below().on(&id.into(), view, window, cx),
                false => view,
            }
        });
        let views: Vec<_> = views.collect();
        div()
            .flex_none()
            .flex()
            .relative()
            .gap(px(SPACE))
            .p(px(4.))
            .rounded(px(13.))
            .bg(night::card())
            .child(light)
            .children(views)
    }

    /// What runs, or what went wrong.
    fn note(&self) -> Option<gpui::Div> {
        if let Some(trouble) = self.trouble.clone() {
            return Some(trouble.line("report-note").body(14.));
        }
        Some(div().min_w_0().truncate().body(14.).text_color(night::muted()).child(self.doing.clone()?))
    }

    /// Instead of the channels, when there are none.
    fn nothing(&self, cx: &gpui::App) -> Option<gpui::Div> {
        let text = match self.group {
            _ if !self.shown.is_empty() => return None,
            _ if self.away.channels.len() == self.list.channels.len() => {
                "Every channel is hidden. Press the eye above the groups to bring some back."
            }
            Of::Favourites if self.query.read(cx).text().trim().is_empty() => {
                "Channels with a star are kept here. Press the star of a channel to add it."
            }
            _ => "No channel has that name, and none is showing it now.",
        };
        Some(div().px(px(EDGE)).pt(px(24.)).body(15.).text_color(night::muted()).child(text))
    }

    fn playlists_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row = |id: gpui::ElementId, label: SharedString| {
            press(id, label.clone())
                .h(px(42.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(10.))
                .hover(|s| s.bg(night::control()))
                .medium(14.)
                .text_color(night::ink())
                .child(div().flex_1().min_w_0().truncate().child(label))
        };
        let lists = self.playlists.iter().enumerate().map(|(k, playlist)| {
            let (id, here) = (playlist.id, Some(playlist.id) == self.playlist);
            row(("playlist", k).into(), playlist.name.clone())
                .children(here.then(|| icon("check", 16., night::ink())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    (this.menu, this.playlist, this.group) = (false, Some(id), Of::All);
                    this.read(false, cx);
                }))
        });
        let lists: Vec<_> = lists.collect();
        let add = row("add-playlist".into(), "Add a playlist".into())
            .on_click(cx.listener(|this, _, window, cx| this.open_form(window, cx)));
        let remove = self.playlist.map(|id| {
            row("remove-playlist".into(), "Remove this playlist".into())
                .text_color(night::warning())
                .on_click(cx.listener(move |this, _, _, cx| this.forget(id, cx)))
        });
        self.menu.then(|| {
            let (shown, away) = use_opening("playlists", 8., window, cx);
            div()
                .absolute()
                .left(px(MENU + GROUPS + EDGE))
                .top(px(64. - away))
                .opacity(shown)
                .w(px(300.))
                .p(px(8.))
                .rounded(px(16.))
                .bg(night::raised())
                .border_1()
                .border_color(night::line())
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.menu = false;
                    cx.notify();
                }))
                .children(lists)
                .child(div().h(px(1.)).my(px(6.)).bg(night::line()))
                .child(add)
                .children(remove)
                .into_any_element()
        })
    }

    fn channels(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let wide = f32::from(ui::frame::view(window).width) - MENU - GROUPS - 2. * EDGE;
        self.columns = (((wide + GAP) / (CARD + GAP)).floor() as usize).max(1);
        let columns = self.columns;
        let title: SharedString = match self.group {
            Of::Group(group) => self.list.groups.get(group).map(|g| g.name.clone()).unwrap_or_default(),
            Of::Favourites => "Favourites".into(),
            Of::All => "All channels".into(),
        };
        let count = self.shown.len();
        let found = match count {
            1 => "1 channel".to_owned(),
            n => format!("{} channels", thousands(n)),
        };
        let head = div()
            .flex_none()
            .pt(px(4.))
            .px(px(EDGE))
            .flex()
            .items_baseline()
            .gap(px(12.))
            .child(div().flex_none().medium(22.).font_weight(FontWeight::BOLD).text_color(night::ink()).child(title))
            .child(div().flex_none().body(14.).text_color(night::muted()).child(found))
            .children(self.hidden_note(cx))
            .children(self.order_note(cx))
            .child(div().flex_1())
            .children(self.note());
        let rows = uniform_list(
            "channels",
            count.div_ceil(columns),
            cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, window, cx| {
                let now = Timestamp::now();
                range
                    .map(|row| {
                        let cards = (row * columns..(row + 1) * columns).map(|k| match this.shown.get(k) {
                            Some(&channel) => this.card(k, channel, now, window, cx),
                            // Keeps the last ones as wide as the others.
                            None => div().flex_1().into_any_element(),
                        });
                        let cards: Vec<_> = cards.collect();
                        div().w_full().h(px(CARD_H + GAP)).px(px(EDGE)).flex().gap(px(GAP)).children(cards)
                    })
                    .collect::<Vec<_>>()
            }),
        );
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.bar(window, cx))
            .child(head)
            .children(self.nothing(cx))
            .child(rows.track_scroll(&self.scroll).flex_1().min_h_0().mt(px(14.)))
    }

    fn card(
        &self,
        k: usize,
        channel: usize,
        now: Timestamp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(item) = self.list.channels.get(channel) else { return div().flex_1().into_any_element() };
        let programme = self.list.on(channel, &self.on);
        let picture = logo(item.logo.as_ref(), 104., 56., window, cx);
        let letters = picture.is_none().then(|| {
            div()
                .px(px(16.))
                .medium(14.)
                .text_color(night::faint())
                .text_center()
                .line_clamp(2)
                .child(item.name.clone())
        });
        let (title, below): (SharedString, SharedString) = match programme {
            Some(p) => (p.title.clone().into(), item.name.clone()),
            None => (item.name.clone(), "No guide for this channel".into()),
        };
        let time = programme.map(|p| watch::on_card(p, now));
        let hot = self.hot == Some(k);
        let starred = self.stars.contains(&channel);
        let group: SharedString = format!("card-{k}").into();
        let star = self
            .star_button(("star", k), channel, 32., cx)
            .absolute()
            .top(px(6.))
            .right(px(6.))
            .when(!starred && !hot, |d| d.invisible().group_hover(group.clone(), |s| s.visible()));
        let eye = self
            .channel_eye(k, channel, cx)
            .absolute()
            .top(px(6.))
            .right(px(40.))
            .when(!hot, |d| d.invisible().group_hover(group.clone(), |s| s.visible()));
        let dragged = order::Item::Channel(self.group, channel);
        let columns = self.columns.max(1);
        let (shows, across, down) = self.drawn(dragged, order::Place::Page, (k % columns, k / columns), window, cx);
        let wide = f32::from(ui::frame::view(window).width) - MENU - GROUPS - 2. * EDGE + GAP;
        let card = press(("channel", k), item.name.clone())
            .group(group)
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(CARD_H))
            .flex()
            .flex_col()
            .rounded(px(16.))
            .overflow_hidden()
            .bg(night::card())
            .border_2()
            .border_color(if hot { night::ring() } else { night::card() })
            .hover(|s| s.bg(night::raised()))
            .child(
                div()
                    .h(px(LOGO_H))
                    .w_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    // Inside the border: what overflows is cut straight, not round.
                    .rounded_t(px(14.))
                    .bg(night::raised())
                    .children(picture)
                    .children(letters),
            )
            .child(
                div()
                    .px(px(12.))
                    .pt(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .medium(14.5)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(night::ink())
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap(px(8.))
                            .body(13.)
                            .text_color(night::muted())
                            .child(div().min_w_0().truncate().child(below))
                            .children(time.as_ref().map(|(left, _)| div().flex_none().child(left.clone()))),
                    )
                    .children(
                        time.map(|(_, share)| div().pt(px(4.)).child(line(share, 3., night::control(), night::ink()))),
                    ),
            )
            .child(star)
            .child(eye)
            .left(px(across * wide / columns as f32))
            .top(px(down * (CARD_H + GAP)))
            .when(shows < 1., |d| d.opacity(shows))
            .on_click(cx.listener(move |this, _, window, cx| this.watch(channel, window, cx)));
        self.draggable(card, dragged, order::Place::Page, cx).into_any_element()
    }

    fn welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .child(icon("live", 40., night::faint()))
            .child(
                div()
                    .medium(22.)
                    .font_weight(FontWeight::BOLD)
                    .text_color(night::ink())
                    .child("Watch your channels here"),
            )
            .child(
                div()
                    .body(15.)
                    .text_color(night::muted())
                    .child("Add an M3U playlist or an Xtream login. Bunker brings no channels of its own."),
            )
            .children(self.trouble.clone().map(|t| t.line("report-note").medium(14.)))
            .child(
                look::action("first-playlist", "Add a playlist", true)
                    .on_click(cx.listener(|this, _, window, cx| this.open_form(window, cx))),
            )
            .into_any_element()
    }
}

impl Focusable for Live {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Whether the bar over the channels is short of room.
fn slim(window: &Window) -> bool {
    f32::from(ui::frame::view(window).width) - MENU - GROUPS - 2. * EDGE < NAMED
}

impl Render for Live {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.ready && self.wanted.is_some() {
            cx.defer_in(window, Self::play_wanted);
        }
        if self.greet.is_some() && self.greet == self.playlist && !self.list.channels.is_empty() {
            self.greet = None;
            if self.list.channels.len() > choose::MANY {
                cx.defer_in(window, |this, window, cx| this.open_picker(Default::default(), window, cx));
            }
        }
        let root = div()
            .id("live")
            .size_full()
            .relative()
            .flex()
            .bg(night::bg())
            .text_color(night::ink())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key));
        if let Some(page) = self.watch_page(window, cx) {
            return root.child(page);
        }
        let root = root.child(self.main_menu(cx));
        if self.sport_on && !self.multi.on {
            return root.child(self.sport_page(window, cx)).child(Last);
        }
        if let Some(form) = self.form_page(window, cx) {
            return root.child(div().flex_1().min_w_0().h_full().child(form));
        }
        if self.multi.on && self.multi.full {
            return root.child(self.multi_tiles(window, cx)).child(Last);
        }
        if self.sport_on {
            return root.child(self.matches_column(cx)).child(self.multi_page(window, cx)).child(Last);
        }
        if self.playlists.is_empty() {
            return root.children(self.ready.then(|| div().flex_1().h_full().child(self.welcome(cx))));
        }
        let groups = match self.multi.on && self.multi.listing {
            true => self.choices_column(cx).into_any_element(),
            false => self.groups_column(cx).into_any_element(),
        };
        let channels = match self.guide.on {
            _ if self.multi.on => self.multi_page(window, cx).into_any_element(),
            true => self.guide_page(window, cx).into_any_element(),
            false => self.channels(window, cx).into_any_element(),
        };
        root.child(groups)
            .child(channels)
            .child(self.drag_watcher(cx))
            .children(self.playlists_menu(window, cx))
            .children(self.picker_window(MENU + GROUPS + 16., window, cx))
            .child(Last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refresh_that_fails_waits_longer_each_time() {
        let mut now = Timestamp::UNIX_EPOCH;
        let mut due = Due::default();
        assert!(!due.is_now(now), "there is nothing to read");
        due.at = Some(now);
        let mut waits = Vec::new();
        for _ in 0..40 {
            assert!(due.is_now(now));
            due.done(false, now);
            assert!(!due.is_now(now));
            let rest = due.rest.unwrap();
            waits.push(rest.duration_since(now));
            now = rest;
        }
        assert!(waits.is_sorted() && waits[0] == RETRY && waits[1] == RETRY + RETRY);
        assert_eq!(waits[39], LAST_RETRY);
        due.done(true, now);
        assert!(due.is_now(now), "only a new date says that they are fresh");
        due.at = Some(now + FRESH);
        assert!(!due.is_now(now));
    }
}
