//! Rooms where profiles watch together. The whole of it is here, on a clock that is given: what a member says, what the
//! others are told, and when. A member may be made up: it then does what a good client would, for tests with one app.

use std::collections::VecDeque;

use jiff::Timestamp;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;

use crate::art::hash;

const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const LEAD: f64 = 0.5;
/// How long everyone waits for the slowest.
const DEADLINE: f64 = 10.;
/// A member who stalls again within this time does not stop the others.
const STALL_COOLDOWN: f64 = 300.;
const WAIT_SPACING: f64 = 60.;
const SETTLE: f64 = 1.5;
const NAMED_WAIT: f64 = 10.;
const CORRECTION_RETRY: f64 = 10.;
const HOST_AWAY: f64 = 120.;
/// The host's own position is the room's when it is further than this from it.
const HOST_AUTHORITY: f64 = 10.;
const CONVERGING: f64 = 5.;

#[derive(Debug)]
pub(crate) enum Out {
    Frame(Value),
    Close(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    Lobby,
    Playing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    Idle,
    Waiting,
    Paused,
    Playing,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct Command {
    command_id: String,
    session_id: String,
    selection_revision: i64,
    action: &'static str,
    position_seconds: f64,
    #[serde(serialize_with = "as_stamp")]
    execute_at: f64,
    #[serde(serialize_with = "as_stamp")]
    issued_at: f64,
    playback_state: State,
}

fn as_stamp<S: serde::Serializer>(at: &f64, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&stamp(*at))
}

/// Room times are finer than those of the rest of the API.
pub(crate) fn stamp(at: f64) -> String {
    Timestamp::from_microsecond((at * 1e6) as i64).unwrap_or(Timestamp::UNIX_EPOCH).to_string()
}

/// A code, or a longer secret, that is not mistaken when read aloud.
pub(crate) fn letters(seed: &str, length: usize) -> String {
    let mut number = hash(seed);
    let mut text = String::with_capacity(length);
    for i in 0..length {
        number = hash(&format!("{number}{i}"));
        text.push(char::from(ALPHABET[(number % 32) as usize]));
    }
    text
}

/// A member who is not there: its player obeys at once, and never drifts.
#[derive(Debug, Default)]
struct Double {
    position: f64,
    since: f64,
    playing: bool,
    pending: VecDeque<Command>,
    ran: Option<String>,
    stalled: bool,
    told: f64,
}

impl Double {
    fn at(&self, now: f64) -> f64 {
        self.position + if self.playing { (now - self.since).max(0.) } else { 0. }
    }
}

#[derive(Debug, Default)]
struct Member {
    profile: String,
    name: String,
    out: Option<UnboundedSender<Out>>,
    /// Which socket this is, so that the end of an old one does not end the new one.
    socket: u64,
    double: Option<Double>,
    gone: Option<f64>,
    session: String,
    ready: bool,
    buffering: bool,
    ignore_wait: bool,
    syncing: bool,
    lobby_ready: bool,
    waiting: Option<Command>,
    /// The last order sent: name, whether it pauses, and when.
    sent: Option<(String, bool, f64)>,
    settles: f64,
    stalled_at: Option<f64>,
    corrected: Option<f64>,
    strikes: u32,
    best_drift: f64,
    /// What it last said of itself: position, pause and when.
    said: Option<(f64, bool, f64)>,
}

impl Member {
    fn connected(&self) -> bool {
        self.out.is_some() || self.double.is_some()
    }

    fn watching(&self) -> bool {
        self.connected() && !self.session.is_empty()
    }

