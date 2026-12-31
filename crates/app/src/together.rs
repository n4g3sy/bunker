//! Keeps the film of this window with the one of a room. No network and no player here: it is told what the room says
//! and where the film is, and answers what to do about it. What the room asks of the film never goes back to the room.

use std::time::{Duration, Instant};

use silo::together::{Action, At, Command, Heard, Moment, Say, ServerClock};
use silo::types::{RoomPhase, RoomPlayback, WatchTogetherRoomMember, WatchTogetherRoomSnapshot};

use crate::play::Window;

/// Nobody hears a gap smaller than this one…
const CLOSE: f64 = 0.4;
/// …and a gap that is being closed is closed to this one.
const CLOSED: f64 = 0.1;
/// Too far for a change of speed: the film is moved.
const FAR: f64 = 5.;
/// The same for a film that is paused, which no speed brings back.
const ASIDE: f64 = 1.;
/// Seconds a gap takes to close, and the bounds of the speed, that nobody hears either.
const CLOSING: f64 = 25.;
const SLIGHT: f64 = 0.01;
const MOST: f64 = 0.04;
const RATE_STEP: f64 = 0.005;

/// After an order, the film is not judged for this long.
const SETTLE: Duration = Duration::from_secs(1);
/// A film without data for this long is said to wait.
const STALL: Duration = Duration::from_secs(2);
const REPORT: Duration = Duration::from_millis(1500);
/// Said again until the room has heard it.
const READY: Duration = Duration::from_millis(500);
const INSIST: Duration = Duration::from_secs(5);
/// How long the room has to answer a seek, before the line of time goes back to where the film is.
const ANSWER: Duration = Duration::from_secs(5);
/// Between two moves towards the room that nobody ordered. The second one is for a stream that has to be made again.
const NEXT_MOVE: Duration = Duration::from_secs(5);
const NEXT_STREAM: Duration = Duration::from_secs(10);
const LAST_STREAM: Duration = Duration::from_secs(60);
/// A stream that takes long to come is asked further, by this much at most.
const AHEAD: Duration = Duration::from_secs(60);

const PULSE: Duration = Duration::from_millis(250);

/// The film, here and now.
#[derive(Clone, Debug)]
pub struct Here {
    pub position: f64,
    pub duration: f64,
    /// It plays, or would if it had data.
    pub on: bool,
    /// The stream is open.
    pub open: bool,
    /// It is being moved, or another stream is on its way.
    pub busy: bool,
    /// It should move, and does not.
    pub still: bool,
    pub ended: bool,
    pub window: Window,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Play,
    Pause,
    Seek(f64),
    /// 1 is the speed of the film.
    Rate(f64),
    Say(Say),
}

/// What the user wants of the film.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Want {
    Play,
    Pause,
    Seek(f64),
}

#[derive(Debug, PartialEq)]
pub enum Answer {
    /// The room is asked. The film moves when it answers.
    Room(Say),
    /// The room does not hear us: the film obeys, and is brought back later.
    Alone,
    /// Too early: nothing plays yet, or it is not known where the room is.
    Wait,
    /// The room does not let this profile.
    No,
}

/// Where the room is: this second of the film at this one of the server.
#[derive(Clone, Copy, Debug)]
struct Line {
    position: f64,
    at: f64,
    moves: bool,
}

impl Line {
    fn now(&self, server: f64) -> f64 {
        self.position + if self.moves { (server - self.at).max(0.) } else { 0. }
    }
}

/// What is left to do of the last order, once the film can.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Left {
    Nothing,
    /// Moves if it is too far.
    Look,
    Move,
}

pub struct Together {
    pub room: WatchTogetherRoomSnapshot,
    /// When the server described it: its place is the one of that moment.
    seen: Moment,
    /// The socket is open.
    pub linked: bool,
    clock: Option<ServerClock>,
    /// The session of the film that is open here.
    session: Option<String>,
    attached: Option<Instant>,
    /// The room gave an order since: it knows the session.
    known: bool,
    next: Option<Command>,
    ran: Option<String>,
    line: Option<Line>,
    left: Left,
    settled: Option<Instant>,
    rate: f64,
    /// Since when the film misses data, and when that was last said.
    lacks: Option<Instant>,
    lacked: Option<Instant>,
    told: Option<Instant>,
    asked: Option<(f64, Instant)>,
    moved: Option<Instant>,
    pause: Duration,
    /// A stream that has to be made to come here, since when, and how long the last one took.
    awaited: Option<Instant>,
    took: Duration,
}

impl Together {
    pub fn new(room: WatchTogetherRoomSnapshot, now: Moment) -> Self {
        Self {
            room,
            seen: now,
            linked: false,
            clock: None,
            session: None,
            attached: None,
            known: false,
            next: None,
            ran: None,
            line: None,
            left: Left::Nothing,
            settled: None,
            rate: 1.,
            lacks: None,
            lacked: None,
            told: None,
            asked: None,
            moved: None,
            pause: NEXT_STREAM,
            awaited: None,
            took: Duration::ZERO,
        }
    }

    pub fn me(&self) -> Option<&WatchTogetherRoomMember> {
        self.room.members.iter().find(|m| m.is_self)
    }

    pub fn plays(&self) -> bool {
        self.room.phase == RoomPhase::Playing
    }

    /// Everyone waits for somebody.
    pub fn waits(&self) -> bool {
        self.plays() && self.room.playback_state == RoomPlayback::Waiting
    }

