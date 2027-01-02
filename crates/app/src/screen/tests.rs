//! Walks through the controls of the pages against the fake server: each one has to do something.

#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{Entity, Modifiers, Point, TestAppContext, VisualTestContext, size};
use mock_silo::{Mock, Options};
use silo::downloads::Device;
use silo::settings::{AUDIO_LANGUAGE, SUBTITLE_MODE};
use silo::{Client, Proof, Url};

use super::setup::Stage as SetupStage;
use super::*;
use crate::asked::{Leave, Stage};
use crate::backend::{Account, Session, Who};
use crate::settings::{Mode, Show};

mod dated;
mod player;
mod together;

const PROFILE: &str = "pr-camille";

struct Walk<'a> {
    screen: Entity<Screen>,
    cx: &'a mut VisualTestContext,
    mock: Mock,
    /// Same session as the app, to ask the server what it knows.
    client: Client,
    wait: tokio::runtime::Runtime,
    root: PathBuf,
}

impl Drop for Walk<'_> {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.root);
    }
}

impl<'a> Walk<'a> {
    /// The app, as a user who signed in before finds it.
    fn start(cx: &'a mut TestAppContext) -> Self {
        Self::start_with(Options::default(), cx)
    }

    fn start_with(options: Options, cx: &'a mut TestAppContext) -> Self {
        let mut walk = Self::open(options, true, cx);
        walk.until("the library is read", |s| s.whole && s.home.collections.len() > 6 && !s.home.requests.is_empty());
        walk
    }

    /// The app, signed in or as it is the first time.
    fn open(options: Options, known: bool, cx: &'a mut TestAppContext) -> Self {
        // The network has its own threads.
        cx.executor().allow_parking();
        let mock = Mock::start(options).unwrap();
        // The port is this test's alone.
        let port = mock.url().rsplit(':').next().unwrap().trim_matches('/').to_owned();
        let root = std::env::temp_dir().join(format!("bunker-walk-{}-{port}", std::process::id()));
        std::fs::create_dir_all(root.join("data")).unwrap();
        let wait = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let url = Url::parse(&mock.url()).unwrap();
        let client = Client::new(url.clone(), None, None, || {}).unwrap();
        wait.block_on(client.sign_in(mock_silo::USERNAME, mock_silo::PASSWORD)).unwrap();
        let proof = Proof { id: PROFILE.into(), token: None };
        let client = client.acting_as(Some(proof.clone()));
        let session = Session { tokens: client.tokens().unwrap(), profile: Some(proof) };
        let who = Who { id: PROFILE.into(), name: "Camille".into() };
        let account = Account { server: Some(url.into()), profile: Some(who) };
        if known {
            std::fs::write(root.join("session.json"), serde_json::to_vec(&session).unwrap()).unwrap();
            std::fs::write(root.join("data/account.json"), serde_json::to_vec(&account).unwrap()).unwrap();
        }
        let (tell, news) = flume::unbounded();
        let backend = Backend::open_within(&root, tell).unwrap();
        cx.update(|cx| ui::art::init(Arc::new(|_: &Art| Err(artwork::Error::Missing)), cx));
        let settings = Settings { reduced: true, ..Default::default() };
        let (screen, cx) = cx
            .add_window_view(|window, cx| Screen::new(Library::default(), Some((backend, news)), settings, window, cx));
        cx.simulate_resize(size(px(1440.), px(900.)));
        Self { screen, cx, mock, client, wait, root }
    }

    fn get<T>(&mut self, read: impl FnOnce(&Screen) -> T) -> T {
        self.screen.read_with(self.cx, |screen, _| read(screen))
    }

    /// Lets a little time pass, for the app and for the server.
    fn pass(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(50));
        std::thread::sleep(Duration::from_millis(4));
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
    }

    #[track_caller]
    fn until(&mut self, what: &str, done: impl Fn(&Screen) -> bool) {
        let started = Instant::now();
        while !self.get(&done) {
            assert!(started.elapsed() < Duration::from_secs(20), "never: {what}");
            self.pass();
        }
        // What was just decided is drawn.
        self.pass();
        self.pass();
    }

    #[track_caller]
    fn click(&mut self, selector: &str) {
        let started = Instant::now();
        let name: &'static str = selector.to_owned().leak();
        if self.get(|s| s.titled()) {
            // What the server says of a title moves its buttons: one would be gone from under the pointer.
            while !self.get(|s| s.page.ready) {
                assert!(started.elapsed() < Duration::from_secs(20), "the page of the title is never read");
                self.pass();
            }
            self.pass();
        }
        let bounds = loop {
            if let Some(bounds) = self.cx.debug_bounds(name) {
                break bounds;
            }
            assert!(started.elapsed() < Duration::from_secs(20), "`{selector}` is not on screen");
            self.pass();
        };
        self.click_at(bounds.center());
    }

    /// Scrolls the home page until something shows.
    #[track_caller]
    fn reach(&mut self, selector: &str) {
        let name: &'static str = selector.to_owned().leak();
        self.keys("home");
        for _ in 0..40 {
            if self.cx.debug_bounds(name).is_some_and(|b| b.center().y > px(80.) && b.center().y < px(800.)) {
                return;
            }
            self.screen.update(self.cx, |s, cx| {
                let at = s.front.home.offset();
                s.front.home.set_offset(gpui::point(at.x, at.y - px(200.)));
                cx.notify();
            });
            self.pass();
        }
        panic!("`{selector}` is nowhere on the page");
    }

    #[track_caller]
    fn home(&mut self) {
        while !self.get(|s| s.fronted()) {
            self.keys("escape");
        }
        self.click("go-home");
        self.at(View::Home, false, Page::Home);
    }

    fn click_at(&mut self, at: Point<Pixels>) {
        // The window gets what the platform says, before the size of the interface.
        let zoom = self.get(|s| s.settings.zoom());
        let at = at.map(|side| side * zoom);
        self.cx.simulate_mouse_move(at, None, Modifiers::none());
        self.cx.simulate_click(at, Modifiers::none());
        self.pass();
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.pass();
    }

    #[track_caller]
    fn at(&mut self, view: View, open: bool, page: Page) {
        assert_eq!(self.get(|s| (s.state.view, s.state.open, s.state.page)), (view, open, page));
    }

    /// Clicks on each choice, the current one last. `read` has to give another answer each time.
    #[track_caller]
    fn choices<T: PartialEq + std::fmt::Debug>(&mut self, id: &str, count: usize, read: fn(&Settings) -> T) {
        let first = self.get(|s| read(&s.settings));
        let mut seen = Vec::new();
        for k in 0..count {
            self.click(&format!("{id}-{k}"));
            let now = self.get(|s| read(&s.settings));
            assert!(!seen.contains(&now), "`{id}` {k} does nothing: {now:?}");
            seen.push(now);
        }
        assert!(seen.contains(&first));
    }

    #[track_caller]
    fn toggles(&mut self, name: &str, read: fn(&Settings) -> bool) {
        let before = self.get(|s| read(&s.settings));
        for expected in [!before, before] {
            self.click(name);
            assert_eq!(self.get(|s| read(&s.settings)), expected, "`{name}`");
        }
    }

    /// One step up, and back.
    #[track_caller]
    fn steps(&mut self, id: &str, read: fn(&Settings) -> usize) {
        let before = self.get(|s| read(&s.settings));
        self.click(&format!("{id}-more"));
        assert_eq!(self.get(|s| read(&s.settings)), before + 1, "`{id}`");
        self.click(&format!("{id}-less"));
        assert_eq!(self.get(|s| read(&s.settings)), before, "`{id}`");
    }

    fn known(&self, key: &str) -> serde_json::Value {
        let device = Device { id: "test-walk".into(), name: "Test".into() };
        self.wait.block_on(self.client.settings(&device, &[key])).unwrap().remove(0).value
    }
}