    fn tell(&self, frame: Value) {
        if let Some(out) = &self.out {
            // Its socket may be closing.
            let _ = out.send(Out::Frame(frame));
        }
    }
}

/// What a member reports.
#[derive(Debug, Clone, Default)]
pub(crate) struct Report {
    pub position: f64,
    pub paused: bool,
    pub command: Option<String>,
    pub ready: bool,
}

pub(crate) struct Chosen {
    pub content: String,
    pub file: Option<String>,
    pub duration: f64,
    pub resume: f64,
}

pub(crate) struct Room {
    pub id: String,
    pub code: String,
    pub token: String,
    pub host: String,
    pub phase: Phase,
    state: State,
    pub chosen: Option<Chosen>,
    revision: i64,
    generation: i64,
    guests_pause: bool,
    guests_seek: bool,
    paused: bool,
    anchor: f64,
    anchor_at: f64,
    resume_on_ready: bool,
    /// The host stopped on purpose: the end of the film is not its end.
    held: bool,
    command: Option<Command>,
    waits_since: Option<f64>,
    waited_at: Option<f64>,
    members: Vec<Member>,
    serial: u64,
}

pub(crate) type Refusal = &'static str;

impl Room {
    pub fn new(id: String, code: String, token: String, host: String, name: String, now: f64) -> Self {
        let members = vec![Member { profile: host.clone(), name, ..Member::default() }];
        Self {
            id,
            code,
            token,
            host,
            phase: Phase::Lobby,
            state: State::Idle,
            chosen: None,
            revision: 0,
            generation: 1,
            guests_pause: false,
            guests_seek: false,
            paused: true,
            anchor: 0.,
            anchor_at: now,
            resume_on_ready: false,
            held: false,
            command: None,
            waits_since: None,
            waited_at: None,
            members,
            serial: 0,
        }
    }

    fn name(&mut self, kind: &str) -> String {
        self.serial += 1;
        format!("{kind}-{}", self.serial)
    }

    pub fn revision(&self) -> i64 {
        self.revision
    }

    /// Where the film is for the room.
    pub fn position(&self, at: f64) -> f64 {
        self.anchor + if self.paused { 0. } else { (at - self.anchor_at).max(0.) }
    }

    fn at(&self, profile: &str) -> Option<usize> {
        self.members.iter().position(|m| m.profile == profile)
    }

    pub fn has(&self, profile: &str) -> bool {
        self.at(profile).is_some()
    }

    pub fn let_in(&mut self, profile: &str, name: &str) {
        if !self.has(profile) {
            self.members.push(Member { profile: profile.into(), name: name.into(), ..Member::default() });
        }
    }

    /// The room for one member. Identifiers are text over HTTP and numbers on the socket, as the server has them.
    pub fn snapshot(&self, profile: &str, numbers: bool, now: f64) -> Value {
        let id = |text: &str| match text.parse::<i64>() {
            Ok(number) if numbers => json!(number),
            _ => json!(text),
        };
        let host = self.host == profile;
        let member = self.at(profile).map(|i| &self.members[i]);
        let transport = host || self.phase == Phase::Playing && self.guests_pause;
        let mut members: Vec<&Member> = self.members.iter().filter(|m| m.connected()).collect();
        members.sort_by_key(|m| m.profile != self.host);
        let mut room = json!({
            "room_id": self.id,
            "phase": self.phase,
            "playback_state": self.state,
            "selection_mode": "host_pick",
            "selection_revision": self.revision,
            "code": self.code,
            "guest_control_policy": if self.guests_pause { "guest_play_pause" } else { "host_only" },
            "guests_can_seek": self.guests_seek,
            "auto_advance": true,
            "is_paused": self.paused,
            // Where the film is by now, next to the date the anchor was set: the two do not add up.
            "anchor_position_seconds": self.position(now),
            "anchor_updated_at": stamp(self.anchor_at),
            "generation": self.generation,
            "member_count": members.len(),
            "host_connected": self.members.iter().any(|m| m.profile == self.host && m.connected()),
            "self_role": if host { "host" } else { "guest" },
            "self_can_manage_room": host,
            "self_can_control_transport": transport,
            "self_can_seek": transport && (host || self.guests_seek),
            "self_ignore_wait": member.is_some_and(|m| m.ignore_wait),
            "members": members.iter().map(|m| json!({
                "user_id": id("1"),
                "profile_id": m.profile,
                "display_name": m.name,
                "is_host": m.profile == self.host,
                "is_self": m.profile == profile,
                "connected": true,
                "is_ready": m.ready,
                "is_buffering": m.buffering,
                "is_syncing": m.syncing,
                "lobby_ready": m.lobby_ready,
            })).collect::<Vec<_>>(),
        });
        if host {
            room["invite_path"] = json!(format!("/rooms/join?token={}", self.token));
        }
        if let Some(member) = member.filter(|m| !m.session.is_empty()) {
            room["attached_session_id"] = json!(member.session);
        }
        if let Some(chosen) = &self.chosen {
            room["selected_content_id"] = json!(chosen.content);
            if let Some(file) = &chosen.file {
                room["selected_file_id"] = id(file);
            }
            if chosen.resume > 0. && self.phase == Phase::Lobby {
                room["resume_position_seconds"] = json!(chosen.resume);
            }
        }
        room
    }

