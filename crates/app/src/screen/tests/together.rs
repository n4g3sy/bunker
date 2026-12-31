//! Watching with somebody else: the app and the made-up member of the fake server, in a real room of it. Only mpv is
//! missing, see [`Screen::play_on`].

use mock_silo::{DOUBLE, RoomsMode};
use serde_json::Value;

use super::*;
use crate::desktop::Remote;
use crate::play::{Refusal, Told};
use crate::screen::film::{Playing, Pretence, Sleep};
use crate::screen::player_menu::Panel;
use crate::state::Room;

const FILM: &str = "aiguilles";
/// Camille is in the middle of it.
const BEGUN: &str = "les-cartographes";
/// They never saw it.
const NEW: &str = "doline";
const SERIES: &str = "station-halley";
/// Nobody hears a gap smaller than this one.
const NEAR: f64 = 0.6;

struct Evening<'a> {
    w: Walk<'a>,
}

impl<'a> Evening<'a> {
    fn start(cx: &'a mut TestAppContext) -> Self {
        let mut w = Walk::start(cx);
        w.screen.update(w.cx, |s, _| s.pretends = Some(Pretence::Plays));
        w.until("rooms are offered", |s| s.together.can.open);
        Self { w }
    }

    /// The app hosts, the other one is there, and the film plays.
    fn hosting(cx: &'a mut TestAppContext) -> Self {
        let mut e = Self::start(cx);
        e.page();
        e.w.click("together");
        e.until("the room is open", |s| s.together.party.is_some());
        e.room("join", None);
        e.choose(tr("Lancer", "Start"));
        e.until("the film plays", |s| s.playing.as_ref().is_some_and(|p| p.shared && p.on));
        e.together();
        e
    }

    /// The other one hosts.
    fn visiting(cx: &'a mut TestAppContext) -> Self {
        let mut e = Self::invited(FILM, None, cx);
        e.until("its title is known", |s| s.together.party.as_ref().is_some_and(|p| p.title().is_some()));
        e.room("start", None);
        e.until("the film plays", |s| s.playing.as_ref().is_some_and(|p| p.shared && p.on));
        e.together();
        e
    }

    /// In the room of the other one, who is at this `share` of the film when it has started.
    fn invited(film: &str, share: Option<f64>, cx: &'a mut TestAppContext) -> Self {
        let mut e = Self::start(cx);
        let read = |s: &Screen| s.backend.as_ref().and_then(|b| b.db()?.place(BEGUN).ok()).is_some_and(|at| at > 0.);
        e.until("the places are read", read);
        let code = e.w.mock.foreign_room(film).unwrap();
        if let Some(share) = share {
            e.room("start", None);
            e.playing();
            let length = e.known(film).0["duration"].as_f64().unwrap();
            e.room("seek", Some((length * share).floor()));
            e.playing();
        }
        e.w.keys("ctrl-k");
        for letter in tr("rejoindre une", "join a").chars() {
            let key = if letter == ' ' { "space".to_owned() } else { letter.to_string() };
            e.w.keys(&key);
        }
        e.w.keys("enter");
        assert!(e.w.get(|s| s.state.view == View::Find), "the field asks for the code");
        for letter in code.to_lowercase().chars() {
            e.w.keys(&letter.to_string());
        }
        e.w.keys("enter");
        e.until("the code opens the room", |s| s.together.party.is_some() && s.state.view != View::Find);
        e
    }

    /// Waits until the room plays, whoever is in it.
    #[track_caller]
    fn playing(&mut self) {
        let started = Instant::now();
        while self.room("state", None)["playback_state"] != "playing" {
            assert!(started.elapsed() < Duration::from_secs(20), "it waits: {:#}", self.room("state", None));
            self.beat();
        }
    }

    /// What is known of a film: by the server, in its history, and here.
    fn known(&mut self, film: &str) -> (Value, usize, f64) {
        let ours = &self.w.mock.state()["profiles"][PROFILE];
        let plays = ours["history"].as_array().unwrap().iter().filter(|id| *id == film).count();
        let here = self.w.get(|s| s.backend.as_ref().unwrap().db().unwrap().place(film).unwrap());
        (ours["progress"][film].clone(), plays, here)
    }