    /// Second of the film the room is at.
    pub fn place(&self, now: Moment) -> f64 {
        let clock = self.clock.filter(|clock| clock.holds(&now));
        if let Some((line, clock)) = self.line.zip(clock) {
            return line.now(clock.at(now.at));
        }
        let position = self.room.anchor_position_seconds;
        if self.room.playback_state != RoomPlayback::Playing {
            return position;
        }
        // An order for later sets the anchor in advance.
        let anchor = silo::together::seconds(&self.room.anchor_updated_at);
        let early = anchor.zip(clock).map_or(0., |(anchor, clock)| (anchor - clock.at(self.seen.at)).max(0.));
        position + (now.at.saturating_duration_since(self.seen.at).as_secs_f64() - early).max(0.)
    }

    /// Where the user asked the room to go, until it goes there.
    pub fn asked(&self) -> Option<f64> {
        self.asked.map(|(to, _)| to)
    }

    pub fn hear(&mut self, heard: Heard, now: Moment) {
        match heard {
            Heard::Connected => (self.linked, self.known, self.attached) = (true, false, None),
            Heard::Lost => (self.linked, self.known) = (false, false),
            Heard::Clock(clock) => self.clock = Some(clock),
            // What was asked of the film does not come: the line of time says where it is.
            Heard::Refused => self.asked = None,
            Heard::Room(room) => self.update(*room, now),
            Heard::Command(order) => {
                let mine = order.session.is_none() || order.session == self.session;
                if mine && order.revision == self.room.selection_revision && self.session.is_some() {
                    (self.next, self.known) = (Some(order), true);
                }
            }
            Heard::Did { .. } => {}
        }
    }

    /// The room as the server has it. Answers and the socket cross each other: an old one is not taken.
    pub fn update(&mut self, room: WatchTogetherRoomSnapshot, now: Moment) {
        if room.generation < self.room.generation {
            return;
        }
        if room.selection_revision != self.room.selection_revision {
            self.close();
        }
        (self.room, self.seen) = (room, now);
    }

    /// The film is open here, in this session.
    pub fn open(&mut self, session: &str) {
        if self.session.as_deref() != Some(session) {
            self.close();
            self.session = Some(session.to_owned());
        }
    }

    /// No film here any more.
    pub fn close(&mut self) {
        (self.session, self.attached, self.known) = (None, None, false);
        (self.next, self.ran, self.line, self.left) = (None, None, None, Left::Nothing);
        (self.lacks, self.lacked, self.told, self.asked) = (None, None, None, None);
        (self.settled, self.awaited, self.moved, self.pause) = (None, None, None, NEXT_STREAM);
    }

    /// Where the order that comes, or the last one, puts the film.
    fn course(&self) -> Option<Line> {
        let of = |o: &Command| Line { position: o.position, at: o.at, moves: o.state == RoomPlayback::Playing };
        self.next.as_ref().map(of).or(self.line)
    }

    /// The second of the film the user has in mind. While it is being taken elsewhere, it is not the one it is at.
    fn meant(&self, here: &Here, server: f64) -> f64 {
        if let Some((to, _)) = self.asked {
            return to;
        }
        let there = here.open && !here.busy && self.left == Left::Nothing && self.next.is_none();
        self.course().filter(|_| !there).map_or(here.position, |line| line.now(server))
    }

    pub fn ask(&mut self, want: Want, here: &Here, now: Moment) -> Answer {
        if !self.linked {
            return Answer::Alone;
        }
        let may = match want {
            Want::Seek(_) => self.room.self_can_seek,
            _ => self.room.self_can_control_transport,
        };
        if !may {
            return Answer::No;
        }
        let Some(clock) = self.clock.filter(|clock| self.known && clock.holds(&now)) else { return Answer::Wait };
        let meant = self.meant(here, clock.at(now.at));
        let (action, position_seconds, is_paused) = match want {
            Want::Play => (Action::Play, meant, false),
            Want::Pause => (Action::Pause, meant, true),
            Want::Seek(to) => {
                self.asked = Some((to, now.at));
                (Action::Seek, to, !self.course().is_some_and(|l| l.moves))
            }
        };
        Answer::Room(Say::TransportRequest { action, position_seconds, is_paused })
    }

    /// When to come back to [`Self::step`].
    pub fn pulse(&self, now: Instant) -> Duration {
        let next = self.next.as_ref().zip(self.clock).map(|(order, clock)| order.at - clock.at(now));
        next.map_or(PULSE, |wait| Duration::from_secs_f64(wait.clamp(0.001, PULSE.as_secs_f64())))
    }

    fn at(&self, here: &Here) -> At {
        At {
            session_id: self.session.clone().unwrap_or_default(),
            position_seconds: here.position.max(0.),
            is_paused: !here.on,
            command_id: self.ran.clone(),
        }
    }