    /// What a test compares: where each one is, by what it said.
    pub fn report(&self, now: f64) -> Value {
        json!({
            "room_id": self.id,
            "code": self.code,
            "phase": self.phase,
            "playback_state": self.state,
            "selection_revision": self.revision,
            "position": self.position(now),
            "members": self.members.iter().map(|m| {
                let said = m.double.as_ref().map(|d| (d.at(now), !d.playing, now)).or(m.said);
                json!({
                    "profile_id": m.profile,
                    "connected": m.connected(),
                    "session_id": m.session,
                    "ready": m.ready,
                    "buffering": m.buffering,
                    "position": said.map(|(at, paused, when)| at + if paused { 0. } else { now - when }),
                    "paused": said.map(|s| s.1),
                })
            }).collect::<Vec<_>>(),
        })
    }

    fn changed(&mut self, now: f64) {
        self.generation += 1;
        for member in &self.members {
            member.tell(json!({ "type": "snapshot", "room": self.snapshot(&member.profile, true, now) }));
        }
    }

    fn did(&mut self, who: usize, action: &str, position: f64) {
        if self.phase != Phase::Playing {
            return;
        }
        let event_id = self.name("evt");
        let frame = json!({
            "type": "room_activity",
            "event_id": event_id,
            "actor_name": self.members[who].name,
            "action": action,
            "position_seconds": position,
        });
        for (i, member) in self.members.iter().enumerate() {
            if i != who {
                member.tell(frame.clone());
            }
        }
    }

    // ---- who is there --------------------------------------------------------------------

    pub fn connect(&mut self, profile: &str, out: UnboundedSender<Out>, now: f64) -> Option<u64> {
        let i = self.at(profile)?;
        self.serial += 1;
        let socket = self.serial;
        let member = &mut self.members[i];
        if let Some(old) = member.out.replace(out) {
            let _ = old.send(Out::Frame(json!({ "type": "connection_replaced", "reason": "other_connection" })));
            let _ = old.send(Out::Close(1000));
        }
        let joined = member.socket == 0 || member.gone.is_some_and(|gone| now - gone > 5.);
        (member.socket, member.gone, member.sent, member.corrected) = (socket, None, None, None);
        if self.state == State::Waiting {
            member.ready = false;
        }
        if joined {
            self.did(i, "joined", 0.);
        }
        self.changed(now);
        Some(socket)
    }

    pub fn disconnect(&mut self, profile: &str, socket: u64, now: f64) {
        let Some(i) = self.at(profile).filter(|&i| self.members[i].socket == socket) else { return };
        self.members[i].out = None;
        self.members[i].gone = Some(now);
        self.resume_if_ready(false, now);
        self.changed(now);
    }

    /// Cuts sockets with a code, or without one as a network does.
    pub fn cut(&mut self, code: Option<u16>) {
        for member in &mut self.members {
            match code {
                Some(code) => {
                    if let Some(out) = &member.out {
                        let _ = out.send(Out::Close(code));
                    }
                }
                None => member.out = None,
            }
        }
    }

    pub fn close(&mut self, reason: &str) {
        for member in &self.members {
            member.tell(json!({ "type": "room_closed", "reason": reason }));
        }
    }

    // ---- what is watched -----------------------------------------------------------------