    /// Waits until no stream is left on the server.
    #[track_caller]
    fn closed(&mut self) {
        let started = Instant::now();
        while self.w.mock.state()["playback_sessions"].as_array().is_none_or(|s| !s.is_empty()) {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "a stream stays open: {}",
                self.w.mock.state()["playback_sessions"]
            );
            self.beat();
        }
        self.pass(0.3);
    }

    /// With its trailer: the button of it moves those that come after, and a click would miss them.
    #[track_caller]
    fn page(&mut self) {
        self.page_of(FILM);
        self.until("its trailer is known", |s| s.page.ready && s.page.sheet.trailer.is_some());
    }

    fn page_of(&mut self, id: &str) -> usize {
        let title = self.w.get(|s| s.library.titles.iter().position(|t| t.silo.as_deref() == Some(id))).unwrap();
        self.act(|s, window, cx| s.open_title(title, window, cx));
        title
    }

    /// Whether the room still plays what it was playing, without this window.
    #[track_caller]
    fn they_go_on(&mut self, revision: &Value) {
        self.pass(1.);
        self.playing();
        let room = self.room("state", None);
        assert_eq!((&room["phase"], &room["selection_revision"]), (&Value::from("playing"), revision));
        assert!(self.w.get(|s| s.together.party.is_some()), "and we are still in it");
        self.pass(0.5);
        assert!(!self.member(DOUBLE).unwrap().1);
    }

    fn requests(&self, method: &str, path: &str) -> usize {
        self.w.mock.log().iter().filter(|l| l.method == method && l.path.contains(path)).count()
    }

    fn act<T>(&mut self, act: impl FnOnce(&mut Screen, &mut Window, &mut Context<Screen>) -> T) -> T {
        let done = self.w.screen.update_in(self.w.cx, act);
        self.beat();
        done
    }

    /// Lets the film, the app and the server go on a little.
    fn beat(&mut self) {
        self.w.screen.update_in(self.w.cx, |s, window, cx| s.play_on(window, cx));
        self.w.pass();
    }

    #[track_caller]
    fn until(&mut self, what: &str, done: impl Fn(&Screen) -> bool) {
        let started = Instant::now();
        while !self.w.get(&done) {
            assert!(started.elapsed() < Duration::from_secs(20), "never: {what}\n{:#}", self.room("state", None));
            self.beat();
        }
        self.beat();
    }

    fn pass(&mut self, seconds: f32) {
        let started = Instant::now();
        while started.elapsed().as_secs_f32() < seconds {
            self.beat();
        }
    }

    fn room(&mut self, act: &str, at: Option<f64>) -> Value {
        self.w.mock.room(act, at).unwrap()
    }

    fn see<T>(&mut self, read: impl FnOnce(&Playing) -> T) -> T {
        self.w.get(|s| read(s.playing.as_ref().unwrap()))
    }

    /// Where a member is and whether they are paused, as the room was told.
    fn member(&mut self, profile: &str) -> Option<(f64, bool)> {
        let room = self.room("state", None);
        let member = room["members"].as_array()?.iter().find(|m| m["profile_id"] == profile)?;
        Some((member["position"].as_f64()?, member["paused"].as_bool()?))
    }

    /// Waits until both are at the same place and do the same.
    #[track_caller]
    fn together(&mut self) {
        let started = Instant::now();
        loop {
            let (theirs, here) = (self.member(DOUBLE), self.see(|p| p.beside_others(Instant::now())));
            let same = |(at, paused): (f64, bool)| (at - here.position).abs() < NEAR && paused != here.on;
            if theirs.is_some_and(same) && !here.busy {
                return;
            }
            let waited = started.elapsed() < Duration::from_secs(20);
            assert!(waited, "apart: {theirs:?} and {here:?}\n{:#}", self.room("state", None));
            self.beat();
        }
    }

    /// Runs the line of the panel that has this name.
    #[track_caller]
    fn choose(&mut self, name: &str) {
        let names = self.lines();
        let k =
            names.iter().position(|n| n.starts_with(name)).unwrap_or_else(|| panic!("no line `{name}` in {names:?}"));
        self.w.click(&format!("line-{k}"));
    }

    fn lines(&mut self) -> Vec<String> {
        self.w.get(|s| s.company_lines().iter().map(|l| l.name().to_owned()).collect())
    }

    fn connected(&mut self) -> bool {
        let room = self.room("state", None);
        let member = room["members"].as_array().unwrap().iter().find(|m| m["profile_id"] == PROFILE);
        member.is_some_and(|m| m["connected"] == true)
    }

    /// We go to this share of the film, and it takes everyone there. Its length depends on the files of the server.
    #[track_caller]
    fn we_move(&mut self, share: f64) {
        let to = (self.see(Playing::duration) * share).floor();
        self.act(|s, _, cx| s.seek(to, cx));
        assert_eq!(self.see(Playing::position), to, "the line of time shows where we go");
        self.arrive(to);
    }

    #[track_caller]
    fn arrive(&mut self, to: f64) {
        self.until("we are there", |s| {
            let here = s.playing.as_ref().map(|p| p.beside_others(Instant::now()));
            here.is_some_and(|h| !h.busy && (to - 1. ..to + 5.).contains(&h.position))
        });
        self.together();
        assert!((self.member(DOUBLE).unwrap().0 - to).abs() < 5.);
    }
}

