//! Live TV: the channels of the playlists, what is on, and the one that plays. The first page of the new design.
//!
//! It has its own database and needs no server. The window around it is the one of [`crate::screen::Screen`], which
//! shows this instead of its own pages while it is open.

mod add;
mod fixtures;
mod games;
mod list;
mod look;
mod teams;
mod watch;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use feeds::{Origin, Refreshed, Store};
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight, KeyDownEvent, Render,
    ScrollStrategy, SharedString, Subscription, Task, UniformListScrollHandle, Window, div, px, uniform_list,
};
use jiff::{SignedDuration, Timestamp};
use tokio::runtime::Handle;
use tv::guide::Window as Hours;
use ui::input::Changed;
use ui::theme::Type;
use ui::{TextField, art, icon, night};

use crate::desktop::{Now, Remote};
use crate::engine::Engine;
use crate::settings::Settings;
use crate::state::Page;
use list::{List, On, thousands};
use look::{line, logo, press, search, square};

/// Playlists and guides are read again after this long.
const FRESH: SignedDuration = SignedDuration::from_hours(12);
/// What is on is looked at again this often.
const LOOK: Duration = Duration::from_secs(30);
const BEAT: Duration = Duration::from_millis(500);
/// The player is closed this long after the last channel.
const REST: Duration = Duration::from_secs(60);

const MENU: f32 = 72.;
const GROUPS: f32 = 228.;
const EDGE: f32 = 24.;
const GAP: f32 = 12.;
/// Narrower than this, one channel less in a line.
const CARD: f32 = 240.;
const CARD_H: f32 = 158.;
const LOGO_H: f32 = 86.;

/// What the window has to do.
pub enum Told {
    /// Another page was asked for.
    Go(Page),
    Volume(u8),
    /// For the media keys, and for the screen that stays on.
    Showing(Option<Now>),
}

struct Playlist {
    id: i64,
    name: SharedString,
}

pub struct Live {
    focus: FocusHandle,
    handle: Handle,
    file: PathBuf,
    settings: Settings,
    /// It is what the window shows.
    open: bool,
    playlists: Vec<Playlist>,
    playlist: Option<i64>,
    list: Arc<List>,
    on: Arc<On>,
    /// The database was read, once at least.
    ready: bool,
    /// Every channel when there is none.
    group: Option<usize>,
    shown: Vec<usize>,
    groups: Vec<usize>,
    query: Entity<TextField>,
    filter: Entity<TextField>,
    hot: Option<usize>,
    columns: usize,
    scroll: UniformListScrollHandle,
    /// The list of playlists is open.
    menu: bool,
    /// The matches are shown instead of the channels.
    sport_on: bool,
    sport: fixtures::Fixtures,
    form: Option<add::Form>,
    /// What runs for a while.
    doing: Option<SharedString>,
    trouble: Option<SharedString>,
    watch: Option<watch::Watch>,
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
    let Some(guide) = wanted.guide.or(named) else { return Ok((id, None)) };
    let store = Store::open(&file)?;
    let known = store.sources()?.into_iter().find(|s| s.origin == guide).map(|s| s.id);
    Ok((id, Some(known.map_or_else(|| store.add(&wanted.name, &guide), Ok)?)))
}

/// Reads again what is older than [`FRESH`], or everything. Answers with the first thing that went wrong.
async fn renew(file: PathBuf, all: bool) -> feeds::Result<()> {
    let client = feeds::fetch::client()?;
    let now = Timestamp::now();
    let mut wrong = None;
    for source in Store::open(&file)?.sources()? {
        let old = source.refreshed.is_none_or(|at| now.duration_since(at) >= FRESH);
        if (all || old)
            && let Err(error) = feeds::refresh(&client, &file, source.id, week()).await
        {
            log::warn!("a playlist or a guide is not up to date: {error}");
            wrong.get_or_insert(error);
        }
    }
    wrong.map_or(Ok(()), Err)
}

struct Read {
    playlists: Vec<Playlist>,
    playlist: Option<i64>,
    list: List,
    on: On,
    old: bool,
}

fn read(file: &std::path::Path, wanted: Option<i64>) -> feeds::Result<Read> {
    let store = Store::open(file)?;
    let sources = store.sources()?;
    let now = Timestamp::now();
    let old = sources.iter().any(|s| s.refreshed.is_none_or(|at| now.duration_since(at) >= FRESH));
    let playlists: Vec<_> = sources
        .into_iter()
        .filter(|s| !matches!(s.origin, Origin::Guide(_)))
        .map(|s| Playlist { id: s.id, name: s.name.into() })
        .collect();
    let known = wanted.filter(|id| playlists.iter().any(|p| p.id == *id));
    let playlist = known.or(playlists.first().map(|p| p.id));
    let list = playlist.map(|id| List::read(&store, id)).transpose()?.unwrap_or_default();
    Ok(Read { playlists, playlist, list, on: list::on_at(&store, now)?, old })
}