#[gpui::test]
fn the_menus_open_every_page(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    for (id, page) in [
        ("go-movies", Page::Films),
        ("go-shows", Page::Series),
        ("go-collections", Page::Collections),
        ("go-requests", Page::Requests),
        ("go-calendar", Page::Calendar),
        ("go-settings", Page::Settings),
    ] {
        w.click(id);
        w.at(View::Home, true, page);
        w.home();
    }
    w.click("search");
    w.at(View::Find, false, Page::Home);
    w.keys("escape /");
    w.at(View::Find, false, Page::Home);
    w.keys("escape");
    w.at(View::Home, false, Page::Home);
}

#[gpui::test]
fn each_title_is_once_in_the_row(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    // Its next episode was not started: the server says to go on with it, and it was added lately.
    w.screen.update(w.cx, |s, _| s.home.recent.extend(s.home.resume.clone()));
    let mut row = w.get(|s| s.home.row());
    let count = row.len();
    row.sort_unstable();
    row.dedup();
    assert_eq!(row.len(), count);
}

#[gpui::test]
fn the_home_page_leads_to_its_titles(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    let title = w.get(|s| s.home.resume[0]);
    w.click(&format!("resume-{title}"));
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, title));
    w.click("back");
    w.at(View::Home, false, Page::Home);
    w.click("hero-page");
    w.at(View::Title, false, Page::Home);
    w.keys("escape");
    let show = w.get(|s| s.library.titles.iter().position(|t| t.is_series()).unwrap());
    w.reach(&format!("shows-{show}"));
    w.click(&format!("shows-{show}"));
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, show));
    w.keys("escape");
    // It is found where it was left.
    assert!(w.get(|s| s.front.home.offset().y < px(0.)));
    w.click("shows-all");
    w.at(View::Home, true, Page::Series);
    w.keys("escape");
    w.at(View::Home, false, Page::Home);
    assert!(w.get(|s| s.front.home.offset().y == px(0.)), "a new visit starts at the top");
    w.click("resume-all");
    w.at(View::Home, true, Page::History);
}

#[gpui::test]
fn a_series_is_marked_by_hand(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    // One that is under way, to see it leave the row.
    let title = w.get(|s| *s.library.resume.iter().find(|&&k| s.library.titles[k].next.is_some()).unwrap());
    let id = w.get(|s| s.library.titles[title].silo.clone().unwrap());
    w.screen.update_in(w.cx, |s, window, cx| s.open_title(title, window, cx));
    w.until("the episodes are there", |s| !s.unread() && s.episodes().count() > 1);
    let all = w.get(|s| s.episodes().map(|e| e.id.clone()).collect::<Vec<_>>());
    let seen = |w: &Walk, id: &str| {
        w.wait.block_on(w.client.item(id)).unwrap()["user_state"]["played"].as_bool() == Some(true)
    };
    let told = |w: &Walk, on: bool| {
        let started = Instant::now();
        while all.iter().any(|id| seen(w, id) != on) {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "the server never knew {on}: {:?}",
                all.iter().map(|id| seen(w, id)).collect::<Vec<_>>()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    if w.get(|s| s.episodes().all(|e| e.seen)) {
        w.click("season-seen");
        w.until("nothing is seen", |s| s.episodes().all(|e| !e.seen));
        told(&w, false);
    }
    w.click("season-seen");
    w.until("the season is seen", |s| s.episodes().all(|e| e.seen));
    told(&w, true);
    w.click("season-seen");
    told(&w, false);
    // The second one is seen, and the one before it.
    w.screen.update_in(w.cx, |s, window, cx| {
        s.spots.put(Some(("episode", 1)));
        s.quick_from_keys(window, cx);
    });
    w.pass();
    w.click("quick-2");
    w.until("they are seen", |s| s.episodes().take(2).all(|e| e.seen) && s.episodes().skip(2).all(|e| !e.seen));
    w.until("the row follows", |s| s.library.resume.iter().any(|&k| s.library.titles[k].silo.as_ref() == Some(&id)));
    // Out of the row, and it stays out once the server was asked again.
    w.screen.update_in(w.cx, |s, _, cx| s.dismiss(s.state.current, cx));
    let gone = |s: &Screen| s.library.resume.iter().all(|&k| s.library.titles[k].silo.as_ref() != Some(&id));
    w.until("it left the row", gone);
    assert!(w.get(gone));
}

/// GNOME draws no frame: Bunker does, and the page under it still answers where it is pressed.
#[gpui::test]
fn a_desktop_without_frames_gets_a_title_bar(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.click("go-movies");
    let title = w.get(|s| s.state.list[0]);
    let poster: &'static str = format!("wall-{title}").leak();
    let zoom = w.get(|s| s.settings.zoom());
    let (bare, height) = (w.cx.debug_bounds(poster).unwrap(), w.get(|s| s.motion.frame.h));
    assert!(w.cx.debug_bounds("titlebar").is_none(), "this desktop draws it");

    let window = w.cx.update(|window, _| window.window_handle());
    w.cx.simulate_window_decorations_change(window, gpui::Decorations::Client { tiling: gpui::Tiling::default() });
    w.pass();
    let framed = w.cx.debug_bounds(poster).unwrap();
    assert_eq!(framed.top() - bare.top(), px(ui::frame::BAR));
    assert_eq!(height - w.get(|s| s.motion.frame.h), ui::frame::BAR);
    let on = framed.origin + gpui::point(px(20.), px(20.));
    let pressed = on.map(|side| side * zoom);
    w.cx.simulate_mouse_move(pressed, None, Modifiers::none());
    w.cx.simulate_mouse_down(pressed, MouseButton::Right, Modifiers::none());
    w.cx.simulate_mouse_up(pressed, MouseButton::Right, Modifiers::none());
    w.pass();
    assert_eq!(w.get(|s| s.quick.as_ref().unwrap().at), on - gpui::point(px(0.), px(ui::frame::BAR)));
    w.keys("escape");

    for button in ["window-minimise", "window-maximise", "window-close"] {
        assert!(w.cx.debug_bounds(button).is_some(), "`{button}`");
    }
    w.cx.simulate_window_decorations_change(window, gpui::Decorations::Server);
    w.pass();
    assert_eq!(w.cx.debug_bounds(poster).unwrap(), bare);
}

#[gpui::test]
fn a_poster_has_a_menu(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.click("go-movies");
    let title = w.get(|s| s.state.list[0]);
    let id = w.get(|s| s.library.titles[title].silo.clone().unwrap());
    let was = w.get(|s| s.library.titles[title].wanted);
    let b = w.cx.debug_bounds(format!("wall-{title}").leak()).unwrap();
    let zoom = w.get(|s| s.settings.zoom());
    let on = (b.origin + gpui::point(px(20.), px(20.))).map(|side| side * zoom);
    let press = |w: &mut Walk| {
        w.cx.simulate_mouse_move(on, None, Modifiers::none());
        w.cx.simulate_mouse_down(on, MouseButton::Right, Modifiers::none());
        w.cx.simulate_mouse_up(on, MouseButton::Right, Modifiers::none());
        w.pass();
    };
    press(&mut w);
    // Watch, details, then the watchlist.
    w.click("quick-2");
    assert!(w.get(|s| s.quick.is_none()));
    w.at(View::Home, true, Page::Films);
    w.until("the mark shows", |s| s.library.titles[title].wanted != was);
    let marked = |w: &Walk| w.wait.block_on(w.client.item(&id)).unwrap()["user_state"]["in_watchlist"].as_bool();
    let started = Instant::now();
    while marked(&w) != Some(!was) {
        assert!(started.elapsed() < Duration::from_secs(20), "the server never knew: {:?}", marked(&w));
        w.pass();
    }
    press(&mut w);
    w.keys("escape");
    assert!(w.get(|s| s.quick.is_none()), "one escape closes the menu, and the menu only");
    w.at(View::Home, true, Page::Films);
    press(&mut w);
    w.keys("down down enter");
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, title));
}