    pub fn stage(&mut self, chosen: Chosen, now: f64) -> Result<(), Refusal> {
        if self.phase != Phase::Lobby {
            return Err("not_in_lobby");
        }
        if self.chosen.as_ref().is_none_or(|c| c.content != chosen.content) {
            self.members.iter_mut().for_each(|m| m.lobby_ready = false);
        }
        self.chosen = Some(chosen);
        self.anchor_at = now;
        self.changed(now);
        Ok(())
    }

    /// Starts what is chosen, from the beginning unless `resume`.
    pub fn start(&mut self, resume: bool, now: f64) -> Result<(), Refusal> {
        let Some(chosen) = &self.chosen else { return Err("nothing_staged") };
        if self.phase != Phase::Lobby || resume && chosen.resume <= 0. {
            return Err("state_conflict");
        }
        let position = if resume { chosen.resume } else { 0. };
        self.play(position, now);
        Ok(())
    }

    pub fn select(&mut self, chosen: Chosen, now: f64) {
        self.chosen = Some(chosen);
        self.play(0., now);
    }

    fn play(&mut self, position: f64, now: f64) {
        self.phase = Phase::Playing;
        self.state = State::Waiting;
        (self.resume_on_ready, self.paused, self.held) = (true, true, false);
        (self.anchor, self.anchor_at) = (position, now);
        (self.command, self.waits_since, self.waited_at) = (None, Some(now), None);
        self.revision += 1;
        self.forget_sessions();
        self.changed(now);
    }

    fn forget_sessions(&mut self) {
        for member in &mut self.members {
            member.session.clear();
            (member.ready, member.buffering, member.ignore_wait, member.syncing) = (false, false, false, false);
            (member.waiting, member.sent, member.stalled_at, member.said) = (None, None, None, None);
            (member.settles, member.strikes, member.best_drift) = (0., 0, 0.);
            if let Some(double) = &mut member.double {
                *double = Double::default();
            }
        }
    }

    /// Back to the lobby. `next` replaces what was chosen.
    pub fn stop(&mut self, next: Option<Chosen>, finished: bool, now: f64) {
        if self.phase != Phase::Playing {
            return;
        }
        let position = self.position(now);
        self.phase = Phase::Lobby;
        self.state = State::Idle;
        (self.paused, self.resume_on_ready) = (true, false);
        (self.anchor, self.anchor_at, self.command, self.waits_since) = (0., now, None, None);
        self.revision += 1;
        match (next, &mut self.chosen) {
            (Some(next), chosen) => *chosen = Some(next),
            (None, Some(chosen)) => chosen.resume = if finished { 0. } else { position },
            (None, None) => {}
        }
        self.forget_sessions();
        self.changed(now);
    }

    pub fn let_guests(&mut self, pause: bool, seek: bool, now: f64) {
        (self.guests_pause, self.guests_seek) = (pause, pause && seek);
        self.changed(now);
    }

    // ---- orders --------------------------------------------------------------------------

    fn next_at(&self, now: f64) -> f64 {
        let last = self.command.as_ref().filter(|c| c.selection_revision == self.revision).map_or(0., |c| c.execute_at);
        (now + LEAD).max(self.anchor_at).max(last)
    }

    fn order(&mut self, action: &'static str, position: f64, at: f64, now: f64) -> Command {
        Command {
            command_id: self.name("cmd"),
            session_id: String::new(),
            selection_revision: self.revision,
            action,
            position_seconds: position.max(0.),
            execute_at: at,
            issued_at: now,
            playback_state: self.state,
        }
    }

    fn send_to(&mut self, i: usize, order: &Command, now: f64) {
        let member = &mut self.members[i];
        let order = Command { session_id: member.session.clone(), ..order.clone() };
        if order.playback_state == State::Waiting {
            member.waiting = Some(order.clone());
        }
        (member.strikes, member.best_drift) = (0, 0.);
        member.sent = Some((order.command_id.clone(), order.playback_state != State::Playing, now));
        member.settles = member.settles.max(order.execute_at.max(now) + SETTLE);
        member.tell(json!({ "type": "transport_command", "command": order }));
        if let Some(double) = &mut member.double {
            double.pending.push_back(order);
        }
    }