#[gpui::test]
fn nothing_shows_where_there_are_no_rooms(cx: &mut TestAppContext) {
    let mut e = Evening::start(cx);
    e.page();
    assert!(e.w.cx.debug_bounds("together").is_some());
    e.w.mock.set_rooms(RoomsMode::JoinOnly);
    e.act(|s, _, cx| s.read_rooms(cx));
    e.until("no room can be opened", |s| !s.together.can.open);
    assert!(e.w.cx.debug_bounds("together").is_none());
    assert_eq!(e.w.get(|s| s.film_keys().len()), 19);
    e.w.mock.set_rooms(RoomsMode::Off);
    e.act(|s, _, cx| s.read_rooms(cx));
    e.until("nor joined", |s| !s.together.can.join);
    assert_eq!(e.w.get(|s| s.film_keys().len()), 18);
}

#[gpui::test]
fn a_room_is_opened_from_a_title_and_everyone_plays_together(cx: &mut TestAppContext) {
    let mut e = Evening::hosting(cx);
    // Nothing is theirs until we say so.
    e.room("pause", None);
    e.w.keys("t");
    e.choose(tr("Mettre en pause", "Pause"));
    e.until("they may pause", |s| s.company_lines().iter().any(|l| l.name() == tr("Mettre en pause", "Pause")));
    e.pass(0.2);
    e.choose(tr("Avancer et reculer", "Move the film"));
    e.until("they may move", |s| s.together.party.as_ref().is_some_and(|p| p.sync.room.guests_can_seek));
    e.w.keys("escape");
    assert!(e.see(|p| p.on && p.menu.is_none()));
    // They pause, we play again.
    e.room("pause", None);
    e.until("their pause is ours", |s| s.playing.as_ref().is_some_and(|p| !p.on));
    e.together();
    e.w.keys("space");
    e.until("we both play", |s| s.playing.as_ref().is_some_and(|p| p.on));
    e.together();
    // We pause, they play again.
    e.w.keys("space");
    e.until("our pause is said to the room", |s| s.playing.as_ref().is_some_and(|p| !p.on));
    e.together();
    e.room("play", None);
    e.until("they play", |s| s.playing.as_ref().is_some_and(|p| p.on));
    e.together();
    // We move, then they do.
    e.we_move(0.5);
    let to = e.see(Playing::duration) * 0.25;
    e.room("seek", Some(to));
    e.arrive(to);
    // What the room does is not said again to the room.
    let before = e.room("state", None)["selection_revision"].clone();
    e.pass(1.5);
    e.together();
    assert_eq!(e.room("state", None)["selection_revision"], before);
    assert!(e.see(|p| p.on));
}

#[gpui::test]
fn who_has_no_data_is_waited_for(cx: &mut TestAppContext) {
    let mut e = Evening::hosting(cx);
    e.room("stall", None);
    e.until("we wait for them", |s| s.playing.as_ref().is_some_and(|p| !p.on));
    let text = e.w.get(|s| s.playing.as_ref().and_then(|p| s.company_text(p)));
    assert!(text.is_some_and(|t| t.contains("Noé")));
    // Moving while they load moves them too.
    let to = e.see(Playing::duration) * 0.5;
    e.act(|s, _, cx| s.seek(to, cx));
    e.pass(0.5);
    assert!(e.see(|p| !p.on), "still without them");
    e.room("recover", None);
    e.until("and go on with them", |s| s.playing.as_ref().is_some_and(|p| p.on));
    e.arrive(to);
}