#[gpui::test]
fn movies_are_narrowed_and_sorted(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.click("go-movies");
    let all = w.get(|s| s.state.list.len());
    assert!(all > 0 && w.get(|s| s.state.list.iter().all(|&k| !s.library.titles[k].is_series())));
    w.click("genres");
    w.click("choice-1");
    let genre = w.get(|s| s.state.only.clone().unwrap().genre.unwrap());
    let kept = |s: &Screen, test: &dyn Fn(&library::Title) -> bool| {
        !s.state.list.is_empty() && s.state.list.iter().all(|&k| test(&s.library.titles[k]))
    };
    assert!(w.get(|s| kept(s, &|t| t.genres.contains(&genre))));
    w.keys("right");
    let first = w.get(|s| s.state.list[0]);
    assert_eq!(w.get(|s| s.spots.at()), Some((front::WALL, first)));
    w.keys("enter");
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, first));
    w.keys("escape");
    w.at(View::Home, true, Page::Films);
    assert!(w.get(|s| s.state.only.is_some()), "the page is as it was left");
    assert_eq!(w.get(|s| s.spots.at()), Some((front::WALL, first)));
    // One step back at a time: the poster that stands out, the genre, the page.
    w.keys("escape escape");
    assert_eq!(w.get(|s| (s.state.only.clone(), s.state.list.len())), (None, all));
    w.click("years");
    w.click("choice-1");
    let from = w.get(|s| s.state.only.clone().unwrap().decade.unwrap());
    assert!(w.get(|s| kept(s, &|t| (from..from + 10).contains(&t.year))));
    w.click("years");
    w.click("choice-0");
    w.click("unseen");
    assert!(w.get(|s| kept(s, &|t| !t.seen && t.progress == 0.)));
    w.click("unseen");
    w.click("sort");
    w.click("choice-2");
    assert!(w.get(|s| s.state.list.is_sorted_by(|&a, &b| s.library.titles[a].year >= s.library.titles[b].year)));
    // A list that is open closes first.
    w.click("sort");
    w.keys("escape");
    w.at(View::Home, true, Page::Films);
    w.keys("escape");
    w.at(View::Home, false, Page::Home);
}

#[gpui::test]
fn a_title_opens_and_is_rated(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    let title = w.get(|s| s.home.resume[0]);
    let id = w.get(|s| s.library.titles[title].silo.clone().unwrap());
    w.click("go-movies");
    w.screen.update_in(w.cx, |s, window, cx| s.open_title(title, window, cx));
    w.until("the page is read", |s| s.page.sheet.id == s.library.titles[title].id);
    w.screen.update(w.cx, |s, cx| s.rate(7, cx));
    let rated = |w: &Walk| w.wait.block_on(w.client.item(&id)).unwrap()["user_rating"].as_u64();
    let started = Instant::now();
    while rated(&w).is_none() {
        assert!(started.elapsed() < Duration::from_secs(20), "the server never knew");
        w.pass();
    }
    w.until("the rating shows", |s| s.library.titles[title].rated == 7);
    w.keys("down");
    assert!(w.get(|s| s.spots.at().is_some()), "the arrows reach the buttons");
    w.keys("end");
    assert!(w.get(|s| s.page.scroll.offset().y < px(0.)), "the page scrolls");
    // One step back at a time.
    w.keys("escape");
    assert_eq!(w.get(|s| (s.state.view, s.spots.at())), (View::Title, None));
    w.keys("escape");
    w.at(View::Home, true, Page::Films);
}

#[gpui::test]
fn every_collection_shows_its_titles(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.click("go-collections");
    // They still move while the library is read, so each one is found again by its key.
    w.until("those of the server are there", |s| s.home.collections[0].server);
    let mut seen = std::collections::HashSet::new();
    for _ in 0..60 {
        let Some(k) = w.get(|s| s.home.collections.iter().position(|c| !seen.contains(&c.key))) else { break };
        w.screen.update(w.cx, |s, cx| {
            s.front.shelves.set_offset(gpui::point(px(0.), px(-(k as f32 / 4.).floor() * 250.)));
            cx.notify();
        });
        w.pass();
        w.click(&format!("collection-{k}"));
        let (key, same) = w.get(|s| {
            let open = &s.home.collections[s.state.collection.unwrap()];
            (open.key.clone(), open.titles == s.state.list && !open.titles.is_empty())
        });
        assert!(same, "{key} shows its titles");
        seen.insert(key);
        w.click("leave");
        assert!(w.get(|s| s.state.collection.is_none() && s.spots.at().is_some_and(|at| at.0 == "collection")));
    }
    assert!(w.get(|s| s.home.collections.iter().all(|c| seen.contains(&c.key))));
    // The same with the keyboard, to a title and back.
    w.click("go-collections");
    w.keys("down right enter");
    assert_eq!(w.get(|s| s.state.collection), Some(1));
    w.keys("right enter");
    let first = w.get(|s| s.home.collections[1].titles[0]);
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, first));
    w.keys("escape");
    w.at(View::Home, true, Page::Collections);
    assert_eq!(w.get(|s| s.state.collection), Some(1));
    w.keys("escape escape");
    assert_eq!(w.get(|s| s.state.collection), None);
    w.keys("escape escape");
    w.at(View::Home, false, Page::Home);
}

#[gpui::test]
fn seasons_are_chosen_and_asked_for(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    let sent = |w: &Walk| w.mock.log().iter().filter(|l| l.method == "POST" && l.path.ends_with("/requests")).count();
    w.click("go-requests");
    w.until("the suggestions are there", |s| s.asks.count() > 3);
    // The first one is a series of the library that lacks its last season.
    w.click("ask-0");
    w.click("season-2");
    w.click("send-request");
    assert_eq!(sent(&w), 0, "nothing is chosen");
    w.click("season-2");
    w.click("season-0");
    w.click("send-request");
    w.until("the request is on its way", |s| s.home.requests.iter().any(|r| r.name.ends_with("saison 3")));
    assert_eq!(sent(&w), 1);
    // Its card says so for a moment, then leaves.
    w.until("the card has gone", |s| !s.asks.described());
    // Asked for once.
    w.click("ask-0");
    w.click("leave-request");
    w.keys("s e n t i n e l l e");
    w.until("the search answers", |s| s.asks.count() == 1);
    w.click("ask-0");
    w.until("the film is described", |s| s.asks.described());
    w.click("send-request");
    w.until("the film is on its way", |s| s.home.requests.iter().any(|r| r.name == "Sentinelle du marais"));
    w.until("its card has gone", |s| !s.asks.described());
    assert_eq!(sent(&w), 2);
    w.keys("escape");
    w.at(View::Home, true, Page::Requests);
    // With the keyboard, from the posters to what is done with one.
    w.until("the suggestions are back", |s| s.asks.count() > 3);
    w.keys("down right enter");
    assert_eq!(w.get(|s| s.spots.at()), Some(("ask", 1)));
    w.until("it is described", |s| s.asks.described());
    w.keys("escape");
    assert!(w.get(|s| !s.asks.described()));
    w.keys("escape");
    w.at(View::Home, true, Page::Requests);
    w.keys("escape");
    w.at(View::Home, false, Page::Home);
}