    fn order_all(&mut self, action: &'static str, position: f64, at: f64, now: f64) {
        let order = self.order(action, position, at, now);
        self.command = Some(order.clone());
        for i in 0..self.members.len() {
            self.members[i].corrected = None;
            if self.members[i].watching() {
                self.send_to(i, &order, now);
            }
        }
    }

    /// Tells one member where the room is.
    fn sync(&mut self, i: usize, now: f64) {
        let waiting =
            self.members[i].waiting.clone().filter(|c| self.for_this_wait(c)).or_else(|| self.command.clone());
        match waiting {
            Some(order) if self.state == State::Waiting && order.selection_revision == self.revision => {
                self.send_to(i, &order, now);
            }
            _ => {
                let at = self.next_at(now);
                let action = if self.state == State::Playing { "play" } else { "pause" };
                let order = self.order(action, self.position(at), at, now);
                self.send_to(i, &order, now);
            }
        }
    }

    /// The seek sent to the one who stalled, while the others are paused.
    fn for_this_wait(&self, order: &Command) -> bool {
        self.state == State::Waiting
            && order.action == "seek"
            && self.command.as_ref().is_some_and(|room| {
                room.action == "pause" && room.issued_at == order.issued_at && room.command_id != order.command_id
            })
    }

    // ---- what members say ----------------------------------------------------------------

    /// The caller has checked that the session plays the file of the room.
    pub fn attach(&mut self, profile: &str, session: &str, now: f64) -> Result<(), Refusal> {
        let Some(i) = self.at(profile).filter(|&i| self.members[i].connected()) else { return Err("forbidden") };
        if self.phase != Phase::Playing {
            return Err("session does not match the room");
        }
        let others = self.others_watch(i);
        let waiting = self.state == State::Waiting;
        let member = &mut self.members[i];
        (member.ignore_wait, member.corrected) = (false, None);
        if member.session != session {
            member.session = session.to_owned();
            (member.ready, member.buffering, member.said) = (false, waiting, None);
            if self.state == State::Playing && others {
                member.stalled_at = Some(now);
            }
        }
        self.sync(i, now);
        self.members[i].syncing = true;
        self.changed(now);
        Ok(())
    }

    fn others_watch(&self, i: usize) -> bool {
        self.members.iter().enumerate().any(|(other, m)| other != i && m.watching())
    }

    /// `position` is what the member asks for, or where it is.
    pub fn transport(
        &mut self,
        profile: &str,
        action: &str,
        position: Option<f64>,
        paused: bool,
        now: f64,
    ) -> Result<(), Refusal> {
        let Some(i) = self.at(profile).filter(|&i| self.members[i].watching()) else { return Err("not attached") };
        let host = self.host == profile;
        if self.phase != Phase::Playing || !(host || self.guests_pause && (action != "seek" || self.guests_seek)) {
            return Err("transport not allowed");
        }
        self.members[i].syncing = false;
        let wanted = position.filter(|_| host || self.guests_seek);
        let waiting = self.state == State::Waiting;
        let pending = self.command.as_ref().filter(|c| waiting && c.action == "seek" && action == "seek");
        if pending.zip(wanted).is_some_and(|(c, at)| (c.position_seconds - at).abs() <= 1.) {
            return Ok(());
        }
        let at = self.next_at(now);
        let to = match wanted {
            Some(to) if action != "seek" && !self.paused => to + at - now,
            Some(to) => to,
            None => self.position(at),
        };
        (self.anchor, self.anchor_at) = (to.max(0.), at);
        let action = match action {
            "play" => {
                (self.resume_on_ready, self.paused, self.state, self.waits_since) = (true, false, State::Playing, None);
                "play"
            }
            "pause" => {
                (self.resume_on_ready, self.paused, self.state, self.waits_since) = (false, true, State::Paused, None);
                "pause"
            }
            "seek" => {
                if !waiting {
                    self.resume_on_ready = !paused;
                }
                (self.paused, self.state, self.waits_since) = (true, State::Waiting, Some(now));
                self.members.iter_mut().for_each(|m| m.ready = false);
                "seek"
            }
            _ => return Err("transport not allowed"),
        };
        self.held = action == "pause" || action == "seek" && !self.resume_on_ready;
        self.order_all(action, self.anchor, at, now);
        self.did(i, action, self.anchor);
        self.changed(now);
        Ok(())
    }