#[gpui::test]
fn they_wait_for_us(cx: &mut TestAppContext) {
    let mut e = Evening::hosting(cx);
    e.act(|s, _, _| s.pretends = Some(Pretence::Dry));
    let started = Instant::now();
    while !e.member(DOUBLE).unwrap().1 {
        assert!(started.elapsed() < Duration::from_secs(20), "they go on without us");
        e.beat();
    }
    e.act(|s, _, _| s.pretends = Some(Pretence::Plays));
    e.until("we go on", |s| s.playing.as_ref().is_some_and(|p| p.on && p.seeking().is_none()));
    e.together();
}

#[gpui::test]
fn a_guest_does_what_the_host_allows(cx: &mut TestAppContext) {
    let mut e = Evening::visiting(cx);
    e.w.keys("space");
    assert!(e.see(|p| p.on && p.flash.as_ref().is_some_and(|f| f.text.contains("Noé"))));
    let before = e.see(Playing::position);
    e.act(|s, _, cx| s.seek(before + 60., cx));
    e.pass(0.5);
    e.together();
    assert!(e.see(Playing::position) < before + 5.);
    // Neither another film nor another speed.
    e.act(|s, _, cx| s.set_speed(150, cx));
    assert_eq!(e.see(|p| p.speed), 100);
    e.room("guests", None);
    e.until("we may", |s| s.together.party.as_ref().is_some_and(|p| p.sync.room.self_can_seek));
    e.w.keys("space");
    e.until("we pause everyone", |s| s.playing.as_ref().is_some_and(|p| !p.on));
    e.together();
    e.we_move(0.5);
}

#[gpui::test]
fn a_guest_leaves_and_goes_on_alone(cx: &mut TestAppContext) {
    let mut e = Evening::visiting(cx);
    // The way back keeps the film, and the room.
    e.w.keys("escape");
    assert!(e.w.get(|s| s.state.mini && s.playing.as_ref().is_some_and(|p| p.shared)));
    e.together();
    e.w.click("company-head");
    e.until("the panel is open", |s| s.state.room == Room::Open);
    e.choose(tr("Quitter la séance", "Leave the session"));
    assert!(e.w.get(|s| s.together.party.is_none() && s.playing.as_ref().is_some_and(|p| !p.shared && p.on)));
    let started = Instant::now();
    while e.connected() {
        assert!(started.elapsed() < Duration::from_secs(20), "the room keeps us");
        e.beat();
    }
    let to = e.see(Playing::duration) * 0.5;
    e.act(|s, _, cx| s.seek(to, cx));
    assert!(e.see(|p| p.seeking() == Some(to) || p.position() >= to), "the film is ours again");
}

#[gpui::test]
fn a_lost_connection_is_found_again(cx: &mut TestAppContext) {
    let mut e = Evening::hosting(cx);
    e.room("cut", None);
    e.until("the room is lost", |s| s.together.party.as_ref().is_some_and(|p| !p.sync.linked));
    assert!(e.see(|p| p.on), "the film goes on");
    e.until("and found", |s| s.together.party.as_ref().is_some_and(|p| p.sync.linked));
    e.together();
    e.room("guests", None);
    e.room("pause", None);
    e.until("they are heard again", |s| s.playing.as_ref().is_some_and(|p| !p.on));
    e.together();
}

#[gpui::test]
fn another_quality_comes_back_to_the_others(cx: &mut TestAppContext) {
    let mut e = Evening::hosting(cx);
    let label = e.see(|p| p.load.as_ref().and_then(|l| l.qualities.last()).map(|q| q.label.clone())).unwrap();
    e.act(|s, _, cx| s.choose_quality(label, cx));
    e.until("the stream is another one", |s| s.playing.as_ref().is_some_and(|p| p.converted() && p.on));
    e.together();
    // A place this stream does not have is another stream.
    e.we_move(0.7);
}