    /// What to do now.
    pub fn step(&mut self, here: &Here, now: Moment) -> Vec<Act> {
        let mut acts = Vec::new();
        if self.clock.take_if(|clock| !clock.holds(&now)).is_some() {
            // This PC slept: the film and our clock are late by as much, and nothing here can tell. Said to the room, it
            // would take everyone back.
            self.moved = None;
            acts.push(Act::Say(Say::Time));
        }
        let now = now.at;
        self.asked = self.asked.filter(|(_, since)| now - *since < ANSWER);
        let (true, true, Some(session)) = (self.linked, self.plays(), &self.session) else {
            self.speed(1., &mut acts);
            return acts;
        };
        if !self.known && self.attached.is_none_or(|at| now - at >= INSIST) {
            self.attached = Some(now);
            acts.push(Act::Say(Say::AttachSession { session_id: session.clone() }));
        }
        let Some(server) = self.clock.map(|clock| clock.at(now)) else { return acts };
        let mut on = here.on;
        if let Some(order) = self.next.take_if(|order| order.at <= server) {
            on = self.obey(order, here, server, now, &mut acts);
        }
        let Some(line) = self.line else { return acts };
        self.follow(line, here, on, server, now, &mut acts);
        // The film was just told something: it speaks once it has done it.
        if !acts.iter().any(|act| matches!(act, Act::Seek(_) | Act::Play | Act::Pause)) {
            self.speak(line, here, now, &mut acts);
        }
        acts
    }

    /// Carries out an order whose time has come. Returns whether the film plays after it.
    fn obey(&mut self, order: Command, here: &Here, server: f64, now: Instant, acts: &mut Vec<Act>) -> bool {
        let moves = order.state == RoomPlayback::Playing;
        // Already over here, and the room is about to say so.
        let over = here.ended && order.position >= here.duration - FAR;
        self.line = Some(Line { position: order.position, at: order.at, moves });
        self.left = match order.action {
            _ if over => Left::Nothing,
            Action::Seek => Left::Move,
            // Without data, only a move tells when there is some again.
            _ if !moves && self.lacked.is_some() && here.still && !here.busy => Left::Move,
            _ => Left::Look,
        };
        // Several presses make several orders: the last one is the one that was wanted.
        let there = |to: f64| (order.position - to).abs() <= ASIDE;
        let another = order.action == Action::Seek;
        self.asked = self.asked.filter(|(to, since)| !there(*to) && (!another || now - *since <= SETTLE));
        (self.ran, self.settled, self.told) = (Some(order.id), Some(now + SETTLE), None);
        self.speed(1., acts);
        if server - order.at > FAR {
            log::debug!("an order of the room came late");
        }
        if moves != here.on && !over {
            acts.push(if moves { Act::Play } else { Act::Pause });
        }
        moves
    }

    /// Brings the film to where the room is.
    fn follow(&mut self, line: Line, here: &Here, on: bool, server: f64, now: Instant, acts: &mut Vec<Act>) {
        if let Some(since) = self.awaited.filter(|_| here.open && !here.busy) {
            (self.took, self.awaited) = ((now - since).min(AHEAD), None);
        }
        // Another stream is opening: it is looked at once it is there.
        if !here.open || here.busy && self.left != Left::Move {
            return;
        }
        let target = line.now(server);
        let gap = here.position - target;
        match self.left {
            Left::Nothing => {}
            Left::Move => return self.travel(line, target, here, now, acts),
            Left::Look => {
                self.left = Left::Nothing;
                let near = if line.moves || !here.window.has(target) { FAR } else { ASIDE };
                if gap.abs() > near {
                    // The room says where it is each time this film is ready: a stream that comes too late every time
                    // would be asked for without end.
                    return match line.moves {
                        true if !here.window.has(target) => self.chase(line, target, here, now, acts),
                        _ => self.travel(line, target, here, now, acts),
                    };
                }
            }
        }
        if !line.moves || !on || here.ended || here.still {
            return self.speed(1., acts);
        }
        if self.settled.is_some_and(|until| now < until) {
            return;
        }
        if gap.abs() > FAR {
            return self.chase(line, target, here, now, acts);
        }
        let near = if self.rate == 1. { CLOSE } else { CLOSED };
        if gap.abs() <= near {
            return self.speed(1., acts);
        }
        let by = (gap.abs() / CLOSING).clamp(SLIGHT, MOST);
        let by = (by / RATE_STEP).round() * RATE_STEP;
        self.speed(if gap < 0. { 1. + by } else { 1. - by }, acts);
    }

    /// Moves the film towards a room that goes on, not too often.
    fn chase(&mut self, line: Line, target: f64, here: &Here, now: Instant, acts: &mut Vec<Act>) {
        let has = here.window.has(target);
        let wait = if has { NEXT_MOVE } else { self.pause };
        if self.moved.is_some_and(|at| now - at < wait) {
            return;
        }
        if !has {
            self.pause = (self.pause * 2).min(LAST_STREAM);
        }
        self.travel(line, target, here, now, acts);
    }

    fn travel(&mut self, line: Line, target: f64, here: &Here, now: Instant, acts: &mut Vec<Act>) {
        // The room goes on while a new stream is made.
        let made = !here.window.has(target);
        let ahead = if line.moves && made { self.took.as_secs_f64() } else { 0. };
        (self.left, self.moved, self.awaited) = (Left::Nothing, Some(now), made.then_some(now));
        self.settled = Some(now + SETTLE);
        acts.push(Act::Seek(target + ahead));
    }

    fn speed(&mut self, rate: f64, acts: &mut Vec<Act>) {
        if self.rate != rate {
            self.rate = rate;
            acts.push(Act::Rate(rate));
        }
    }