    /// The member, when it speaks of the session it attached.
    fn speaker(&mut self, profile: &str, session: &str, report: &Report, now: f64) -> Result<usize, Refusal> {
        let i = self.at(profile).filter(|&i| self.members[i].watching() && self.members[i].session == session);
        let i = i.ok_or("not attached")?;
        self.members[i].said = Some((report.position, report.paused, now));
        Ok(i)
    }

    /// Whether the member is where the room waits for it.
    fn accepts(&mut self, i: usize, report: &Report, now: f64) -> bool {
        let order = self.members[i].waiting.clone();
        if report.command.is_some() && report.command != order.as_ref().map(|c| c.command_id.clone()) {
            return false;
        }
        let Some(order) = order.filter(|c| c.action == "seek") else { return true };
        let gap = (report.position - order.position_seconds).abs();
        if self.members[i].profile != self.host {
            let near = if report.command.is_some() && self.for_this_wait(&order) { 5. } else { 1. };
            return gap <= near;
        }
        if gap > 1. && gap <= 15. {
            (self.anchor, self.anchor_at) = (report.position, now);
        }
        gap <= 15.
    }

    pub fn ready(&mut self, profile: &str, session: &str, report: &Report, now: f64) -> Result<(), Refusal> {
        let i = self.speaker(profile, session, report, now)?;
        if self.state == State::Waiting && !self.accepts(i, report, now) {
            return Ok(());
        }
        if self.state != State::Waiting && self.members[i].ignore_wait && !self.others_watch(i) {
            (self.anchor, self.anchor_at) = (report.position, now);
        }
        self.is_ready(i, now);
        Ok(())
    }

    fn is_ready(&mut self, i: usize, now: f64) {
        let member = &mut self.members[i];
        (member.ready, member.buffering, member.ignore_wait) = (true, false, false);
        let late = self.waits_since.is_some_and(|since| now - since >= DEADLINE);
        if !self.resume_if_ready(late, now) && self.state == State::Playing {
            self.sync(i, now);
            self.members[i].syncing = true;
        }
        self.changed(now);
    }

    /// Ends the wait once nobody is waited for, or without those who are late when `force`.
    fn resume_if_ready(&mut self, force: bool, now: f64) -> bool {
        if self.phase != Phase::Playing || self.state != State::Waiting {
            return false;
        }
        let ready = self.members.iter().filter(|m| m.watching() && m.ready).count();
        let late = self.members.iter().any(|m| m.watching() && !m.ignore_wait && !m.ready);
        if ready == 0 || late && !force {
            return false;
        }
        for member in self.members.iter_mut().filter(|m| m.watching() && !m.ready) {
            (member.ignore_wait, member.stalled_at) = (true, Some(now));
        }
        let at = self.next_at(now);
        (self.anchor_at, self.waits_since) = (at, None);
        self.paused = !self.resume_on_ready;
        self.state = if self.paused { State::Paused } else { State::Playing };
        self.order_all(if self.paused { "pause" } else { "play" }, self.anchor, at, now);
        true
    }