#[gpui::test]
fn the_end_leads_back_to_the_panel(cx: &mut TestAppContext) {
    let mut e = Evening::hosting(cx);
    let end = e.see(Playing::duration);
    e.act(|s, _, cx| s.seek(end - 3., cx));
    e.until("the film is over", |s| s.playing.is_none());
    e.w.at(View::Title, false, Page::Home);
    assert!(e.w.get(|s| s.together.party.is_some() && s.state.room == Room::Open));
    // And again.
    e.choose(tr("Lancer", "Start"));
    e.until("it starts again", |s| s.playing.as_ref().is_some_and(|p| p.shared && p.on));
    e.together();
}

#[gpui::test]
fn the_host_stops_and_starts_where_everyone_was(cx: &mut TestAppContext) {
    let mut e = Evening::hosting(cx);
    e.we_move(0.5);
    let left = e.see(Playing::position);
    e.w.keys("t");
    assert_eq!(e.see(|p| p.menu), Some(Panel::Company));
    e.choose(tr("Arrêter le film", "Stop the film"));
    e.until("everyone is back", |s| s.playing.is_none() && s.state.room == Room::Open);
    e.choose(tr("Reprendre à", "Resume at"));
    e.until("the film goes on", |s| s.playing.as_ref().is_some_and(|p| p.shared && p.on));
    e.together();
    assert!(e.see(Playing::position) > left - 2.);
    // The room ends under the film: it goes on for us.
    e.w.mock.room("close", None);
    e.until("the room is over", |s| s.together.party.is_none());
    assert!(e.see(|p| p.on && !p.shared));
}

#[gpui::test]
fn sleep_and_another_profile_leave_the_room(cx: &mut TestAppContext) {
    let mut e = Evening::visiting(cx);
    e.act(|s, _, cx| s.sleep(Some(Sleep::At(Instant::now())), cx));
    e.act(|s, window, cx| s.second(window, cx));
    e.pass(0.3);
    assert!(e.w.get(|s| s.together.party.is_none()));
    assert!(e.see(|p| !p.on));
    assert!(!e.member(DOUBLE).unwrap().1, "the others go on");
}

#[gpui::test]
fn who_signs_out_ends_their_room(cx: &mut TestAppContext) {
    let mut e = Evening::hosting(cx);
    e.act(|s, window, cx| s.sign_out(window, cx));
    assert!(e.w.get(|s| s.together.party.is_none() && s.playing.is_none() && s.state.room == Room::None));
    let started = Instant::now();
    while e.w.mock.room("state", None).is_some() {
        assert!(started.elapsed() < Duration::from_secs(20), "the room stays");
        e.beat();
    }
}

#[gpui::test]
fn what_others_only_crossed_was_not_watched(cx: &mut TestAppContext) {
    let mut e = Evening::invited(BEGUN, None, cx);
    let before = e.known(BEGUN);
    e.room("start", None);
    e.until("the film plays", |s| s.playing.as_ref().is_some_and(|p| p.shared && p.on));
    let length = e.see(Playing::duration);
    for share in [0.95, 0.1] {
        e.room("seek", Some((length * share).floor()));
        e.arrive((length * share).floor());
        e.pass(1.5);
    }
    assert_eq!(e.known(BEGUN), before, "while it plays");
    e.act(|s, _, cx| s.leave_room(cx));
    e.act(|s, window, cx| s.quit_film(window, cx));
    e.closed();
    assert_eq!(e.known(BEGUN), before, "once it is left");
}

#[gpui::test]
fn who_saw_nothing_keeps_their_place(cx: &mut TestAppContext) {
    // The others are close to the end.
    let mut e = Evening::invited(BEGUN, Some(0.93), cx);
    let before = e.known(BEGUN);
    // Nothing comes: the film is left before its first picture.
    e.act(|s, _, _| s.pretends = Some(Pretence::Dry));
    e.until("the film opens", |s| s.playing.as_ref().is_some_and(|p| p.shared && p.load.is_some()));
    let (at, length) = e.see(|p| (p.position(), p.duration()));
    assert!((length * 0.9..length).contains(&at), "at {at} of {length}: {:#}", e.room("state", None));
    e.pass(0.5);
    e.act(|s, _, cx| s.leave_room(cx));
    e.act(|s, window, cx| s.quit_film(window, cx));
    e.closed();
    assert_eq!(e.known(BEGUN), before);
}