impl Live {
    pub fn new(handle: Handle, file: PathBuf, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| TextField::new("Search channels and programmes", cx));
        let filter = cx.new(|cx| TextField::new("Filter groups", cx));
        let subscriptions = vec![
            cx.subscribe(&query, |this: &mut Self, _, _: &Changed, cx| {
                this.hot = None;
                this.pick(cx);
                this.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
            }),
            cx.subscribe(&filter, |this: &mut Self, _, _: &Changed, cx| this.pick(cx)),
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
            playlist: None,
            list: Arc::default(),
            on: Arc::default(),
            ready: false,
            group: None,
            shown: Vec::new(),
            groups: Vec::new(),
            query,
            filter,
            hot: None,
            columns: 1,
            scroll: UniformListScrollHandle::new(),
            menu: false,
            sport_on: false,
            sport: fixtures::Fixtures::new(matches),
            form: None,
            doing: None,
            trouble: None,
            watch: None,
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
        (self.open, self.settings) = (true, settings);
        window.focus(&self.focus, cx);
        self.look(cx);
        cx.notify();
    }

    /// And no longer does: nothing plays behind the other pages.
    pub fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        self.stop_watching(window, cx);
    }

    /// The app closes, or a film needs the only player.
    pub fn close_player(&mut self) {
        self.watch = None;
        self.listening.clear();
        self.engine = None;
    }

    pub fn remote(&mut self, remote: Remote, window: &mut Window, cx: &mut Context<Self>) {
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
        if !self.open {
            return;
        }
        if self.looked.elapsed() >= LOOK {
            self.look(cx);
        }
        self.sport_beat(cx);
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
        let (file, wanted) = (self.file.clone(), self.playlist);
        let work = self.run_blocking(move || read(&file, wanted));
        cx.spawn(async move |this, cx| {
            let read = work.await;
            _ = this.update(cx, |this, cx| {
                this.ready = true;
                match read {
                    Ok(read) => {
                        this.show(read.playlists, read.playlist, read.list, read.on, cx);
                        if renews && read.old {
                            this.renew(false, cx);
                        }
                    }
                    Err(error) => {
                        log::error!("channels: {error}");
                        this.trouble = Some(sentence(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show(&mut self, playlists: Vec<Playlist>, playlist: Option<i64>, list: List, on: On, cx: &mut Context<Self>) {
        // The numbers of the channels change with the playlist: what is on screen is found again by its name.
        let group = self.group.and_then(|g| self.list.groups.get(g)).map(|g| g.name.clone());
        self.group = group.and_then(|name| list.groups.iter().position(|g| g.name == name));
        if let Some(watch) = &mut self.watch
            && let Some(old) = self.list.channels.get(watch.channel)
        {
            let same = list.channels.iter().position(|c| c.address == old.address);
            let same = same.or_else(|| list.channels.iter().position(|c| c.name == old.name));
            // Gone from the playlist: it plays until it is left.
            watch.channel = same.unwrap_or(usize::MAX);
        }
        (self.playlists, self.playlist, self.list, self.on) = (playlists, playlist, Arc::new(list), Arc::new(on));
        (self.hot, self.looked) = (None, Instant::now());
        self.search_again(cx);
        self.pick(cx);
    }

    /// Reads what is on now.
    fn look(&mut self, cx: &mut Context<Self>) {
        self.looked = Instant::now();
        let file = self.file.clone();
        let work = self.run_blocking(move || list::on_at(&Store::open(&file)?, Timestamp::now()));
        cx.spawn(async move |this, cx| {
            let on = work.await;
            _ = this.update(cx, |this, cx| match on {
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

    fn renew(&mut self, all: bool, cx: &mut Context<Self>) {
        if self.doing.is_some() || self.playlists.is_empty() {
            return;
        }
        (self.doing, self.trouble) = (Some("Refreshing channels and guide…".into()), None);
        let work = self.run(renew(self.file.clone(), all));
        cx.spawn(async move |this, cx| {
            let done = work.await;
            _ = this.update(cx, |this, cx| {
                this.doing = None;
                this.trouble = done.err().map(|e| format!("Not everything was refreshed. {}", sentence(&e)).into());
                this.read(false, cx);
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
                        (this.form, this.playlist, this.group) = (None, Some(playlist), None);
                        this.read(false, cx);
                        if let Some(guide) = guide {
                            this.bring_guide(guide, cx);
                        }
                    }
                    Err(error) => {
                        if let Some(form) = &mut this.form {
                            (form.busy, form.trouble) = (false, Some(sentence(&error)));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The channels are there before their guide, which takes longer.
    fn bring_guide(&mut self, guide: i64, cx: &mut Context<Self>) {
        self.doing = Some("Reading the TV guide…".into());
        let file = self.file.clone();
        let work = self.run(async move {
            let done = feeds::refresh(&feeds::fetch::client()?, &file, guide, week()).await;
            if done.is_err() {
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
                        this.trouble = Some(format!("The TV guide was not added. {}", sentence(&error)).into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn forget(&mut self, playlist: i64, cx: &mut Context<Self>) {
        self.menu = false;
        let file = self.file.clone();
        let work = self.run_blocking(move || {
            let store = Store::open(&file)?;
            store.remove(playlist)?;
            // The guides came with the playlists: without any, they serve nobody.
            let sources = store.sources()?;
            if sources.iter().all(|s| matches!(s.origin, Origin::Guide(_))) {
                sources.iter().try_for_each(|s| store.remove(s.id))?;
            }
            Ok(())
        });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            _ = this.update(cx, |this, cx| {
                this.trouble = done.err().map(|e| sentence(&e));
                this.read(false, cx);
            });
        })
        .detach();
        cx.notify();
    }

    // ---- what is shown -------------------------------------------------------------------

    fn pick(&mut self, cx: &mut Context<Self>) {
        self.shown = self.list.pick(self.group, self.query.read(cx).text(), &self.on);
        self.groups = self.list.groups(self.filter.read(cx).text());
        self.hot = self.hot.filter(|k| *k < self.shown.len());
        cx.notify();
    }

    fn choose_group(&mut self, group: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        (self.group, self.hot) = (group, None);
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        window.focus(&self.focus, cx);
        self.pick(cx);
    }

    fn typing(&self, window: &Window, cx: &gpui::App) -> bool {
        [&self.query, &self.filter].iter().any(|f| f.focus_handle(cx).is_focused(window))
            || self.form.as_ref().is_some_and(|form| form.typing(window, cx))
            || self.teams_typing(window, cx)
    }

    fn walk(&mut self, key: &str, cx: &mut Context<Self>) {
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
        if self.watch.is_some() {
            let key = stroke.key_char.as_deref().filter(|c| *c == "+").unwrap_or(key);
            if self.watch_key(key, window, cx) {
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
            "escape" => cx.emit(Told::Go(Page::Home)),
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
            "right" | "left" | "down" | "up" | "pagedown" | "pageup" | "home" | "end" => self.walk(key, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    // ---- drawing -------------------------------------------------------------------------

    fn main_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item =
            |id: &'static str, name: &'static str, glyph: &'static str, to: Option<Page>, cx: &mut Context<Self>| {
                let here = to.is_none() && (id == "go-sport") == self.sport_on;
                let color = if here { night::ink() } else { night::muted() };
                press(id, name)
                    .w(px(48.))
                    .h(px(46.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(12.))
                    .when(here, |d| d.bg(night::raised()))
                    .hover(|s| s.bg(night::raised()))
                    .child(icon(glyph, 22., color))
                    .when_some(to, |d, page| d.on_click(cx.listener(move |_, _, _, cx| cx.emit(Told::Go(page)))))
            };
        div()
            .w(px(MENU))
            .h_full()
            .flex_none()
            .pt(px(18.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .bg(night::side())
            .border_r_1()
            .border_color(night::line())
            .child(item("go-home", "Home", "home", Some(Page::Home), cx))
            .child(item("go-movies", "Movies", "film", Some(Page::Films), cx))
            .child(item("go-shows", "Shows", "tv", Some(Page::Series), cx))
            .child(
                item("go-live", "Live TV", "live", None, cx)
                    .on_click(cx.listener(|this, _, window, cx| this.close_sport(window, cx))),
            )
            .child(
                item("go-sport", "Sport", "cup", None, cx)
                    .on_click(cx.listener(|this, _, window, cx| this.open_sport(window, cx))),
            )
            .child(div().w(px(28.)).h(px(1.)).my(px(12.)).bg(night::line()))
            .child(item("go-calendar", "Calendar", "calendar", Some(Page::Calendar), cx))
            .child(item("go-settings", "Settings", "gear", Some(Page::Settings), cx))
    }

    fn groups_column(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Every channel, then the groups.
        let count = self.groups.len() + 1;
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
            .child(search(&self.filter, 40.))
            .child(rows.flex_1().min_h_0())
    }

    fn group_row(&self, k: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let group = k.checked_sub(1).map(|k| self.groups.get(k).copied());
        let (name, count, picture, group) = match group {
            None => ("All channels".into(), self.list.channels.len(), None, None),
            Some(at) => {
                let group = self.list.groups.get(at?)?;
                (group.name.clone(), group.channels.len(), group.logo.as_ref(), at)
            }
        };
        let picture = logo(picture, 24., 24., window, cx);
        let glyph = picture.is_none().then(|| icon("live", 18., night::faint()));
        let row = press(("group", k), name.clone())
            .w_full()
            .h(px(48.))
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
            .child(div().flex_none().body(12.5).text_color(night::faint()).child(thousands(count)))
            .on_click(cx.listener(move |this, _, window, cx| this.choose_group(group, window, cx)));
        Some(row.into_any_element())
    }

    fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.playlists.iter().find(|p| Some(p.id) == self.playlist).map(|p| p.name.clone());
        let quiet = (night::card(), night::raised(), night::muted());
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
                    .child(div().text_color(night::faint()).child(thousands(self.list.channels.len())))
                    .child(icon("fold", 16., night::faint()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = !this.menu;
                        cx.notify();
                    })),
            )
            .child(
                square("refresh", "Refresh playlist and guide", "refresh", 44., quiet)
                    .on_click(cx.listener(|this, _, _, cx| this.renew(true, cx))),
            )
            .child(search(&self.query, 44.).flex_1())
    }

    fn playlists_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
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
                    (this.menu, this.playlist, this.group) = (false, Some(id), None);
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
            div()
                .absolute()
                .left(px(MENU + GROUPS + EDGE))
                .top(px(64.))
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

    fn channels(&mut self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let wide = f32::from(window.viewport_size().width) - MENU - GROUPS - 2. * EDGE;
        self.columns = (((wide + GAP) / (CARD + GAP)).floor() as usize).max(1);
        let columns = self.columns;
        let title = match self.group.and_then(|g| self.list.groups.get(g)) {
            Some(group) => group.name.clone(),
            None => "All channels".into(),
        };
        let count = self.shown.len();
        let found = match count {
            1 => "1 channel".to_owned(),
            n => format!("{} channels", thousands(n)),
        };
        let note = self.trouble.clone().map(|t| (t, night::warning()));
        let note = note.or_else(|| self.doing.clone().map(|d| (d, night::muted())));
        let head = div()
            .flex_none()
            .pt(px(4.))
            .px(px(EDGE))
            .flex()
            .items_baseline()
            .gap(px(12.))
            .child(div().flex_none().medium(22.).font_weight(FontWeight::BOLD).text_color(night::ink()).child(title))
            .child(div().flex_none().body(14.).text_color(night::muted()).child(found))
            .child(div().flex_1())
            .children(note.map(|(text, color)| div().min_w_0().truncate().body(14.).text_color(color).child(text)));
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
        let empty = (count == 0).then(|| {
            div()
                .px(px(EDGE))
                .pt(px(24.))
                .body(15.)
                .text_color(night::muted())
                .child("No channel has that name, and none is showing it now.")
        });
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.bar(cx))
            .child(head)
            .children(empty)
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
        press(("channel", k), item.name.clone())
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
            .on_click(cx.listener(move |this, _, window, cx| this.watch(channel, window, cx)))
            .into_any_element()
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
            .children(self.trouble.clone().map(|t| div().medium(14.).text_color(night::warning()).child(t)))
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

impl Render for Live {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        if self.sport_on {
            return root.child(self.sport_page(window, cx)).child(Last);
        }
        if let Some(form) = self.form_page(cx) {
            return root.child(div().flex_1().min_w_0().h_full().child(form));
        }
        if self.playlists.is_empty() {
            return root.children(self.ready.then(|| div().flex_1().h_full().child(self.welcome(cx))));
        }
        let groups = self.groups_column(cx).into_any_element();
        let channels = self.channels(window, cx).into_any_element();
        root.child(groups).child(channels).children(self.playlists_menu(cx)).child(Last)
    }
}

/// Drawn after everything else: the lists have asked for their logos by then, and decoding can start.
#[derive(IntoElement)]
struct Last;

impl RenderOnce for Last {
    fn render(self, _: &mut Window, _: &mut gpui::App) -> impl IntoElement {
        gpui::canvas(|_, window, cx| art::end_frame(window, cx), |_, (), _, _| ()).absolute().size_0()
    }
}