#[gpui::test]
fn a_request_is_followed_and_taken_back(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    let line = |s: &Screen, name: &str| s.home.requests.iter().position(|r| r.name.starts_with(name));
    let count = |w: &Walk, method: &str| {
        w.mock
            .log()
            .iter()
            .filter(|l| l.method == method && l.path.contains("/requests/req-") && l.status < 300)
            .count()
    };
    w.click("go-requests");
    w.until("the suggestions are there", |s| s.asks.count() > 3);
    // One waits for approval, the other downloads.
    let (waits, loads) = w.get(|s| {
        let find = |leave| s.home.requests.iter().find(|r| r.leave == leave).unwrap().name.clone();
        (find(Leave::Cancel), find(Leave::Hide { sent: true }))
    });
    let done = |s: &Screen, name: &str| line(s, name).and_then(|k| s.home.requests[k].done).unwrap_or(0.);
    let before = w.get(|s| done(s, &loads));
    let loading = loads.clone();
    w.until("the download moves without being asked", move |s| done(s, &loading) > before);
    // Taken off the list, and put back.
    let k = w.get(|s| line(s, &loads).unwrap());
    w.click(&format!("waiting-{k}"));
    w.click("drop-request");
    w.until("it is off the list", |s| s.home.hidden == 1 && s.asks.opened.is_none());
    assert_eq!(count(&w, "DELETE") + count(&w, "POST"), 0, "the server is not told");
    w.click("show-removed");
    let loading = loads.clone();
    w.until("it is back", move |s| s.home.hidden == 0 && line(s, &loading).is_some());
    // Cancelled on the server.
    let k = w.get(|s| line(s, &waits).unwrap());
    w.click(&format!("waiting-{k}"));
    w.click("drop-request");
    let waiting = waits.clone();
    w.until("it is cancelled", move |s| line(s, &waiting).is_none());
    assert_eq!(count(&w, "POST"), 1);
    // One that failed is asked for again, and the old one goes.
    assert!(w.mock.settle(loads.split(", ").next().unwrap(), "failed"));
    w.until("it failed", |s| s.home.requests[0].stage == Stage::Trouble);
    w.click("waiting-0");
    w.click("request-again");
    w.until("it is asked for again", |s| !s.asks.acting && s.home.requests.iter().all(|r| r.stage != Stage::Trouble));
    assert_eq!(count(&w, "DELETE"), 1);
    assert!(w.get(|s| line(s, &loads).is_some()));
}

#[gpui::test]
fn the_search_goes_everywhere(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.keys("ctrl-k");
    w.at(View::Find, false, Page::Home);
    w.keys("p e t i t e");
    let title = w.get(|s| s.library.titles.iter().position(|t| t.title == "Petite Ourse").unwrap());
    w.until("the picture follows", |s| s.state.current == title);
    w.keys("enter");
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, title));
    w.keys("escape");
    w.at(View::Home, false, Page::Home);
    // By typing, from anywhere.
    w.keys("d e m a n d e s enter");
    w.at(View::Home, true, Page::Requests);
    w.keys("escape");
    w.keys("z z q q enter");
    w.at(View::Home, true, Page::Requests);
    w.until("the search is about it", |s| s.asks.count() == 0);
    w.keys("escape escape");
    w.at(View::Home, false, Page::Home);
    w.keys("h a s a r d enter");
    w.at(View::Title, false, Page::Home);
    w.keys("escape");
    // The name of a director leads to what they made.
    let maker = w.get(|s| s.library.makers(library::Section::Films)[0].0.clone());
    w.keys("ctrl-k");
    w.cx.simulate_input(&maker);
    w.pass();
    let k = w.get(|s| s.find.names().iter().position(|name| *name == maker).unwrap());
    w.click(&format!("hit-{k}"));
    w.at(View::Home, true, Page::Films);
    assert_eq!(w.get(|s| s.state.only.clone().and_then(|only| only.maker)), Some(maker));
    w.keys("escape escape");
    w.at(View::Home, false, Page::Home);
    w.keys("c h a n g e r enter");
    assert_eq!(w.get(|s| s.state.view), View::Hello);
}

#[gpui::test]
fn every_setting_does_something(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.click("go-settings");
    w.click("section-0");
    w.toggles("Reprendre là où je me suis arrêté", |s| s.resume);
    w.toggles("Passer les génériques de début", |s| s.skip_intros);
    w.toggles("Continuer quand Bunker est réduit", |s| s.small);
    w.choices("next", 3, |s| s.next);
    w.choices("quality", 4, |s| s.quality.clone());
    w.toggles("Animer l’image des titres", |s| s.animate);
    w.click("section-1");
    w.choices("shape", 3, |s| (s.fill, s.stretch));
    w.choices("deinterlace", 3, |s| s.deinterlace);
    w.click("section-2");
    w.toggles("raw", |s| s.passthrough);
    w.toggles("night", |s| s.night);
    w.toggles("voices", |s| s.voices);
    w.choices("language", 2, |s| s.audio.clone());
    w.until("the server knows the language", |s| s.settings_page.settled());
    assert_eq!(w.known(AUDIO_LANGUAGE), "fr");
    w.click("section-3");
    w.steps("sub-size", |s| s.style.size);
    w.choices("sub-font", 4, |s| s.style.font);
    w.choices("sub-color", 5, |s| s.style.color);
    w.click("sub-edge-2");
    w.steps("sub-back", |s| s.style.back);
    w.choices("sub-edge", 4, |s| s.style.edge);
    w.choices("show", 3, |s| s.subtitles);
    w.until("the server knows the subtitles", |s| s.settings_page.settled());
    assert_eq!(w.known(SUBTITLE_MODE), Show::ALL[2].mode());
    w.click("section-5");
    // Last on the reduced ones, without which this test would wait for springs.
    w.choices("motion", 2, |s| s.reduced);
    w.choices("zoom", 3, |s| s.size);
    for scheme in ui::Scheme::ALL.into_iter().rev() {
        w.click(&format!("scheme-{}", scheme.id()));
        assert_eq!(w.get(|s| s.settings.scheme()), scheme);
    }
    for (id, mode) in [("mode-auto", Mode::Auto), ("mode-light", Mode::Light), ("mode-dark", Mode::Dark)] {
        w.click(id);
        assert_eq!(w.get(|s| s.settings.mode), mode);
        assert_eq!(ui::night::worn().bg, ui::Scheme::Bunker.palette(mode == Mode::Light).bg);
    }
    let wide = w.get(|s| s.motion.frame.w);
    assert!((wide - 1440. / 1.15).abs() < 1., "{wide}");
    w.click("section-8");
    w.toggles("Prévenir des arrivées et des nouveaux épisodes", |s| s.notify);
    w.toggles("30 minutes avant", |s| s.ahead.contains(&30));
    w.toggles("10 minutes avant", |s| s.ahead.contains(&10));
    w.toggles("5 minutes avant", |s| s.ahead.contains(&5));
    w.toggles("Au début du match", |s| s.ahead.contains(&0));
    w.toggles("Prévenir avant les matchs de mes équipes", |s| s.matches);
    w.click("section-6");
    w.click("section-7");
    w.toggles("Vérifier les mises à jour", |s| s.updates);
    assert!(w.cx.debug_bounds("update-dot").is_none());
    w.cx.update(|window, cx| {
        cx.set_global(crate::update::Update::Out("9.0.0".into()));
        window.refresh();
    });
    w.pass();
    assert!(w.cx.debug_bounds("update-dot").is_some());
    w.click("get-update");
    w.click("report-problem");
    let form = w.cx.opened_url().unwrap();
    assert!(form.contains("template=bug.yml&version=") && !form.contains("logs="), "{form}");
    // Built by hand, as here, there is no package to update.
    assert!(w.cx.debug_bounds("install-update").is_none());
    w.screen.update(w.cx, |s, cx| {
        s.settings_page.way = crate::update::Way::Package;
        cx.notify();
    });
    w.pass();
    assert!(w.cx.debug_bounds("install-update").is_some());
    // Written, and read again as they are.
    let file = w.get(|s| s.backend.as_ref().unwrap().settings_file());
    w.until("the settings are written", move |s| {
        serde_json::to_value(Settings::load(&file)).unwrap() == serde_json::to_value(&s.settings).unwrap()
    });
}