    /// Says where the film is, that it is ready, or that it waits for data.
    fn speak(&mut self, line: Line, here: &Here, now: Instant, acts: &mut Vec<Act>) {
        let every = |last: Option<Instant>, pause| last.is_none_or(|at| now - at >= pause);
        let playable = here.open && !here.busy && !here.still && self.left == Left::Nothing;
        if here.ended {
            // The room learns from its host that the film is over. A guest who is there first waits for it.
            if self.room.self_can_manage_room && every(self.told, REPORT) {
                self.told = Some(now);
                let at = At { is_paused: true, position_seconds: here.duration, ..self.at(here) };
                acts.push(Act::Say(Say::StateReport { at, is_ready: false }));
            }
            return;
        }
        if line.moves && !playable {
            let since = *self.lacks.get_or_insert(now);
            if now - since >= STALL && every(self.lacked, INSIST) {
                self.lacked = Some(now);
                acts.push(Act::Say(Say::Buffering { at: At { is_paused: false, command_id: None, ..self.at(here) } }));
            }
            return;
        }
        if !playable {
            return;
        }
        self.lacks = None;
        let me = self.me();
        let waited = me.is_some_and(|m| m.is_buffering) || self.room.self_ignore_wait || self.lacked.is_some();
        let expected = match self.waits() {
            true => !line.moves && me.is_none_or(|m| !m.is_ready),
            false => waited,
        };
        if expected {
            if every(self.told, READY) {
                (self.told, self.lacked) = (Some(now), None);
                acts.push(Act::Say(Say::Ready { at: self.at(here) }));
            }
        } else if !self.waits() && every(self.told, REPORT) {
            self.told = Some(now);
            acts.push(Act::Say(Say::StateReport { at: self.at(here), is_ready: false }));
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Arc;

    use mock_silo::{DOUBLE, Mock, Options};
    use silo::playback::{AUTO, Attempt, Opened, Wanted, uuid};
    use silo::together::{Over, Room};
    use silo::{Client, Proof, Url};
    use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

    use super::*;

    const WHOLE: Window = Window { whole: true, known: None };
    const LENGTH: f64 = 3000.;

    /// A player without a picture.
    struct Film {
        position: f64,
        at: Instant,
        on: bool,
        rate: f64,
        /// Being moved until then.
        until: Option<Instant>,
        /// How long a move takes.
        slow: Duration,
        /// No data comes.
        dry: bool,
        window: Window,
        duration: f64,
        moves: u32,
    }

    impl Film {
        fn new(at: Instant) -> Self {
            Self {
                position: 0.,
                at,
                on: false,
                rate: 1.,
                until: None,
                slow: Duration::from_millis(30),
                dry: false,
                window: WHOLE,
                duration: LENGTH,
                moves: 0,
            }
        }

        fn goes(&self) -> bool {
            self.on && !self.dry && self.until.is_none()
        }

        fn run(&mut self, now: Instant) {
            if self.until.is_some_and(|until| until <= now) && !self.dry {
                (self.until, self.at) = (None, now);
            }
            if self.goes() {
                self.position = (self.position + (now - self.at).as_secs_f64() * self.rate).min(self.duration);
            }
            self.at = now;
        }

        fn here(&self) -> Here {
            Here {
                position: self.position,
                duration: self.duration,
                on: self.on,
                open: true,
                busy: self.until.is_some(),
                still: self.on && self.dry,
                ended: self.position >= self.duration,
                window: self.window,
            }
        }

        fn act(&mut self, act: &Act, now: Instant) {
            match act {
                Act::Play => self.on = true,
                Act::Pause => self.on = false,
                Act::Rate(rate) => self.rate = *rate,
                Act::Seek(to) => {
                    (self.position, self.until) = (*to, Some(now + self.slow));
                    self.moves += 1;
                }
                Act::Say(_) => {}
            }
        }
    }

    fn room(state: RoomPlayback) -> WatchTogetherRoomSnapshot {
        WatchTogetherRoomSnapshot {
            phase: RoomPhase::Playing,
            playback_state: state,
            generation: 1,
            selection_revision: 1,
            self_can_control_transport: true,
            self_can_seek: true,
            members: vec![WatchTogetherRoomMember { is_self: true, is_ready: true, ..Default::default() }],
            ..Default::default()
        }
    }

    /// A film in a room, on a clock that is moved by hand. The one of the server is 1000 s ahead.
    struct Bench {
        together: Together,
        film: Film,
        zero: Moment,
        now: Moment,
        said: Vec<Say>,
        rates: Vec<f64>,
        /// Seconds this PC slept: the server counted them.
        slept: f64,
        /// It says what time it is.
        answers: bool,
    }

    impl Bench {
        fn new(state: RoomPlayback) -> Self {
            let zero = Moment::now();
            let mut together = Together::new(room(state), zero);
            together.hear(Heard::Clock(ServerClock::new(zero.at, 1000., zero)), zero);
            together.hear(Heard::Connected, zero);
            together.open("here");
            Self {
                together,
                film: Film::new(zero.at),
                zero,
                now: zero,
                said: Vec::new(),
                rates: Vec::new(),
                slept: 0.,
                answers: true,
            }
        }

        fn time(&self) -> f64 {
            (self.now.at - self.zero.at).as_secs_f64()
        }

        /// Runs for so long.
        fn run(&mut self, seconds: f64) {
            let end = self.now.at + Duration::from_secs_f64(seconds);
            while self.now.at < end {
                self.film.run(self.now.at);
                for act in self.together.step(&self.film.here(), self.now) {
                    self.film.act(&act, self.now.at);
                    match act {
                        Act::Say(say) => self.said.push(say),
                        Act::Rate(rate) => self.rates.push(rate),
                        _ => {}
                    }
                }
                self.now = self.now + Duration::from_millis(20);
                // The server is heard now and then.
                if self.answers && self.together.clock.is_some_and(|c| c.holds(&self.now)) {
                    self.together
                        .hear(Heard::Clock(ServerClock::new(self.zero.at, 1000. + self.slept, self.now)), self.now);
                }
            }
        }

        /// An order for `wait` seconds from now.
        fn order(&mut self, id: &str, action: Action, position: f64, wait: f64, state: RoomPlayback) {
            let at = 1000. + self.slept + self.time() + wait;
            let session = Some("here".to_owned());
            let order = Command { id: id.into(), session, revision: 1, action, position, at, state };
            self.together.hear(Heard::Command(order), self.now);
            self.together.room.playback_state = state;
        }

        /// The film last moved one step ago.
        fn gap(&self) -> f64 {
            (self.film.position - self.together.place(self.now)).abs()
        }

        fn readies(&self, id: &str) -> usize {
            let named = |say: &&Say| matches!(say, Say::Ready { at } if at.command_id.as_deref() == Some(id));
            self.said.iter().filter(named).count()
        }
    }

    #[test]
    fn an_order_is_carried_out_at_its_time() {
        let mut b = Bench::new(RoomPlayback::Paused);
        b.run(0.1);
        assert_eq!(b.said, [Say::AttachSession { session_id: "here".into() }]);
        b.order("a", Action::Play, 0., 0.5, RoomPlayback::Playing);
        b.run(0.4);
        assert!(!b.film.on);
        b.run(2.);
        assert!(b.film.on && b.gap() < 0.05, "{}", b.gap());
        assert!(b.rates.is_empty() && b.film.moves == 0);
        // One that comes late starts further.
        b.order("b", Action::Seek, 600., -2., RoomPlayback::Playing);
        b.run(0.2);
        assert!((b.film.position - 602.).abs() < 0.3, "{}", b.film.position);
        // Of another film, or of another session.
        let of = |revision, session: &str| Command {
            id: "c".into(),
            session: Some(session.into()),
            revision,
            action: Action::Pause,
            position: 0.,
            at: 0.,
            state: RoomPlayback::Paused,
        };
        b.together.hear(Heard::Command(of(2, "here")), b.now);
        b.together.hear(Heard::Command(of(1, "there")), b.now);
        b.run(0.1);
        assert!(b.film.on);
    }

    #[test]
    fn a_small_gap_is_closed_without_a_jump() {
        let mut b = Bench::new(RoomPlayback::Playing);
        b.order("a", Action::Play, 0., 0., RoomPlayback::Playing);
        b.run(2.);
        b.film.position -= 1.5;
        b.run(0.1);
        assert_eq!(b.rates, [1.04]);
        b.run(90.);
        assert!(b.gap() <= CLOSED + 0.03 && b.film.moves == 0, "{}", b.gap());
        assert_eq!(b.rates.last(), Some(&1.));
        b.film.position += 1.2;
        b.run(0.1);
        assert_eq!(b.rates.last(), Some(&0.96));
        // What nobody hears is left alone.
        b.run(60.);
        let said = b.rates.len();
        b.film.position += 0.2;
        b.run(5.);
        assert_eq!(b.rates.len(), said);
    }

    #[test]
    fn a_large_one_takes_a_jump_and_not_too_many() {
        let mut b = Bench::new(RoomPlayback::Playing);
        b.order("a", Action::Play, 0., 0., RoomPlayback::Playing);
        b.run(2.);
        b.film.position -= 30.;
        b.run(1.);
        assert!(b.film.moves == 1 && b.gap() < CLOSE, "{}", b.gap());
        // A stream that is made again each time, and takes eight seconds to come.
        b.film.window = Window::default();
        b.film.slow = Duration::from_secs(8);
        b.film.position -= 30.;
        b.run(18.);
        assert_eq!(b.film.moves, 2);
        assert!(b.gap() > FAR, "the first one lands late: {}", b.gap());
        b.run(60.);
        assert_eq!(b.film.moves, 3, "the second one aims further");
        assert!(b.gap() < CLOSE, "{}", b.gap());
    }

    #[test]
    fn a_member_says_it_is_ready_until_it_is_heard() {
        let mut b = Bench::new(RoomPlayback::Waiting);
        b.film.slow = Duration::from_secs(1);
        b.together.room.members[0].is_ready = false;
        b.order("a", Action::Seek, 900., 0.2, RoomPlayback::Waiting);
        b.run(1.);
        assert_eq!(b.readies("a"), 0, "it is not there yet");
        b.run(1.5);
        assert!(b.readies("a") >= 2 && b.film.position == 900.);
        b.together.room.members[0].is_ready = true;
        b.run(0.1);
        let said = b.said.len();
        b.run(5.);
        assert_eq!(b.said.len(), said);
    }

    #[test]
    fn a_film_without_data_is_said_to_wait_then_to_be_back() {
        let mut b = Bench::new(RoomPlayback::Playing);
        b.order("a", Action::Play, 0., 0., RoomPlayback::Playing);
        b.run(5.);
        b.film.dry = true;
        b.run(1.5);
        let buffers = |b: &Bench| b.said.iter().filter(|s| matches!(s, Say::Buffering { .. })).count();
        assert_eq!(buffers(&b), 0, "a hiccup is nobody's business");
        b.run(1.);
        assert_eq!(buffers(&b), 1);
        // The room waits a little further.
        b.together.room.members[0] =
            WatchTogetherRoomMember { is_self: true, is_buffering: true, ..WatchTogetherRoomMember::default() };
        b.order("b", Action::Pause, b.film.position, 0.1, RoomPlayback::Waiting);
        b.run(2.);
        assert!(b.readies("b") == 0 && !b.film.on);
        b.film.dry = false;
        b.run(0.2);
        assert_eq!(b.readies("b"), 1);
    }

    #[test]
    fn the_room_is_asked_and_the_film_waits_for_its_answer() {
        let mut b = Bench::new(RoomPlayback::Playing);
        let here = |b: &Bench| b.film.here();
        assert_eq!(b.together.ask(Want::Pause, &here(&b), b.now), Answer::Wait);
        b.order("a", Action::Play, 100., 0., RoomPlayback::Playing);
        b.run(2.);
        let asked = b.together.ask(Want::Seek(500.), &here(&b), b.now);
        assert_eq!(
            asked,
            Answer::Room(Say::TransportRequest { action: Action::Seek, position_seconds: 500., is_paused: false })
        );
        assert_eq!(b.together.asked(), Some(500.));
        // Pressed again before the first one is answered.
        b.together.ask(Want::Seek(510.), &here(&b), b.now);
        b.order("b", Action::Seek, 500., 0.1, RoomPlayback::Waiting);
        b.run(0.2);
        assert_eq!(b.together.asked(), Some(510.));
        b.order("c", Action::Seek, 510., 0.1, RoomPlayback::Waiting);
        b.run(0.2);
        assert_eq!(b.together.asked(), None);
        // An answer that never comes.
        b.together.ask(Want::Seek(700.), &here(&b), b.now);
        b.run(5.1);
        assert_eq!(b.together.asked(), None);

        b.together.room.self_can_seek = false;
        assert_eq!(b.together.ask(Want::Seek(1.), &here(&b), b.now), Answer::No);
        assert!(matches!(b.together.ask(Want::Pause, &here(&b), b.now), Answer::Room(_)));
        b.together.hear(Heard::Lost, b.now);
        assert_eq!(b.together.ask(Want::Pause, &here(&b), b.now), Answer::Alone);
    }

    /// What is asked of the room: the act, and where.
    fn request(answer: Answer) -> (Action, f64) {
        let Answer::Room(Say::TransportRequest { action, position_seconds, .. }) = answer else { panic!("{answer:?}") };
        (action, position_seconds)
    }

    #[test]
    fn a_pause_during_a_seek_does_not_undo_it() {
        let mut b = Bench::new(RoomPlayback::Playing);
        b.film.window = Window::default();
        b.film.slow = Duration::from_secs(8);
        b.order("a", Action::Play, 0., 0., RoomPlayback::Playing);
        b.run(2.);
        // Before the room answers, then before its order is due.
        b.together.ask(Want::Seek(900.), &b.film.here(), b.now);
        assert_eq!(request(b.together.ask(Want::Pause, &b.film.here(), b.now)), (Action::Pause, 900.));
        b.order("b", Action::Seek, 900., 1., RoomPlayback::Waiting);
        b.together.asked = None;
        assert_eq!(request(b.together.ask(Want::Play, &b.film.here(), b.now)), (Action::Play, 900.));
        // The stream is being made: mpv still says where the film was.
        b.run(1.5);
        let here = Here { position: 2., ..b.film.here() };
        assert!(here.busy && b.together.asked().is_none());
        assert_eq!(request(b.together.ask(Want::Play, &here, b.now)), (Action::Play, 900.));
        // Once it is there, what is on screen is what is meant.
        b.run(8.);
        let here = Here { position: 901., ..b.film.here() };
        assert_eq!(request(b.together.ask(Want::Play, &here, b.now)), (Action::Play, 901.));
    }

    #[test]
    fn a_seek_waits_for_its_answer_through_other_orders() {
        let mut b = Bench::new(RoomPlayback::Waiting);
        b.order("a", Action::Pause, 0., 1.5, RoomPlayback::Waiting);
        // Where the host was, asked as soon as the room hears.
        b.together.ask(Want::Seek(2700.), &b.film.here(), b.now);
        b.run(1.7);
        assert_eq!(request(b.together.ask(Want::Play, &b.film.here(), b.now)), (Action::Play, 2700.));
        // The room is there by another way.
        b.order("b", Action::Play, 2700.4, 0., RoomPlayback::Playing);
        b.run(0.1);
        assert!(b.together.asked().is_none());
    }

    #[test]
    fn the_place_of_a_room_is_the_one_of_its_answer() {
        let now = Moment::now();
        let stamp = |seconds: i64| jiff::Timestamp::from_second(seconds).unwrap().to_string();
        // It plays since 2400 s, and the answer counted them.
        let seen = |anchor| WatchTogetherRoomSnapshot {
            anchor_position_seconds: 2400.,
            anchor_updated_at: stamp(anchor),
            ..room(RoomPlayback::Playing)
        };
        let mut together = Together::new(seen(1_000_000), now);
        assert!((together.place(now + Duration::from_secs(3)) - 2403.).abs() < 1e-6, "without a clock");
        together.hear(Heard::Clock(ServerClock::new(now.at, 1_002_400., now)), now);
        let place = together.place(now + Duration::from_secs(3));
        assert!((place - 2403.).abs() < 1e-6, "{place}");
        // It starts in 2 s.
        together.update(seen(1_002_402), now);
        assert!((together.place(now + Duration::from_secs(3)) - 2401.).abs() < 1e-6);
        together.room.playback_state = RoomPlayback::Paused;
        assert_eq!(together.place(now + Duration::from_secs(3)), 2400.);
    }

    #[test]
    fn a_slow_stream_is_not_asked_for_without_end() {
        let mut b = Bench::new(RoomPlayback::Playing);
        (b.film.window, b.film.slow) = (Window::default(), Duration::from_secs(20));
        b.order("a", Action::Play, 600., 0., RoomPlayback::Playing);
        let mut answered = 0;
        for k in 0..3000 {
            b.run(0.1);
            // The room says where it is to who is ready while it plays.
            let ready = b.said.iter().filter(|s| matches!(s, Say::Ready { .. })).count();
            if ready > answered {
                answered = ready;
                b.order(&format!("r{k}"), Action::Play, 600. + b.time() + 0.5, 0.5, RoomPlayback::Playing);
            }
        }
        assert!(answered > 0);
        assert_eq!(b.film.moves, 2, "the second one aims further, and is there");
        assert!(b.gap() < CLOSE, "{}", b.gap());

        // One whose time changes each time never lands well: it is asked for less and less.
        let mut b = Bench::new(RoomPlayback::Playing);
        b.film.window = Window::default();
        b.order("a", Action::Play, 600., 0., RoomPlayback::Playing);
        let mut answered = 0;
        for k in 0..3000 {
            b.film.slow = Duration::from_secs(if b.film.moves.is_multiple_of(2) { 20 } else { 8 });
            b.run(0.1);
            let ready = b.said.iter().filter(|s| matches!(s, Say::Ready { .. })).count();
            if ready > answered {
                answered = ready;
                b.order(&format!("r{k}"), Action::Play, 600. + b.time() + 0.5, 0.5, RoomPlayback::Playing);
            }
        }
        assert!(b.film.moves <= 7, "{} streams in five minutes", b.film.moves);
    }

    #[test]
    fn who_wakes_up_does_not_take_the_others_back() {
        let mut b = Bench::new(RoomPlayback::Playing);
        b.together.room.self_can_manage_room = true;
        b.order("a", Action::Play, 0., 0., RoomPlayback::Playing);
        b.run(20.);
        let before = b.said.len();
        // The lid is closed for half a minute: neither the film nor our clock saw it.
        (b.slept, b.now.wall) = (30., b.now.wall + Duration::from_secs(30));
        assert_eq!(b.together.ask(Want::Pause, &b.film.here(), b.now), Answer::Wait);
        b.answers = false;
        b.run(3.);
        assert_eq!(b.said[before..], [Say::Time], "nothing else until the server answers");
        assert_eq!(b.film.moves, 0);
        let clock = ServerClock::new(b.zero.at, 1030., b.now);
        b.together.hear(Heard::Clock(clock), b.now);
        b.answers = true;
        b.run(5.);
        let place = b.time() + 30.;
        assert!(b.film.moves == 1 && (b.film.position - place).abs() < CLOSE, "{} for {place}", b.film.position);
        for say in &b.said[before + 1..] {
            let Say::StateReport { at, .. } = say else { continue };
            assert!(at.position_seconds > 50., "{at:?}");
        }
    }

    #[test]
    fn an_old_answer_does_not_undo_the_socket() {
        let now = Moment::now();
        let mut together = Together::new(room(RoomPlayback::Playing), now);
        together.open("here");
        together.update(WatchTogetherRoomSnapshot { generation: 0, ..room(RoomPlayback::Paused) }, now);
        assert_eq!(together.room.playback_state, RoomPlayback::Playing);
        together.update(WatchTogetherRoomSnapshot { generation: 3, selection_revision: 2, ..Default::default() }, now);
        assert!(together.session.is_none(), "another film");
    }

    /// The app without its window, in a room of the fake server with somebody who is not there.
    struct Live {
        mock: Mock,
        room: Arc<Room>,
        together: Together,
        film: Film,
        says: UnboundedSender<Say>,
        heard: UnboundedReceiver<Heard>,
        over: tokio::task::JoinHandle<Over>,
        _attempt: Box<Attempt>,
    }

    impl Live {
        /// Both are in the film, and it plays.
        async fn start() -> Self {
            // No file: the film has the length the catalog says.
            let mock = Mock::start(Options { media_dir: "/nowhere".into(), ..Options::default() }).unwrap();
            mock.set_ahead(-250.);
            let client = Client::new(Url::parse(&mock.url()).unwrap(), None, None, || {}).unwrap();
            client.sign_in(mock_silo::USERNAME, mock_silo::PASSWORD).await.unwrap();
            let client = client.acting_as(Some(Proof { id: "pr-camille".into(), token: None }));
            let (room, seen) = client.open_room().await.unwrap();
            let room = Arc::new(room);
            let mut together = Together::new(seen, Moment::now());
            let ((says, hears), (tell, heard)) = (unbounded_channel(), unbounded_channel());
            let there = room.clone();
            let over = tokio::spawn(async move { there.attend(hears, move |what| tell.send(what).is_ok()).await });
            mock.room("join", None).unwrap();
            let file = client.watch("aiguilles").await.unwrap().versions[0].file_id.clone();
            together.update(room.stage("aiguilles", Some(&file)).await.unwrap(), Moment::now());
            together.update(room.start().await.unwrap(), Moment::now());
            let (id, quality) = (uuid().unwrap(), AUTO.to_owned());
            let wanted = Wanted { id, file, position: 0., audio: None, subtitle: None, quality, fixed: true };
            let opened = Attempt::start(&client, Arc::default(), &wanted).await.unwrap();
            let Opened::Ready(attempt) = opened else { panic!("refused") };
            together.open(attempt.session());
            let mut film = Film::new(Instant::now());
            film.duration = attempt.plan.source.duration_seconds.unwrap();
            let mut live = Self { mock, room, together, film, says, heard, over, _attempt: attempt };
            live.until("the film starts", |live| live.film.on && live.theirs().1).await;
            live
        }

        /// Where the other one is, and whether it plays.
        fn theirs(&self) -> (f64, bool) {
            let room = self.mock.room("state", None).unwrap();
            let them = room["members"].as_array().unwrap().iter().find(|m| m["profile_id"] == DOUBLE).unwrap().clone();
            (them["position"].as_f64().unwrap_or(0.), them["paused"] == false)
        }

        async fn beat(&mut self) {
            while let Ok(heard) = self.heard.try_recv() {
                self.together.hear(heard, Moment::now());
            }
            let now = Moment::now();
            self.film.run(now.at);
            for act in self.together.step(&self.film.here(), now) {
                self.film.act(&act, now.at);
                if let Act::Say(say) = act {
                    self.says.send(say).unwrap();
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        async fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
            let end = Instant::now() + Duration::from_secs(15);
            while !done(self) {
                assert!(Instant::now() < end, "never: {what}");
                self.beat().await;
            }
        }

        async fn pass(&mut self, seconds: f64) {
            let end = Instant::now() + Duration::from_secs_f64(seconds);
            while Instant::now() < end {
                self.beat().await;
            }
        }

        fn ask(&mut self, want: Want) {
            let Answer::Room(say) = self.together.ask(want, &self.film.here(), Moment::now()) else {
                panic!("the room is not asked")
            };
            self.says.send(say).unwrap();
        }

        fn together(&mut self) {
            self.film.run(Instant::now());
            let ((theirs, on), ours) = (self.theirs(), self.film.position);
            assert!((theirs - ours).abs() < 0.3 && on == self.film.on, "{ours} here, {theirs} there");
        }
    }

    #[tokio::test]
    async fn two_play_pause_and_move_together() {
        let mut live = Live::start().await;
        live.pass(1.5).await;
        live.together();
        live.ask(Want::Pause);
        live.until("our pause", |l| !l.film.on && !l.theirs().1).await;
        live.together();
        live.mock.room("guests", None).unwrap();
        live.mock.room("play", None).unwrap();
        live.until("their play", |l| l.film.on).await;
        live.pass(0.5).await;
        live.together();
        // Their film is here at once, ours takes its time: they wait for it.
        live.film.slow = Duration::from_millis(1500);
        live.ask(Want::Seek(1200.));
        live.until("the wait", |l| l.together.waits() && l.film.until.is_some()).await;
        live.pass(0.5).await;
        assert!(!live.theirs().1);
        live.until("the end of the wait", |l| l.film.on && l.film.position > 1200.5).await;
        live.together();
        live.film.slow = Duration::from_millis(30);
        live.mock.room("seek", Some(300.)).unwrap();
        live.until("their seek", |l| l.film.on && (300. ..310.).contains(&l.film.position)).await;
        live.pass(1.).await;
        live.together();
        assert_eq!(live.film.moves, 2, "nothing moved by itself");
    }

    #[tokio::test]
    async fn who_lacks_data_is_waited_for() {
        let mut live = Live::start().await;
        live.pass(1.).await;
        live.film.dry = true;
        live.until("they wait for us", |l| l.together.waits() && !l.theirs().1).await;
        live.film.dry = false;
        live.until("we are back", |l| l.film.on && l.theirs().1).await;
        live.pass(1.).await;
        live.together();
    }

    #[tokio::test]
    async fn we_wait_for_who_lacks_data() {
        let mut live = Live::start().await;
        live.pass(1.).await;
        live.mock.room("stall", None).unwrap();
        live.until("we wait for them", |l| l.together.waits() && !l.film.on).await;
        // Moving while they have nothing goes on waiting, further.
        live.ask(Want::Seek(700.));
        live.until("the seek", |l| (l.film.position - 700.).abs() < 0.1).await;
        live.pass(1.).await;
        assert!(!live.film.on);
        live.mock.room("recover", None).unwrap();
        live.until("they are back", |l| l.film.on && l.theirs().1).await;
        live.pass(1.).await;
        live.together();
    }

    #[tokio::test]
    async fn a_lost_socket_does_not_stop_the_film() {
        let mut live = Live::start().await;
        live.pass(1.).await;
        live.mock.room("cut", None).unwrap();
        live.until("the loss", |l| !l.together.linked).await;
        assert!(live.film.on);
        // Moved alone meanwhile, the film comes back to the others.
        live.film.position += 40.;
        live.until("the way back", |l| l.together.known).await;
        live.pass(2.).await;
        live.together();
        live.mock.room("renew", None).unwrap();
        live.pass(1.).await;
        live.until("the new one", |l| l.together.known).await;
        live.together();
    }

    #[tokio::test]
    async fn the_end_leads_back_before_the_start() {
        let mut live = Live::start().await;
        live.ask(Want::Seek(live.film.duration - 2.));
        live.until("the end", |l| !l.together.plays()).await;
        assert!(live.together.session.is_none());
        live.room.close().await.unwrap();
        while live.heard.recv().await.is_some() {}
        assert_eq!(live.over.await.unwrap(), Over::Ended);
    }
}