    pub fn state_report(&mut self, profile: &str, session: &str, report: &Report, now: f64) -> Result<(), Refusal> {
        let i = self.speaker(profile, session, report, now)?;
        if self.state == State::Waiting {
            if report.ready && self.accepts(i, report, now) {
                self.is_ready(i, now);
            }
            return Ok(());
        }
        let drift = (report.position - self.position(now)).abs();
        let mismatch = report.paused != self.paused;
        let settling = self.settling(i, report, now);
        let mut authority = self.members[i].profile == self.host;
        let member = &mut self.members[i];
        let caught = (!member.ready || member.buffering || member.ignore_wait) && !mismatch && drift <= 1.;
        if caught {
            (member.ready, member.buffering, member.ignore_wait) = (true, false, false);
        }
        if authority && member.syncing {
            let (sent, pauses) = member.sent.as_ref().map_or((None, false), |s| (Some(&s.0), s.1));
            let ran = report.command.is_some() && report.command.as_ref() == sent && report.paused == pauses;
            if ran && drift <= HOST_AUTHORITY || !mismatch && drift <= 1.5 {
                member.syncing = false;
            } else {
                authority = false;
            }
        } else if !mismatch && drift <= 1.5 {
            member.syncing = false;
        }
        authority &= !(member.ignore_wait || member.buffering || !mismatch && drift <= HOST_AUTHORITY || settling);
        if authority {
            let at = self.next_at(now);
            let position = report.position + if report.paused { 0. } else { at - now };
            self.held &= report.paused;
            (self.anchor, self.anchor_at) = (position, at);
            (self.paused, self.resume_on_ready) = (report.paused, !report.paused);
            self.state = if report.paused { State::Paused } else { State::Playing };
            self.order_all(if report.paused { "pause" } else { "play" }, position, at, now);
            self.changed(now);
            return Ok(());
        }
        let member = &mut self.members[i];
        if member.buffering && member.stalled_at.is_some_and(|at| now - at < DEADLINE) {
            member.strikes = 0;
        } else if settling {
        } else if !mismatch && drift <= 1. {
            (member.strikes, member.best_drift, member.corrected) = (0, 0., None);
        } else if !mismatch
            && !self.paused
            && drift <= CONVERGING
            && (member.best_drift == 0. || drift < member.best_drift - 0.1)
        {
            (member.best_drift, member.strikes) = (drift, 0);
        } else {
            member.strikes += 1;
            let due = member.corrected.is_none_or(|at| now - at >= CORRECTION_RETRY);
            if (mismatch || member.strikes >= 2) && due {
                member.corrected = Some(now);
                self.sync(i, now);
            }
        }
        if caught {
            self.changed(now);
        }
        Ok(())
    }

    /// Whether the report may describe what was before the last order.
    fn settling(&self, i: usize, report: &Report, now: f64) -> bool {
        let member = &self.members[i];
        let Some((name, pauses, sent)) = &member.sent else { return now < member.settles };
        if report.command.as_ref() == Some(name) && report.paused == *pauses {
            return false;
        }
        report.command.as_ref().is_some_and(|c| c != name) && now - sent < NAMED_WAIT || now < member.settles
    }

    pub fn buffers(&mut self, profile: &str, session: &str, report: &Report, now: f64) -> Result<(), Refusal> {
        let i = self.speaker(profile, session, report, now)?;
        if self.state == State::Paused {
            return Ok(());
        }
        let alone = !self.others_watch(i);
        let host = self.members[i].profile == self.host;
        let member = &mut self.members[i];
        (member.buffering, member.ready) = (true, false);
        if self.state != State::Waiting {
            let again = member.ignore_wait || member.stalled_at.is_some_and(|at| now - at < STALL_COOLDOWN);
            let spaced = self.waited_at.is_none_or(|at| now - at >= WAIT_SPACING);
            member.stalled_at = Some(now);
            if !alone && (again || !spaced) {
                (member.ignore_wait, member.corrected) = (true, None);
                self.changed(now);
                return Ok(());
            }
            member.ignore_wait = false;
            let at = self.next_at(now);
            let mut position = self.position(at);
            if (alone || host) && (report.position - self.position(now)).abs() <= 5. {
                position = report.position;
            }
            self.resume_on_ready = true;
            (self.paused, self.state, self.waits_since) = (true, State::Waiting, Some(now));
            (self.anchor, self.anchor_at) = (position, at);
            self.members.iter_mut().for_each(|m| m.ready = false);
            self.order_all("pause", position, at, now);
            if !alone {
                self.waited_at = Some(now);
                if !host {
                    // Only the one who stalled moves, to where the others wait.
                    let order = self.order("seek", position, at, now);
                    if let Some(double) = &mut self.members[i].double {
                        double.pending.clear();
                    }
                    self.send_to(i, &order, now);
                }
            }
        }
        self.changed(now);
        Ok(())
    }

    pub fn lobby_ready(&mut self, profile: &str, ready: bool, now: f64) {
        if let Some(i) = self.at(profile) {
            self.members[i].lobby_ready = ready;
            self.changed(now);
        }
    }