#[gpui::test]
fn only_what_can_be_a_fault_of_the_app_is_reported(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.screen.update(w.cx, |s, cx| s.silo_failed("It failed.", &silo::Error::Offline, cx));
    w.until("it is said", |s| s.trouble.is_some());
    assert!(w.cx.debug_bounds("report").is_none());
    let error = silo::Error::Refused { status: 500, kind: "busy".into(), detail: "secret".into(), retry_after: None };
    w.screen.update(w.cx, |s, cx| s.silo_failed("It failed.", &error, cx));
    w.click("report");
    let form = w.cx.opened_url().unwrap();
    assert!(form.contains("logs=Bunker+said%3A+It+failed.%0ACode%3A+Silo+500+busy"), "{form}");
    assert!(!form.contains("secret"), "{form}");
}

#[gpui::test]
fn the_account_can_be_left(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.click("go-settings");
    w.click("section-4");
    w.click("change-profile");
    assert_eq!(w.get(|s| s.state.view), View::Hello);
    w.keys("escape");
    w.at(View::Home, true, Page::Settings);
    w.screen.update(w.cx, |s, _| s.left = Some(("a-film".into(), 2400.)));
    w.click("sign-out");
    assert_eq!(w.get(|s| s.state.view), View::Home, "it asks first");
    w.click("sign-out");
    w.until("the account is forgotten", |s| s.backend.as_ref().unwrap().account.is_none());
    assert!(w.get(|s| s.left.is_none()), "the next viewer would start where this one stopped");
    assert!(!w.root.join("session.json").exists());
    assert!(w.wait.block_on(w.client.profiles()).is_err(), "the session still works");
    // A video opened from elsewhere does not wait for a server, and does not choose to do without.
    let nowhere = w.root.join("nowhere.mkv");
    w.screen.update_in(w.cx, |s, window, cx| s.open_paths(&[nowhere], window, cx));
    w.at(View::Home, false, Page::Home);
    w.until("the question comes back", |s| s.state.view == View::Hello);
    assert!(!w.root.join("data/account.json").exists() && !w.root.join("account.json").exists());
}

#[gpui::test]
fn a_film_is_kept_and_plays_without_the_server(cx: &mut TestAppContext) {
    let media = std::env::temp_dir().join(format!("bunker-walk-media-{}", std::process::id()));
    std::fs::create_dir_all(&media).unwrap();
    for name in ["h264-4k24.mkv", "hevc10-4k24.mkv"] {
        std::fs::write(media.join(name), vec![7; 300_000]).unwrap();
    }
    let mut w = Walk::start_with(Options { media_dir: media.clone(), ..Default::default() }, cx);
    w.until("copies are allowed", |s| s.keeps);
    let title = w.get(|s| s.library.titles.iter().position(|t| !t.is_series() && !t.here && t.silo.is_some()).unwrap());
    let id = w.get(|s| s.library.titles[title].silo.clone().unwrap());
    w.screen.update_in(w.cx, |s, window, cx| s.open_title(title, window, cx));
    w.until("the page is read", |s| s.page.sheet.id == s.library.titles[title].id);
    w.click("keep");
    let copy = |s: &Screen| s.library.kept.iter().find(|k| k.id == id).and_then(|k| k.path.clone());
    w.until("the copy is whole", |s| copy(s).is_some() && s.library.titles[title].here);
    let file = w.get(copy).unwrap();
    assert!(file.starts_with(&w.root));
    // Without the server the film is still there to play, from its copy.
    w.screen.update(w.cx, |s, _| s.offline = true);
    assert!(w.get(|s| s.playable(&s.library.titles[title])));
    assert_eq!(w.get(|s| s.what(title).unwrap().file), Some(file.clone()));
    w.screen.update(w.cx, |s, _| s.offline = false);
    w.screen.update_in(w.cx, |s, window, cx| s.go(Page::ThisPc, window, cx));
    w.pass();
    w.click("pc-tabs-1");
    w.click("copy-0");
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, title));
    w.click("keep");
    w.until("the copy is gone", |s| !s.library.kept.iter().any(|k| k.id == id) && !s.library.titles[title].here);
    assert!(!file.exists());
    _ = std::fs::remove_dir_all(media);
}

#[gpui::test]
fn the_files_of_this_pc_join_the_library(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    let known = w.get(|s| {
        let film = |t: &&library::Title| !t.is_series() && t.silo.is_some() && t.year > 0 && !t.here;
        s.library.titles.iter().find(film).map(|t| (t.id.clone(), t.title.clone(), t.year)).unwrap()
    });
    let folder = w.root.join("videos");
    std::fs::create_dir_all(&folder).unwrap();
    let film = folder.join(format!("{} ({}).mkv", known.1, known.2));
    let odd = folder.join("VID_20261224_193012.mp4");
    for path in [&film, &odd] {
        std::fs::write(path, b"not a video").unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::options().write(true).open(path).unwrap().set_modified(old).unwrap();
    }
    w.screen.update_in(w.cx, |s, window, cx| s.open_paths(std::slice::from_ref(&folder), window, cx));
    w.until("the files are listed", |s| s.local.names().len() == 2 && !s.local.scanning);
    w.screen.update_in(w.cx, |s, window, cx| s.go(Page::ThisPc, window, cx));
    w.pass();
    // The film of the server is the one of this PC.
    let title = w.get(|s| s.library.find(&known.0).unwrap());
    assert_eq!(w.get(|s| s.library.titles[title].file.clone()), Some(film.clone()));
    w.click("file-0");
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, title));
    w.keys("escape");
    // The other one is matched by hand, with a title that nobody else knows.
    assert_eq!(w.get(|s| s.local.names()[1].clone()), None);
    w.click("match-1");
    w.cx.simulate_input("Noel chez Mamie");
    w.pass();
    w.click("match-hit-0");
    w.until("the match is kept", |s| s.local.names().contains(&Some("Noel chez Mamie".into())));
    assert!(w.get(|s| s.library.titles.iter().any(|t| t.title == "Noel chez Mamie" && t.here)));
    // Forgetting the folder leaves the files where they are.
    w.screen.update_in(w.cx, |s, window, cx| s.set(|s| s.folders.clear(), window, cx));
    w.get(|s| s.backend.as_ref().unwrap().ask_pc(Ask::Folders(Vec::new())));
    w.until("the list is empty", |s| s.local.names().is_empty());
    assert!(film.exists() && odd.exists());
}