#[gpui::test]
fn the_end_that_was_watched_counts(cx: &mut TestAppContext) {
    let mut e = Evening::invited(NEW, None, cx);
    e.room("start", None);
    e.until("the film plays", |s| s.playing.as_ref().is_some_and(|p| p.shared && p.on));
    let end = e.see(Playing::duration);
    e.room("seek", Some((end - 13.).floor()));
    e.until("the film is over", |s| s.playing.is_none());
    e.closed();
    let (there, plays, _) = e.known(NEW);
    assert_eq!((&there["completed"], plays), (&Value::Bool(true), 1));
    assert_eq!(e.w.get(|s| s.left.clone()), Some((NEW.to_owned(), 0.)), "nothing to go back to");
}

#[gpui::test]
fn what_fails_here_does_not_stop_the_others(cx: &mut TestAppContext) {
    let mut e = Evening::hosting(cx);
    let revision = e.room("state", None)["selection_revision"].clone();
    e.act(|s, window, cx| s.answer(Told::Refused(Refusal::Other), window, cx));
    assert!(e.w.get(|s| s.playing.is_none()));
    e.they_go_on(&revision);
    // The way back is on the panel.
    e.act(|s, _, cx| s.unfold_company(cx));
    e.choose(tr("Revenir au film", "Back to the film"));
    e.until("the film is back", |s| s.playing.as_ref().is_some_and(|p| p.shared && p.on));
    e.together();
    e.act(|s, window, cx| s.remote(Remote::Stop, window, cx));
    assert!(e.w.get(|s| s.playing.is_none()));
    e.they_go_on(&revision);
}

#[gpui::test]
fn a_file_of_this_pc_plays_outside_the_room(cx: &mut TestAppContext) {
    let mut e = Evening::hosting(cx);
    let revision = e.room("state", None)["selection_revision"].clone();
    let known = e.w.get(|s| {
        let film = s.library.titles.iter().find(|t| t.silo.as_deref() == Some(NEW)).unwrap();
        format!("{} ({}).mkv", film.title, film.year)
    });
    let folder = e.w.root.join("videos");
    std::fs::create_dir_all(&folder).unwrap();
    let files = [folder.join(known), folder.join("Noel chez Mamie (2024).mkv")];
    for file in &files {
        std::fs::write(file, b"not a video").unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::options().write(true).open(file).unwrap().set_modified(old).unwrap();
    }
    e.act(|s, window, cx| s.open_paths(std::slice::from_ref(&folder), window, cx));
    e.until("the files are listed", |s| s.local.names().len() == 2 && !s.local.scanning);
    for file in &files {
        e.act(|s, window, cx| s.play_file(file, window, cx));
        assert!(e.see(|p| p.local() && !p.shared), "it plays, for us");
        e.they_go_on(&revision);
    }
    // Neither does its page take it to the room.
    e.act(|s, window, cx| s.quit_film(window, cx));
    assert!(e.w.get(|s| s.library.titles[s.state.current].silo.is_none()));
    e.act(|s, window, cx| s.watch(window, cx));
    assert!(e.see(|p| p.local() && !p.shared));
    e.they_go_on(&revision);
}

#[gpui::test]
fn the_countdown_plays_the_next_episode_for_us_alone(cx: &mut TestAppContext) {
    let mut e = Evening::start(cx);
    let series = e.page_of(SERIES);
    e.until("its episodes are read", |s| s.page.sheet.id == s.library.titles[series].id);
    e.act(|s, window, cx| s.watch(window, cx));
    e.until("the episode plays", |s| s.playing.as_ref().is_some_and(|p| p.load.is_some() && p.duration() > 0.));
    let first = e.see(|p| p.what.id.clone());
    e.act(|s, window, cx| s.show_company(window, cx));
    e.until("a room is open", |s| s.together.party.is_some());
    e.room("join", None);
    // Nobody is there yet: the host goes on alone.
    e.act(|s, window, cx| s.set_playing(true, window, cx));
    e.act(|s, window, cx| s.film_over(window, cx));
    assert!(e.w.get(|s| s.state.view == View::End));
    e.until("the next one plays", |s| s.playing.as_ref().is_some_and(|p| p.what.id != first && p.on));
    e.pass(1.);
    assert!(e.see(|p| !p.shared));
    let room = e.room("state", None);
    assert_eq!((&room["phase"], &room["selection_revision"]), (&Value::from("lobby"), &Value::from(0)));
}