    // ---- a member who is made up ---------------------------------------------------------

    pub fn invent(&mut self, profile: &str, name: &str, now: f64) {
        self.let_in(profile, name);
        if let Some(i) = self.at(profile) {
            (self.members[i].double, self.members[i].gone) = (Some(Double::default()), None);
            self.did(i, "joined", 0.);
            self.changed(now);
            self.tick(now);
        }
    }

    pub fn dismiss(&mut self, profile: &str, now: f64) {
        if let Some(i) = self.at(profile).filter(|&i| self.members[i].double.is_some()) {
            self.did(i, "left", 0.);
            self.members.remove(i);
            self.resume_if_ready(false, now);
            self.changed(now);
        }
    }

    /// The film of the made up member stops for want of data, or goes on.
    pub fn stall(&mut self, profile: &str, stalled: bool, now: f64) -> Result<(), Refusal> {
        let i = self.at(profile).ok_or("no such member")?;
        let session = self.members[i].session.clone();
        let double = self.members[i].double.as_mut().ok_or("no such member")?;
        (double.position, double.since, double.playing) = (double.at(now), now, double.playing && !stalled);
        double.stalled = stalled;
        let report = Report { position: double.position, ..Report::default() };
        match stalled {
            true => self.buffers(profile, &session, &report, now),
            false => Ok(()),
        }
    }

    /// What time brings: the end of a wait, of the film or of the room. False once the room is over.
    pub fn tick(&mut self, now: f64) -> bool {
        let host = self.members.iter().find(|m| m.profile == self.host);
        if host.is_some_and(|h| !h.connected() && h.gone.is_some_and(|gone| now - gone > HOST_AWAY)) {
            self.close("host_left");
            return false;
        }
        for i in 0..self.members.len() {
            self.play_double(i, now);
        }
        if self.waits_since.is_some_and(|since| now - since >= DEADLINE) && self.resume_if_ready(true, now) {
            self.changed(now);
        }
        true
    }

    /// The film reached its end for the room.
    pub fn finished(&self, now: f64) -> bool {
        let end = self.chosen.as_ref().map_or(0., |c| c.duration);
        if self.phase != Phase::Playing || self.state == State::Waiting || now < self.anchor_at || end <= 2. {
            return false;
        }
        if self.paused { !self.held && self.anchor >= end - 2. } else { self.position(now) >= end + 1. }
    }

    fn play_double(&mut self, i: usize, now: f64) {
        let profile = self.members[i].profile.clone();
        let (phase, revision) = (self.phase, self.revision);
        let Some(double) = &self.members[i].double else { return };
        if phase != Phase::Playing {
            return;
        }
        let stalled = double.stalled;
        if self.members[i].session.is_empty() {
            let _ = self.attach(&profile, &format!("double-{profile}-{revision}"), now);
            return;
        }
        let state = self.state;
        let member = &mut self.members[i];
        let (waiting, session) = (member.waiting.clone(), member.session.clone());
        let unready = !member.ready || member.buffering;
        let Some(double) = &mut member.double else { return };
        while double.pending.front().is_some_and(|c| c.execute_at <= now) {
            let Some(order) = double.pending.pop_front() else { break };
            double.playing = order.playback_state == State::Playing && !stalled;
            let late = if double.playing { now - order.execute_at } else { 0. };
            (double.position, double.since) = (order.position_seconds + late, now);
            double.ran = Some(order.command_id);
        }
        let report =
            Report { position: double.at(now), paused: !double.playing, command: double.ran.clone(), ready: false };
        let ran = double.pending.is_empty() && double.ran.is_some();
        let arrived = waiting.is_none_or(|c| double.ran.as_deref() == Some(c.command_id.as_str()));
        if stalled || !ran || now - double.told < 0.4 {
            return;
        }
        let due = now - double.told >= 1.5;
        let ready = unready && (state != State::Waiting || arrived);
        if ready || due {
            double.told = now;
        }
        if ready {
            let _ = self.ready(&profile, &session, &report, now);
        } else if due {
            let _ = self.state_report(&profile, &session, &report, now);
        }
    }
}