#[gpui::test]
fn the_titles_of_somebody_open_and_come_back(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    let film = w.get(|s| s.library.titles.iter().position(|t| !t.is_series() && t.silo.is_some()).unwrap());
    w.screen.update_in(w.cx, |s, window, cx| s.open_title(film, window, cx));
    w.until("who plays in it is known", |s| !s.page.sheet.cast.is_empty());
    w.screen.update(w.cx, |s, cx| {
        let who = s.page.sheet.cast[0].clone();
        s.open_person(who.id, who.name, who.photo, cx);
    });
    w.until("the titles are there", |s| !s.state.starring.is_empty());
    w.at(View::Home, true, Page::Person);
    let first = w.get(|s| s.state.starring[0]);
    w.keys("down enter");
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, first));
    w.keys("escape");
    w.at(View::Home, true, Page::Person);
    w.click("back");
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, film));
}

#[gpui::test]
fn the_arrows_reach_every_picture(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    // From the large picture to the lines under it, and into the page of a title.
    w.keys("down");
    assert_eq!(w.get(|s| s.spots.at()), Some(("hero", 0)));
    w.keys("right");
    assert_eq!(w.get(|s| s.spots.at()), Some(("hero", 1)));
    w.keys("down");
    let (group, title) = w.get(|s| s.spots.at()).unwrap();
    assert_eq!(group, "resume");
    w.keys("enter");
    assert_eq!(w.get(|s| (s.state.view, s.state.current)), (View::Title, title));
    w.keys("escape");
    w.at(View::Home, false, Page::Home);
    assert_eq!(w.get(|s| s.spots.at()), Some((group, title)), "the picture still stands out");
    w.keys("menu");
    assert!(w.get(|s| s.quick.is_some()));
    w.keys("escape");
    w.keys("down down down");
    assert!(w.get(|s| s.front.home.offset().y < px(0.)), "the page follows");
    // The pages of the menu, for a controller.
    w.screen.update_in(w.cx, |s, window, cx| s.turn_page(true, window, cx));
    w.at(View::Home, true, Page::Films);
    assert_eq!(w.get(Screen::place), crate::pad::Place::Library { corner: false });
    w.keys("down down end");
    let last = w.get(|s| *s.state.list.last().unwrap());
    assert_eq!(w.get(|s| s.spots.at()), Some((front::WALL, last)));
    assert!(w.cx.debug_bounds(format!("wall-{last}").leak()).is_some(), "it is on screen");
}

#[gpui::test]
fn tab_reaches_the_controls_and_the_arrows_give_the_keyboard_back(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.keys("ctrl-pagedown");
    w.at(View::Home, true, Page::Films);
    w.keys("ctrl-pageup");
    w.at(View::Home, false, Page::Home);
    // Every stop is on screen, and going round comes back to the first.
    let focused = |w: &mut Walk| w.cx.update(|window, cx| window.focused(cx));
    w.keys("tab");
    let first = focused(&mut w);
    assert!(first.is_some());
    let round = (1..80).find(|_| {
        w.keys("tab");
        focused(&mut w) == first
    });
    assert!(round.is_some_and(|n| n >= RAIL_STOPS), "{round:?}");
    w.keys("shift-tab right");
    assert!(w.screen.update_in(w.cx, |s, window, _| s.focus.is_focused(window)));
}

/// The entries of the main menu.
const RAIL_STOPS: usize = 8;

#[gpui::test]
fn a_poster_travels_to_its_page_and_back(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.click("go-movies");
    w.until("the wall is drawn", |s| s.state.list.len() > 3);
    w.screen.update_in(w.cx, |s, window, cx| s.set(|s| s.reduced = false, window, cx));
    let first = w.get(|s| s.state.list[0]);
    w.click(&format!("wall-{first}"));
    assert!(w.get(|s| s.hops_to_page()), "it leaves the wall");
    w.until("it is on the page", |s| s.hop.is_none());
    let place = w.get(|s| s.page_poster());
    w.click("back");
    assert!(w.get(|s| s.hops_to(("wall", first))), "it goes back to where it was");
    w.until("it is on the wall", |s| s.hop.is_none());
    w.at(View::Home, true, Page::Films);
    assert_eq!(place[2..], [210., 297.]);
    // Nothing travels for those who asked for that, also through their desktop.
    w.screen.update_in(w.cx, |s, window, cx| s.calm_down(true, window, cx));
    w.click(&format!("wall-{first}"));
    assert!(w.get(|s| s.titled() && s.hop.is_none()));
}

const LIST: &str = "#EXTM3U\n\
    #EXTINF:-1 tvg-id=\"one\" group-title=\"News\",One\nhttp://127.0.0.1:1/1\n\
    #EXTINF:-1 tvg-id=\"two\" group-title=\"Sport\",Two\nhttp://127.0.0.1:1/2\n";

impl Walk<'_> {
    fn playlist(&self, name: &str) -> String {
        let file = self.root.join(name);
        std::fs::write(&file, LIST).unwrap();
        file.to_str().unwrap().to_owned()
    }

    fn types(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.pass();
    }

    fn lists(&mut self) -> Vec<String> {
        self.screen.read_with(self.cx, |s, cx| s.live.as_ref().map(|l| l.read(cx).names()).unwrap_or_default())
    }

    #[track_caller]
    fn lists_become(&mut self, names: &[&str]) {
        let started = Instant::now();
        while self.lists() != names {
            assert!(started.elapsed() < Duration::from_secs(20), "never: {names:?}, but {:?}", self.lists());
            self.pass();
        }
        self.pass();
    }

    /// From the first question to the profile.
    fn signs_in(&mut self) {
        let url = self.mock.url();
        self.types(&url);
        self.keys("enter");
        self.until("the server answers", |s| s.hello.step == hello::Step::Browser);
        self.click("setup-skip");
        self.types(mock_silo::USERNAME);
        self.keys("tab");
        self.types(mock_silo::PASSWORD);
        self.keys("enter");
        self.until("the profiles are there", |s| s.hello.step == hello::Step::Profiles);
        self.keys("enter");
        self.until("somebody is signed in", |s| s.setup.stage == SetupStage::More);
    }
}

#[gpui::test]
fn the_first_launch_sets_everything_up(cx: &mut TestAppContext) {
    let mut w = Walk::open(Options::default(), false, cx);
    w.until("the first question", |s| s.setup.on && s.state.view == View::Hello);
    w.signs_in();
    w.click("server-collections");
    assert!(!w.get(|s| s.settings.server_collections));
    w.click("server-collections");
    w.until("what the server has is known", |s| s.setup.requests.is_some() && s.setup.ratings.is_some());
    w.click("setup-main");
    w.until("the channels are asked for", |s| s.setup.stage == SetupStage::Tv);
    let file = w.playlist("list.m3u");
    w.pass();
    w.types(&file);
    w.keys("enter");
    w.until("the channels are there", |s| s.setup.stage == SetupStage::Found);
    w.click("setup-choose");
    assert!(w.cx.update(|_, cx| w.screen.read(cx).live.as_ref().unwrap().read(cx).is_choosing()));
    w.keys("escape");
    w.click("setup-main");
    w.click("scheme-gruvbox");
    w.click("mode-light");
    w.click("setup-main");
    assert_eq!(w.get(|s| s.setup.stage), SetupStage::Done);
    // One step again, and back.
    w.click("again-theme");
    w.click("mode-dark");
    w.click("setup-main");
    w.click("setup-main");
    w.at(View::Home, false, Page::Home);
    assert!(w.get(|s| !s.setup.on && !s.settings.setting_up && s.settings.scheme() == ui::Scheme::Gruvbox));
}