#[gpui::test]
fn the_next_button_of_a_guest_does_nothing(cx: &mut TestAppContext) {
    let mut e = Evening::invited(&format!("{SERIES}:1:2"), Some(0.2), cx);
    e.until("the film plays", |s| s.playing.as_ref().is_some_and(|p| p.shared && p.on));
    e.together();
    e.until("its page is read", |s| s.page.sheet.id == s.library.titles[s.state.current].id);
    e.w.keys("escape");
    assert!(e.w.get(|s| s.state.mini));
    let before = e.see(|p| p.what.id.clone());
    e.act(|s, window, cx| s.remote(Remote::Next, window, cx));
    e.pass(0.5);
    assert!(e.w.get(|s| s.together.party.is_some() && s.state.mini));
    assert!(e.see(|p| p.shared && p.what.id == before));
}

#[gpui::test]
fn who_comes_late_opens_the_film_where_the_others_are(cx: &mut TestAppContext) {
    let mut e = Evening::start(cx);
    let code = e.w.mock.foreign_room(&format!("{SERIES}:1:2")).unwrap();
    e.room("start", None);
    e.playing();
    // It has played for a while, and its name comes after the clock of the server.
    e.w.mock.set_ahead(30.);
    e.w.mock.fail(&format!("/watch/{SERIES}:1:2"), 500, 1);
    e.act(|s, window, cx| s.join_room(silo::together::Invite::Code(code), window, cx));
    e.until("the film opens", |s| s.playing.as_ref().is_some_and(|p| p.shared));
    let (here, room) = (e.see(Playing::position), e.room("state", None)["position"].as_f64().unwrap());
    assert!(room > 25. && (here - room).abs() < 3., "{here} and not {room}");
}

#[gpui::test]
fn a_film_the_library_lacks_leaves_the_others_as_they_are(cx: &mut TestAppContext) {
    let mut e = Evening::start(cx);
    e.page_of(NEW);
    let code = e.w.mock.foreign_room(FILM).unwrap();
    e.act(|s, window, cx| s.join_room(silo::together::Invite::Code(code), window, cx));
    e.until("its title is known", |s| s.together.party.as_ref().is_some_and(|p| p.title().is_some()));
    e.act(|s, _, _| s.together.party.as_mut().unwrap().lacks_title());
    e.room("start", None);
    e.until("the film plays", |s| s.playing.as_ref().is_some_and(|p| p.shared && p.on));
    // The page behind is the one that was open.
    let known = |s: &Screen| {
        let title = &s.library.titles[s.state.current];
        (title.silo.clone(), title.progress, title.seen)
    };
    let before = e.w.get(known);
    assert_eq!(before.0.as_deref(), Some(NEW));
    // Ours again, and to its end.
    e.act(|s, _, cx| s.leave_room(cx));
    let to = e.see(Playing::duration) * 0.95;
    e.act(|s, _, cx| s.seek(to, cx));
    let after = e.act(|s, window, cx| {
        s.quit_film(window, cx);
        known(s)
    });
    assert_eq!(after, before);
}

#[gpui::test]
fn a_room_nobody_waits_for_any_more_is_closed(cx: &mut TestAppContext) {
    let mut e = Evening::start(cx);
    e.page();
    e.w.mock.set_slow(Some(Duration::from_millis(200)));
    e.w.click("together");
    e.act(|s, window, cx| s.sign_out(window, cx));
    assert!(e.w.get(|s| s.together.party.is_none()));
    let started = Instant::now();
    while e.requests("DELETE", "/watch-together/rooms/") == 0
        || !e.w.mock.state()["rooms"].as_array().unwrap().is_empty()
    {
        assert!(started.elapsed() < Duration::from_secs(20), "the room stays: {:#}", e.w.mock.state()["rooms"]);
        e.beat();
    }
    assert_eq!(e.requests("POST", "/watch-together/rooms"), 1);
}