#[gpui::test]
fn the_setup_can_be_skipped(cx: &mut TestAppContext) {
    let mut w = Walk::open(Options::default(), false, cx);
    w.until("the first question", |s| s.setup.on && s.state.view == View::Hello);
    for stage in [SetupStage::Tv, SetupStage::Theme] {
        w.click("setup-skip");
        assert_eq!(w.get(|s| s.setup.stage), stage);
    }
    w.keys("escape");
    assert_eq!(w.get(|s| s.setup.stage), SetupStage::Tv);
    w.click("setup-skip");
    w.keys("enter enter");
    w.at(View::Home, false, Page::Home);
    assert!(w.get(|s| !s.setup.on));
}

#[gpui::test]
fn the_playlists_change_in_the_settings_and_everything_can_start_over(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.click("go-settings");
    w.click("section-4");
    w.until("the extras are known", |s| s.setup.requests.is_some());
    let (first, second) = (w.playlist("first.m3u"), w.playlist("second.m3u"));
    w.screen.update_in(w.cx, |s, window, cx| {
        let live = s.make_live(window, cx).unwrap();
        live.update(cx, |live, cx| live.open_form(window, cx));
    });
    w.pass();
    w.types(&first);
    w.keys("enter");
    w.lists_become(&[tr("Ma liste", "My playlist")]);
    let id = w.screen.read_with(w.cx, |s, cx| s.live.as_ref().unwrap().read(cx).listed()[0].id);
    // Changed: another file under the same playlist.
    let lower = |w: &mut Walk| {
        w.screen.update(w.cx, |s, cx| {
            s.settings_page.scroll.set_offset(gpui::point(px(0.), px(-4000.)));
            cx.notify();
        });
        w.pass();
        w.pass();
    };
    w.screen.update_in(w.cx, |s, window, cx| {
        s.live.clone().unwrap().update(cx, |live, cx| live.open_change(id, window, cx));
    });
    w.pass();
    w.click("add-link");
    w.types(&second);
    w.keys("enter");
    let started = Instant::now();
    while !w.screen.read_with(w.cx, |s, cx| s.live.as_ref().unwrap().read(cx).listed()[0].about.contains("second")) {
        assert!(started.elapsed() < Duration::from_secs(20), "the playlist never changes");
        w.pass();
    }
    // Starting over asks for the word.
    lower(&mut w);
    w.click("start-over");
    w.types("oui");
    w.keys("enter");
    assert!(w.get(|s| s.over.is_some() && s.is_known()));
    w.keys("escape");
    assert!(w.get(|s| s.over.is_none()));
    w.screen.update_in(w.cx, |s, window, cx| s.set(|s| s.scheme = "gruvbox".into(), window, cx));
    w.click("start-over");
    w.types(tr("SUPPRIMER", "DELETE"));
    w.click("over-delete");
    w.until("the account is forgotten", |s| s.backend.as_ref().unwrap().account.is_none());
    w.until("the setup is back", |s| s.setup.on && s.setup.stage == SetupStage::Silo && !s.hello.busy);
    assert!(w.get(|s| s.settings.scheme() == ui::Scheme::Bunker && s.settings.setting_up));
    assert!(w.lists().is_empty());
    assert!(!w.root.join("session.json").exists());
    w.click("setup-skip");
    w.until("there is no playlist left", |s| s.setup.stage == SetupStage::Tv);
    w.pass();
    assert!(w.lists().is_empty());
}

#[gpui::test]
fn another_server_waits_for_a_sign_in(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    w.click("go-settings");
    w.click("section-4");
    w.click("change-server");
    w.types(&w.mock.url());
    w.keys("enter");
    w.until("the server answers", |s| s.hello.step == hello::Step::Browser);
    w.keys("escape");
    w.at(View::Home, true, Page::Settings);
    assert!(w.get(|s| s.is_known()));
    assert!(w.wait.block_on(w.client.profiles()).is_ok(), "the session of before is over");
}

#[gpui::test]
fn the_views_fit_in_the_smallest_window(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    let list = w.playlist("list.m3u");
    w.click("go-live");
    w.click("first-playlist");
    w.types(&list);
    w.keys("enter");
    w.lists_become(&[tr("Ma liste", "My playlist")]);
    for wide in [828., 1000., 1100., 1200., 1300., 1440.] {
        w.cx.simulate_resize(size(px(wide), px(621.)));
        w.pass();
        let all = w.cx.update(|window, _| window.viewport_size().width);
        let of = |w: &mut Walk, name: &'static str| w.cx.debug_bounds(name).unwrap();
        let (last, lists) = (of(&mut w, "view-multi"), of(&mut w, "playlists"));
        assert!(last.right() <= all, "{wide}: {last:?}");
        assert!(lists.size.width >= px(60.) && lists.right() < of(&mut w, "refresh").left(), "{wide}: {lists:?}");
    }
}

#[gpui::test]
fn several_channels_share_the_page_once_they_are_allowed(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    let list = w.playlist("list.m3u");
    w.click("go-live");
    w.click("first-playlist");
    w.types(&list);
    w.keys("enter");
    w.lists_become(&[tr("Ma liste", "My playlist")]);
    let channels = |w: &mut Walk| {
        let kept = w.get(|s| s.settings.multi.channels.clone());
        kept.into_iter().map(|c| c.map(|c| c.name).unwrap_or_default()).collect::<Vec<_>>()
    };
    w.click("view-multi");
    assert_eq!(w.get(|s| s.settings.multiview), 0, "nothing plays side by side before the user says so");
    w.click("allow-2");
    assert_eq!(w.get(|s| (s.settings.multiview, s.settings.multi.layout.clone())), (2, "beside".into()));
    // All the channels, then one in each window.
    w.click("seat-add-1");
    w.click("group-1");
    w.click("choice-0");
    assert_eq!(channels(&mut w), ["", "One", "", ""]);
    w.click("choice-1");
    assert_eq!(channels(&mut w), ["Two", "One", "", ""]);
    w.click("stacked");
    assert_eq!(w.get(|s| s.settings.multi.layout.clone()), "stacked");
    assert_eq!(channels(&mut w), ["Two", "One", "", ""]);
    w.click("multi-clear");
    assert_eq!(channels(&mut w), ["", "", "", ""]);
    // Back to the groups, then to the cards.
    w.keys("escape escape");
    w.click("view-multi");
}

#[gpui::test]
fn matches_are_picked_for_the_multiview(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    let list = w.playlist("list.m3u");
    w.click("go-live");
    w.click("first-playlist");
    w.types(&list);
    w.keys("enter");
    w.lists_become(&[tr("Ma liste", "My playlist")]);
    let channels = |w: &mut Walk| {
        let kept = w.get(|s| s.settings.multi.channels.clone());
        kept.into_iter().map(|c| c.map(|c| c.name).unwrap_or_default()).collect::<Vec<_>>()
    };
    w.screen.update(w.cx, |s, cx| {
        let games: [(&str, &str, &[usize]); 5] =
            [("A", "B", &[0]), ("C", "D", &[1]), ("E", "F", &[]), ("G", "H", &[1, 0]), ("I", "J", &[1])];
        s.live.as_ref().unwrap().update(cx, |live, cx| live.open_sport_with(&games, cx));
    });
    w.pass();
    w.click("view-sport-multi");
    w.click("allow-2");
    w.click("pick-1");
    assert_eq!(channels(&mut w), ["Two", "", "", ""]);
    // The channel has other matches after this one.
    let marked = |w: &mut Walk| {
        w.screen.read_with(w.cx, |s, cx| {
            let live = s.live.as_ref().unwrap().read(cx);
            (0..5).filter(|k| live.marks(*k)).collect::<Vec<_>>()
        })
    };
    assert_eq!(marked(&mut w), [1]);
    // No channel has this one.
    w.click("pick-2");
    assert_eq!(channels(&mut w), ["Two", "", "", ""]);
    w.click("pick-0");
    assert_eq!(channels(&mut w), ["Two", "One", "", ""]);
    // More windows than were allowed, without the settings.
    w.click("grid");
    assert_eq!(w.get(|s| (s.settings.multiview, s.settings.multi.layout.clone())), (4, "grid".into()));
    w.click("multi-clear");
    w.click("pick-more-3");
    w.click("pick-3-1");
    assert_eq!(channels(&mut w), ["One", "", "", ""]);
    // Back to the matches, and from one of them to the multiview.
    w.keys("escape");
    w.click("game-1");
    w.click("beside-0-0");
    assert_eq!(channels(&mut w), ["One", "Two", "", ""]);
}

#[gpui::test]
fn a_channel_goes_on_in_a_small_window_until_there_are_several(cx: &mut TestAppContext) {
    let mut w = Walk::start(cx);
    let list = w.playlist("list.m3u");
    w.click("go-live");
    w.click("first-playlist");
    w.types(&list);
    w.keys("enter");
    w.lists_become(&[tr("Ma liste", "My playlist")]);
    w.screen.update_in(w.cx, |s, window, cx| {
        let live = s.live.clone().unwrap();
        live.update(cx, |live, cx| live.watch(0, window, cx));
    });
    w.keys("v");
    w.pass();
    assert_eq!(w.cx.update(|_, cx| cx.windows().len()), 2);
    w.click("go-movies");
    w.pass();
    assert_eq!(w.cx.update(|_, cx| cx.windows().len()), 2, "it does not need the page");
    w.click("go-live");
    w.click("view-multi");
    w.pass();
    assert_eq!(w.cx.update(|_, cx| cx.windows().len()), 1, "one player or several, never both");
}

impl Walk<'_> {
    /// Saves a backup from the settings, as the window that chooses a file would.
    fn backs_up(&mut self, logins: bool, file: &std::path::Path) {
        self.click("go-settings");
        self.click("section-4");
        self.screen.update(self.cx, |s, cx| {
            s.settings_page.scroll.set_offset(gpui::point(px(0.), px(-4000.)));
            cx.notify();
        });
        self.pass();
        self.click("backup-save");
        self.until("the backup is ready", |s| matches!(s.backup, Some(backup::Panel::Save { .. })));
        if !logins {
            self.click("backup-logins");
        }
        self.click("backup-do");
        let to = file.to_owned();
        self.cx.simulate_new_path_selection(|_| Some(to));
        self.until("it is saved", |s| matches!(s.backup, Some(backup::Panel::Said { .. })));
        self.click("backup-do");
        assert!(self.get(|s| s.backup.is_none()));
    }

    fn restores(&mut self, file: &std::path::Path) {
        self.screen.update_in(self.cx, |s, window, cx| s.open_backup(file, window, cx));
        self.until("what is in it shows", |s| matches!(s.backup, Some(backup::Panel::Restore { .. })));
        self.click("backup-do");
    }

    fn adds(&mut self, link: &str) {
        self.adds_from(feeds::Place::Web(tv::playlist::Address::new(link)));
    }

    fn adds_from(&mut self, place: feeds::Place) {
        self.screen.update_in(self.cx, |s, window, cx| {
            let live = s.make_live(window, cx).unwrap();
            let store = feeds::Store::open(&s.backend.as_ref().unwrap().channels_file()).unwrap();
            let origin = feeds::Origin::Playlist(place);
            store.add("Home", &origin).unwrap();
            live.update(cx, |live, cx| live.read_again(cx));
        });
        self.lists_become(&["Home"]);
    }
}

/// Live TV is not even open.
#[gpui::test]
fn a_playlist_that_is_out_of_date_is_read_again_by_itself(cx: &mut TestAppContext) {
    let file = std::env::temp_dir().join(format!("bunker-due-{}.m3u", std::process::id()));
    std::fs::write(&file, "#EXTM3U\n#EXTINF:-1,One\nhttp://127.0.0.1:1/1\n").unwrap();
    let mut w = Walk::start(cx);
    w.adds_from(feeds::Place::File(file.clone()));
    for _ in 0..200 {
        w.cx.executor().advance_clock(std::time::Duration::from_millis(500));
        w.pass();
        if w.screen.read_with(w.cx, |s, cx| s.live.as_ref().unwrap().read(cx).found().is_some()) {
            return std::fs::remove_file(&file).unwrap();
        }
    }
    panic!("nobody read it");
}

#[gpui::test]
fn a_backup_sets_up_a_new_pc(cx: &mut TestAppContext) {
    let file = std::env::temp_dir().join(format!("bunker-moves-{}.json", std::process::id()));
    {
        let mut old = Walk::start(cx);
        old.screen.update_in(old.cx, |s, window, cx| s.set(|s| s.scheme = "gruvbox".into(), window, cx));
        old.adds("http://127.0.0.1:1/get.php?password=s3cret");
        old.backs_up(false, &file);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("s3cret"));
        // Here the playlist keeps its link, and nobody is signed out.
        old.screen.update_in(old.cx, |s, window, cx| s.set(|s| s.scheme = "bunker".into(), window, cx));
        old.restores(&file);
        old.until("it is restored", |s| matches!(s.backup, Some(backup::Panel::Said { .. })));
        assert!(old.get(|s| s.is_known() && s.settings.scheme() == ui::Scheme::Gruvbox));
        old.lists_become(&["Home"]);
        assert!(old.screen.read_with(old.cx, |s, cx| s.live.as_ref().unwrap().read(cx).lacking().is_none()));
    }
    let mut w = Walk::open(Options::default(), false, cx);
    w.until("the first question", |s| s.setup.on && s.state.view == View::Hello);
    assert!(w.cx.debug_bounds("setup-restore").is_some());
    w.restores(&file);
    w.until("the sign-in is left", |s| s.backup.is_none() && s.setup.restored);
    assert!(w.get(|s| s.settings.scheme() == ui::Scheme::Gruvbox && s.settings.setting_up));
    assert!(w.screen.read_with(w.cx, |s, cx| s.hello.address.read(cx).text().starts_with("http://127.0.0.1:")));
    // The server of this test has another port.
    let url = w.mock.url();
    w.screen.update(w.cx, |s, cx| s.hello.address.update(cx, |field, cx| field.set_text("", cx)));
    w.types(&url);
    w.keys("enter");
    w.until("the server answers", |s| s.hello.step == hello::Step::Browser);
    w.click("setup-skip");
    w.types(mock_silo::USERNAME);
    w.keys("tab");
    w.types(mock_silo::PASSWORD);
    w.keys("enter");
    w.until("the profiles are there", |s| s.hello.step == hello::Step::Profiles);
    w.keys("enter");
    w.until("somebody is signed in", |s| s.setup.stage == SetupStage::More);
    w.click("setup-main");
    // Its link was left out of the file.
    w.until("the link is asked for", |s| s.setup.stage == SetupStage::Tv);
    let started = Instant::now();
    while !w.screen.read_with(w.cx, |s, cx| s.live.as_ref().unwrap().read(cx).has_form()) {
        assert!(started.elapsed() < Duration::from_secs(20), "the form never opens");
        w.pass();
    }
    let list = w.playlist("list.m3u");
    w.types(&list);
    w.keys("enter");
    w.until("the channels are there", |s| s.setup.stage == SetupStage::Found);
    w.click("setup-main");
    assert_eq!(w.get(|s| s.setup.stage), SetupStage::Done);
    w.click("setup-main");
    w.at(View::Home, false, Page::Home);
    assert_eq!(w.lists(), ["Home"]);
    std::fs::remove_file(&file).unwrap();
}
