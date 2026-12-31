//! Rooms where several profiles watch the same thing at the same time. The server decides what plays and where; this
//! speaks its protocol and says what it hears. What to do about it is for the player.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use futures_util::{SinkExt, StreamExt};
use jiff::Timestamp;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{Error as SocketError, Message};

use crate::client::Client;
use crate::error::{Error, Result};
use crate::playback::uuid;
use crate::types::{
    EventsSocketTicket, RoomPlayback, WatchTogetherCapabilities, WatchTogetherCreateInputBody,
    WatchTogetherJoinInputBody, WatchTogetherPolicyInputBody, WatchTogetherRoomReadOutputBody,
    WatchTogetherRoomSnapshot, WatchTogetherSourceFallbackInputBody, WatchTogetherStageInputBody,
};

const PROTOCOL: &str = "silo.room.v2";
/// Proves that this profile was let in. Renewed by each reading of the room.
const PROOF: &str = "X-Room-Token";
/// Characters of a code, among those that are not mistaken for one another.
pub const CODE: usize = 8;

/// A proxy can take the connection and never answer.
const OPENING: Duration = Duration::from_secs(15);
/// The server pings well within this.
const SILENCE: Duration = Duration::from_secs(60);
const WAITS: [Duration; 4] =
    [Duration::from_millis(500), Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(5)];
/// A connection that lasted this long was a good one: the next loss is a new one.
const SETTLED: Duration = Duration::from_secs(5);
/// Seconds the two clocks of this PC may part by before it is said to have slept.
const SLEPT: f64 = 1.;

/// What one profile may do with rooms on this server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rooms {
    pub join: bool,
    pub open: bool,
}

/// How someone comes in.
#[derive(Clone, PartialEq, Eq)]
pub enum Invite {
    Code(String),
    Token(String),
}

impl Invite {
    /// From what was typed or pasted: a code, however it is spaced, or the whole link.
    pub fn read(typed: &str) -> Option<Self> {
        let typed = typed.trim();
        if let Some((_, query)) = typed.split_once('?') {
            let mut pairs = url::form_urlencoded::parse(query.as_bytes());
            let token = pairs.find(|(name, _)| name == "token").map(|(_, value)| value.into_owned());
            return token.filter(|token| !token.is_empty()).map(Self::Token);
        }
        let code: String = typed.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
        let known = |c: char| c.is_ascii_alphanumeric() && !matches!(c.to_ascii_uppercase(), 'I' | 'O' | '0' | '1');
        (code.len() == CODE && code.chars().all(known)).then(|| Self::Code(code.to_ascii_uppercase()))
    }
}

/// Who decides of play and pause. The host always does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guests {
    Watch,
    Pause,
    PauseAndSeek,
}

/// A room this profile is in.
pub struct Room {
    client: Client,
    id: String,
    proof: Mutex<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Play,
    Pause,
    Seek,
}

/// What the others are told of a member.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Deed {
    Joined,
    Left,
    Play,
    Pause,
    #[serde(alias = "skip_intro", alias = "skip_recap")]
    Seek,
}

/// What a member says to the room.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Say {
    /// The film is open here, in this session.
    AttachSession { session_id: String },
    /// Asks the room, everyone here included, to play, pause or move.
    TransportRequest { action: Action, position_seconds: f64, is_paused: bool },
    StateReport {
        #[serde(flatten)]
        at: At,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        is_ready: bool,
    },
    Ready {
        #[serde(flatten)]
        at: At,
    },
    /// The film stopped here for want of data.
    Buffering {
        #[serde(flatten)]
        at: At,
    },
    /// Plays from where the host had left the title.
    PartyStart { resume: bool },
    /// Asks again what time it is there: ours stopped for a while.
    #[serde(rename = "ping")]
    Time,
}

/// Where a member is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct At {
    pub session_id: String,
    pub position_seconds: f64,
    pub is_paused: bool,
    /// The last order carried out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_id: Option<String>,
}

/// An order of the room, to be carried out by everyone at the same instant.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub id: String,
    pub session: Option<String>,
    pub revision: i64,
    pub action: Action,
    /// Of the film, at `at`.
    pub position: f64,
    /// Seconds, on the clock of the server.
    pub at: f64,
    /// The room after the order.
    pub state: RoomPlayback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// The host closed the room, or it does not exist any more.
    Ended,
    /// The host has been away for too long.
    HostLeft,
    /// The same profile took this place from another device.
    Replaced,
    /// This profile may not come back.
    Refused,
    /// The session with the server is over.
    SignedOut,
    /// Left from here.
    Left,
}

#[derive(Clone, Debug)]
pub enum Heard {
    /// The socket is open: what was said before is forgotten, and the film has to be attached again.
    Connected,
    /// The socket is lost, and tried again.
    Lost,
    Room(Box<WatchTogetherRoomSnapshot>),
    Command(Command),
    Clock(ServerClock),
    /// Somebody else did this to the film.
    Did {
        who: String,
        what: Deed,
    },
    /// The room refused what was asked.
    Refused,
}

/// An instant on both clocks of this PC: the one that nobody sets, and stops while the PC sleeps, and the one that goes
/// on meanwhile, and that anybody can set.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub at: Instant,
    pub wall: SystemTime,
}

impl Moment {
    pub fn now() -> Self {
        Self { at: Instant::now(), wall: SystemTime::now() }
    }

    /// Whether the PC was awake from `before` to this one. A clock that was set looks the same as a sleep.
    pub fn follows(&self, before: &Self) -> bool {
        let steady = self.at.saturating_duration_since(before.at).as_secs_f64();
        let wall = match self.wall.duration_since(before.wall) {
            Ok(went) => went.as_secs_f64(),
            Err(back) => -back.duration().as_secs_f64(),
        };
        (wall - steady).abs() <= SLEPT
    }
}

impl std::ops::Add<Duration> for Moment {
    type Output = Self;

    fn add(self, wait: Duration) -> Self {
        Self { at: self.at + wait, wall: self.wall + wait }
    }
}

/// Reads the clock of the server on ours, for as long as this PC stays awake.
#[derive(Clone, Copy, Debug)]
pub struct ServerClock {
    zero: Instant,
    /// What the server said at `zero`.
    offset: f64,
    read: Moment,
}

impl ServerClock {
    /// `read` is when the server was last heard.
    pub fn new(zero: Instant, offset: f64, read: Moment) -> Self {
        Self { zero, offset, read }
    }

    pub fn at(&self, now: Instant) -> f64 {
        self.offset + now.saturating_duration_since(self.zero).as_secs_f64()
    }

    /// False after a sleep: it is late by as much.
    pub fn holds(&self, now: &Moment) -> bool {
        now.follows(&self.read)
    }
}

/// Seconds since 1970 of a time as the server writes it.
pub fn seconds(stamp: &str) -> Option<f64> {
    stamp.parse::<Timestamp>().ok().map(|time| time.as_microsecond() as f64 / 1e6)
}

impl Client {
    /// None of it on a server that does not know rooms.
    pub async fn rooms(&self) -> Result<Rooms> {
        let can: WatchTogetherCapabilities = match self.get("/watch-together/capabilities", &[]).await {
            Err(Error::Refused { status: 403..=405 | 501, .. }) => return Ok(Rooms::default()),
            answer => answer?,
        };
        let join = can.allowed && can.state == "available" && can.socket_protocol == PROTOCOL;
        Ok(Rooms { join, open: join && can.staged_selection })
    }

    pub async fn open_room(&self) -> Result<(Room, WatchTogetherRoomSnapshot)> {
        // The same name after a lost answer gives the same room.
        let id = uuid()?;
        let body = WatchTogetherCreateInputBody { room_id: &id, selection_mode: "host_pick" };
        let mut answer = self.post("/watch-together/rooms", &body).await;
        if matches!(answer, Err(Error::Offline)) {
            answer = self.post("/watch-together/rooms", &body).await;
        }
        Ok(self.enter(answer?))
    }

    pub async fn join_room(&self, invite: &Invite) -> Result<(Room, WatchTogetherRoomSnapshot)> {
        let body = match invite {
            Invite::Code(code) => WatchTogetherJoinInputBody { code: Some(code), join_token: None },
            Invite::Token(token) => WatchTogetherJoinInputBody { code: None, join_token: Some(token) },
        };
        Ok(self.enter(self.post("/watch-together/join", &body).await?))
    }

    fn enter(&self, answer: WatchTogetherRoomReadOutputBody) -> (Room, WatchTogetherRoomSnapshot) {
        let id = answer.room.room_id.clone();
        (Room { client: self.clone(), id, proof: Mutex::new(answer.room_access_token) }, answer.room)
    }
}

impl Room {
    fn proof(&self) -> String {
        self.proof.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Asks with the proof, which the answer renews.
    async fn ask(&self, method: Method, path: &str, body: Option<&Value>) -> Result<WatchTogetherRoomSnapshot> {
        let answer = self.client.with_headers(method, path, &[], &[(PROOF, &self.proof())], body).await?;
        let answer: WatchTogetherRoomReadOutputBody = answer.json().await?;
        *self.proof.lock().unwrap_or_else(PoisonError::into_inner) = answer.room_access_token;
        Ok(answer.room)
    }

    pub async fn read(&self) -> Result<WatchTogetherRoomSnapshot> {
        let id = &self.id;
        self.ask(Method::GET, &format!("/watch-together/rooms/{id}"), None).await
    }

    /// Chooses what everyone will see, without starting it.
    pub async fn stage(&self, content: &str, file: Option<&str>) -> Result<WatchTogetherRoomSnapshot> {
        let id = &self.id;
        let body = json!(WatchTogetherStageInputBody { content_id: content, file_id: file });
        self.ask(Method::PUT, &format!("/watch-together/rooms/{id}/staged-selection"), Some(&body)).await
    }

    /// Chooses another title while one plays, and starts it.
    pub async fn play(&self, content: &str, file: Option<&str>) -> Result<WatchTogetherRoomSnapshot> {
        let id = &self.id;
        let body = json!(WatchTogetherStageInputBody { content_id: content, file_id: file });
        self.ask(Method::PUT, &format!("/watch-together/rooms/{id}/selection"), Some(&body)).await
    }

    /// Starts what was chosen, for everyone, from its beginning.
    pub async fn start(&self) -> Result<WatchTogetherRoomSnapshot> {
        let id = &self.id;
        self.ask(Method::POST, &format!("/watch-together/rooms/{id}/playback/start"), None).await
    }

    /// Back to before the start, everyone still there.
    pub async fn stop(&self) -> Result<WatchTogetherRoomSnapshot> {
        let id = &self.id;
        self.ask(Method::POST, &format!("/watch-together/rooms/{id}/playback/stop"), None).await
    }

    pub async fn let_guests(&self, guests: Guests) -> Result<WatchTogetherRoomSnapshot> {
        let id = &self.id;
        let body = json!(WatchTogetherPolicyInputBody {
            guest_control_policy: if guests == Guests::Watch { "host_only" } else { "guest_play_pause" },
            guests_can_seek: guests == Guests::PauseAndSeek,
        });
        self.ask(Method::PATCH, &format!("/watch-together/rooms/{id}/policy"), Some(&body)).await
    }

    /// This file cannot play here, for a reason the server gave: another version for everyone, if there is one.
    pub async fn fall_back(&self, revision: i64, file: &str, reason: &str) -> Result<WatchTogetherRoomSnapshot> {
        let id = &self.id;
        let body =
            json!(WatchTogetherSourceFallbackInputBody { selection_revision: revision, failed_file_id: file, reason });
        self.ask(Method::POST, &format!("/watch-together/rooms/{id}/source-fallback"), Some(&body)).await
    }

    /// Ends the room for everyone.
    pub async fn close(&self) -> Result<()> {
        let id = &self.id;
        match self.client.tell(Method::DELETE, &format!("/watch-together/rooms/{id}")).await {
            Err(Error::Refused { status: 404 | 409, .. }) => Ok(()),
            answer => answer,
        }
    }

    /// Stays in the room until it is over, or until `says` is closed: that is how one leaves. `tell` returns false for
    /// the same.
    pub async fn attend(&self, mut says: UnboundedReceiver<Say>, mut tell: impl FnMut(Heard) -> bool) -> Over {
        let mut tries = 0;
        let mut clock = Clock::new();
        // What let us in is still fresh.
        let mut fresh = true;
        loop {
            let began = Instant::now();
            let end = self.connection(fresh, &mut says, &mut clock, &mut tell).await;
            fresh = false;
            if began.elapsed() >= SETTLED {
                tries = 0;
            }
            let again = match end {
                Ok(End::Over(over)) => return over,
                Ok(End::Again) => tries == 0,
                Ok(End::Later) => false,
                Err(Error::SignedOut | Error::Locked) => return Over::SignedOut,
                Err(Error::Refused { status: 403, .. }) => return Over::Refused,
                Err(Error::Refused { status: 404 | 409 | 410, .. }) => return Over::Ended,
                Err(error) => {
                    log::debug!("room: {error}");
                    false
                }
            };
            if !tell(Heard::Lost) {
                return Over::Left;
            }
            let wait = if again { Duration::ZERO } else { WAITS[tries.min(WAITS.len() - 1)] };
            tries += 1;
            // Leaving does not wait for the network.
            let left = async { while says.recv().await.is_some() {} };
            tokio::select! {
                () = left => return Over::Left,
                () = tokio::time::sleep(wait) => {}
            }
        }
    }

    async fn connection(
        &self,
        fresh: bool,
        says: &mut UnboundedReceiver<Say>,
        clock: &mut Clock,
        tell: &mut impl FnMut(Heard) -> bool,
    ) -> Result<End> {
        if !fresh {
            let room = self.read().await?;
            if !tell(Heard::Room(Box::new(room))) {
                return Ok(End::Over(Over::Left));
            }
        }
        let unexpected = |error: SocketError| Error::Unexpected(error.to_string());
        let id = &self.id;
        let path = format!("/watch-together/rooms/{id}/ws-ticket");
        let ticket = self.client.with_headers(Method::POST, &path, &[], &[(PROOF, &self.proof())], None).await?;
        let ticket: EventsSocketTicket = ticket.json().await?;
        let address = self.client.socket_url(&format!("/watch-together/rooms/{id}/ws"));
        let mut request = address.into_client_request().map_err(unexpected)?;
        let offered = format!("{}, silo.ticket.{}", ticket.protocol, ticket.ticket);
        // The error would show the ticket.
        let offered = HeaderValue::from_str(&offered).map_err(|_| Error::Unexpected("a strange ticket".to_owned()))?;
        request.headers_mut().insert("Sec-WebSocket-Protocol", offered);
        let opened = tokio::time::timeout(OPENING, connect_async(request)).await;
        let (mut socket, _) =
            opened.map_err(|_| Error::Unexpected("the socket does not open".to_owned()))?.map_err(unexpected)?;

        // The next episode waits for the host here: nothing is prepared in advance.
        let hello = json!({ "type": "party_features", "preparation": false });
        socket.send(Message::text(hello.to_string())).await.map_err(unexpected)?;
        // What was said to a dead socket is out of date.
        while says.try_recv().is_ok() {}
        if !tell(Heard::Connected) {
            return Ok(End::Over(Over::Left));
        }
        let mut next_ping = tokio::time::Instant::now();
        let mut heard = next_ping;
        loop {
            let message = tokio::select! {
                say = says.recv() => {
                    let Some(say) = say else {
                        // The server takes a closed socket for a member who left.
                        let _ = tokio::time::timeout(SETTLED, socket.close(None)).await;
                        return Ok(End::Over(Over::Left));
                    };
                    if say == Say::Time {
                        next_ping = tokio::time::Instant::now();
                        continue;
                    }
                    let mut frame = serde_json::to_value(&say).map_err(|error| Error::Unexpected(error.to_string()))?;
                    if let Say::PartyStart { .. } = say {
                        frame["request_id"] = uuid()?.into();
                    }
                    if socket.send(Message::text(frame.to_string())).await.is_err() {
                        return Ok(End::Later);
                    }
                    continue;
                }
                () = tokio::time::sleep_until(next_ping) => {
                    let ping = json!({ "type": "ping", "client_sent_at": clock.send(Moment::now()) });
                    if socket.send(Message::text(ping.to_string())).await.is_err() {
                        return Ok(End::Later);
                    }
                    next_ping = tokio::time::Instant::now() + clock.pause();
                    continue;
                }
                () = tokio::time::sleep_until(heard + SILENCE) => return Ok(End::Later),
                message = socket.next() => message,
            };
            heard = tokio::time::Instant::now();
            let text = match message {
                Some(Ok(Message::Text(text))) => text,
                Some(Ok(Message::Close(frame))) => {
                    return match frame.map(|f| u16::from(f.code)) {
                        // Its time was over, or what the profile may do changed: a new ticket settles it.
                        Some(4001 | 4003) => Ok(End::Again),
                        Some(4002) => self.client.renew_now().await.map(|()| End::Again),
                        _ => Ok(End::Later),
                    };
                }
                Some(Ok(_)) => continue,
                Some(Err(_)) | None => return Ok(End::Later),
            };
            let Some(heard) = read(&text, clock) else { continue };
            let go_on = match heard {
                Frame::Over(over) => return Ok(End::Over(over)),
                Frame::Heard(heard) => tell(heard),
            };
            if !go_on {
                return Ok(End::Over(Over::Left));
            }
        }
    }
}

/// How a connection ended.
enum End {
    Again,
    Later,
    Over(Over),
}

enum Frame {
    Heard(Heard),
    Over(Over),
}

/// What a frame says. None for what this version does not use, and for what it cannot read.
fn read(text: &str, clock: &mut Clock) -> Option<Frame> {
    #[derive(Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    enum Raw {
        Snapshot {
            room: Box<WatchTogetherRoomSnapshot>,
        },
        TransportCommand {
            command: RawCommand,
        },
        Pong {
            client_sent_at: String,
            server_received_at: String,
            server_sent_at: String,
        },
        RoomClosed {
            reason: Option<String>,
        },
        ConnectionReplaced,
        RoomActivity {
            actor_name: String,
            action: Deed,
        },
        Error {},
        #[serde(other)]
        Other,
    }
    #[derive(Deserialize)]
    struct RawCommand {
        command_id: String,
        session_id: Option<String>,
        selection_revision: i64,
        action: Action,
        position_seconds: f64,
        execute_at: String,
        playback_state: RoomPlayback,
    }
    let raw = serde_json::from_str(text).inspect_err(|error| log::debug!("room: a frame was not read: {error}"));
    Some(match raw.ok()? {
        Raw::Snapshot { room } => Frame::Heard(Heard::Room(room)),
        Raw::TransportCommand { command } => Frame::Heard(Heard::Command(Command {
            id: command.command_id,
            session: command.session_id.filter(|id| !id.is_empty()),
            revision: command.selection_revision,
            action: command.action,
            position: command.position_seconds,
            at: seconds(&command.execute_at)?,
            state: command.playback_state,
        })),
        Raw::Pong { client_sent_at, server_received_at, server_sent_at } => {
            let (came, left) = (seconds(&server_received_at)?, seconds(&server_sent_at)?);
            Frame::Heard(Heard::Clock(clock.hear(&client_sent_at, Moment::now(), came, left)?))
        }
        Raw::RoomClosed { reason } if reason.as_deref() == Some("host_left") => Frame::Over(Over::HostLeft),
        Raw::RoomClosed { .. } => Frame::Over(Over::Ended),
        Raw::ConnectionReplaced => Frame::Over(Over::Replaced),
        Raw::RoomActivity { actor_name, action } => Frame::Heard(Heard::Did { who: actor_name, what: action }),
        Raw::Error {} => Frame::Heard(Heard::Refused),
        Raw::Other => return None,
    })
}

const SAMPLES: usize = 8;
/// The first ones come close together: until then, orders are carried out on a guess.
const FIRST_SAMPLES: u32 = 4;
const TOO_LONG: f64 = 5.;
/// What the two halves of a journey may differ by, on top of their length, before the server's clock was changed.
const TOLERANCE: f64 = 0.05;

/// What time it is on the server, from the journeys of small messages. The quickest one is the least wrong.
struct Clock {
    zero: Instant,
    sent: Option<(u32, Moment)>,
    serial: u32,
    /// When a sample was last taken.
    last: Option<Moment>,
    asked: u32,
    /// Length of the journey and offset, in seconds.
    samples: VecDeque<(f64, f64)>,
}

impl Clock {
    fn new() -> Self {
        Self { zero: Instant::now(), sent: None, serial: 0, last: None, asked: 0, samples: VecDeque::new() }
    }

    /// Names a message that leaves now.
    fn send(&mut self, now: Moment) -> String {
        self.wake(&now);
        self.serial += 1;
        self.asked += 1;
        self.sent = Some((self.serial, now));
        self.serial.to_string()
    }

    fn pause(&self) -> Duration {
        Duration::from_secs(if self.asked < FIRST_SAMPLES { 2 } else { 15 })
    }

    /// What was measured before a sleep is wrong after it.
    fn wake(&mut self, now: &Moment) {
        if self.last.is_some_and(|last| !now.follows(&last)) {
            (self.last, self.asked) = (None, 0);
            self.samples.clear();
        }
    }

    fn hear(&mut self, name: &str, now: Moment, came: f64, left: f64) -> Option<ServerClock> {
        self.wake(&now);
        let (_, sent) = self.sent.take_if(|(serial, _)| serial.to_string() == name)?;
        // An answer that waited while this PC slept.
        if !now.follows(&sent) {
            return None;
        }
        let read = now;
        let since = |at: Instant| at.saturating_duration_since(self.zero).as_secs_f64();
        let (sent, now) = (since(sent.at), since(now.at));
        let journey = (now - sent) - (left - came);
        if !(-0.002..=TOO_LONG).contains(&journey) {
            return None;
        }
        let sample = (journey.max(0.), ((came - sent) + (left - now)) / 2.);
        let known = self.best();
        if known.is_some_and(|best| (best.1 - sample.1).abs() > (best.0 + sample.0) / 2. + TOLERANCE) {
            self.samples.clear();
        }
        self.last = Some(read);
        self.samples.push_back(sample);
        if self.samples.len() > SAMPLES {
            self.samples.pop_front();
        }
        self.best().map(|(_, offset)| ServerClock::new(self.zero, offset, read))
    }

    fn best(&self) -> Option<(f64, f64)> {
        self.samples.iter().copied().min_by(|a, b| a.0.total_cmp(&b.0))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Arc;

    use mock_silo::{DOUBLE, Mock, Options, RoomsMode};
    use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

    use super::*;
    use crate::playback::{AUTO, Attempt, Opened, Wanted};
    use crate::types::RoomPhase;
    use crate::{Proof, Url};

    const FILM: &str = "aiguilles";

    async fn ready() -> (Mock, Client) {
        let mock = Mock::start(Options::default()).unwrap();
        let client = Client::new(Url::parse(&mock.url()).unwrap(), None, None, || {}).unwrap();
        client.sign_in(mock_silo::USERNAME, mock_silo::PASSWORD).await.unwrap();
        (mock, client.acting_as(Some(Proof { id: "pr-camille".into(), token: None })))
    }

    /// Someone in a room, and what they hear.
    struct Seat {
        says: UnboundedSender<Say>,
        heard: UnboundedReceiver<Heard>,
        over: tokio::task::JoinHandle<Over>,
        clock: Option<ServerClock>,
    }

    impl Seat {
        fn take(room: &Arc<Room>) -> Self {
            let ((says, hears), (tell, heard)) = (unbounded_channel(), unbounded_channel());
            let room = room.clone();
            let over = tokio::spawn(async move { room.attend(hears, move |what| tell.send(what).is_ok()).await });
            Self { says, heard, over, clock: None }
        }

        async fn until<T>(&mut self, mut found: impl FnMut(Heard) -> Option<T>) -> T {
            let search = async {
                loop {
                    let heard = self.heard.recv().await.expect("the room is over");
                    if let Heard::Clock(clock) = heard {
                        self.clock = Some(clock);
                    }
                    if let Some(found) = found(heard) {
                        return found;
                    }
                }
            };
            tokio::time::timeout(Duration::from_secs(15), search).await.expect("nothing of the sort was heard")
        }

        async fn connected(&mut self) {
            self.until(|h| matches!(h, Heard::Connected).then_some(())).await;
        }

        async fn room(&mut self, like: impl Fn(&WatchTogetherRoomSnapshot) -> bool) -> WatchTogetherRoomSnapshot {
            self.until(|h| if let Heard::Room(room) = h { Some(*room).filter(&like) } else { None }).await
        }

        async fn order(&mut self, like: impl Fn(&Command) -> bool) -> Command {
            self.until(|h| if let Heard::Command(order) = h { Some(order).filter(&like) } else { None }).await
        }
    }

    async fn play(client: &Client, room: &WatchTogetherRoomSnapshot) -> (Box<Attempt>, String) {
        let wanted = Wanted {
            id: uuid().unwrap(),
            file: room.selected_file_id.clone().unwrap(),
            position: 0.,
            audio: None,
            subtitle: None,
            quality: AUTO.into(),
            fixed: true,
        };
        let Opened::Ready(attempt) = Attempt::start(client, Arc::default(), &wanted).await.unwrap() else {
            panic!("refused")
        };
        let session = attempt.session().to_owned();
        (attempt, session)
    }

    #[tokio::test]
    async fn a_server_without_rooms_offers_none() {
        let (mock, client) = ready().await;
        assert_eq!(client.rooms().await.unwrap(), Rooms { join: true, open: true });
        mock.set_rooms(RoomsMode::JoinOnly);
        assert_eq!(client.rooms().await.unwrap(), Rooms { join: true, open: false });
        mock.set_rooms(RoomsMode::Off);
        assert_eq!(client.rooms().await.unwrap(), Rooms::default());
        mock.fail("/watch-together/capabilities", 404, 1);
        assert_eq!(client.rooms().await.unwrap(), Rooms::default());
    }

    #[tokio::test]
    async fn a_room_plays_for_two_and_outlives_a_lost_socket() {
        let (mock, client) = ready().await;
        // Its clock is not ours.
        mock.set_ahead(3600.);
        let file = client.watch(FILM).await.unwrap().versions[0].file_id.clone();
        let (room, _) = client.open_room().await.unwrap();
        let staged = room.stage(FILM, Some(&file)).await.unwrap();
        assert_eq!((staged.phase, staged.selected_file_id.as_ref()), (RoomPhase::Lobby, Some(&file)));
        let room = Arc::new(room);
        let mut seat = Seat::take(&room);
        seat.connected().await;
        mock.room("join", None).unwrap();
        let two = seat.room(|r| r.members.len() == 2).await;
        assert!(two.members[0].is_host && two.members[0].is_self && two.members[1].profile_id == DOUBLE);
        // The number of the socket is the text of the answers.
        assert_eq!(two.selected_file_id.as_ref(), Some(&file));

        let started = room.start().await.unwrap();
        assert_eq!((started.phase, started.playback_state), (RoomPhase::Playing, RoomPlayback::Waiting));
        let (_attempt, session) = play(&client, &started).await;
        seat.says.send(Say::AttachSession { session_id: session.clone() }).unwrap();
        let wait = seat.order(|c| c.state == RoomPlayback::Waiting).await;
        let at = At { session_id: session.clone(), position_seconds: 0., is_paused: true, command_id: Some(wait.id) };
        seat.says.send(Say::Ready { at }).unwrap();
        let play = seat.order(|c| c.action == Action::Play).await;
        let ahead = play.at - seat.clock.unwrap().at(Instant::now());
        assert!((0. ..=0.6).contains(&ahead), "{ahead}");

        let seek = Say::TransportRequest { action: Action::Seek, position_seconds: 600., is_paused: false };
        seat.says.send(seek).unwrap();
        let seek = seat.order(|c| c.action == Action::Seek).await;
        assert_eq!((seek.position, seek.state), (600., RoomPlayback::Waiting));

        mock.room("cut", None).unwrap();
        seat.until(|h| matches!(h, Heard::Lost).then_some(())).await;
        seat.connected().await;
        seat.says.send(Say::AttachSession { session_id: session.clone() }).unwrap();
        // It is told again what it may have missed: the room may have gone on without it.
        let missed = seat.order(|_| true).await.position;
        assert!((600. ..602.).contains(&missed), "{missed}");

        room.close().await.unwrap();
        assert_eq!(seat.over.await.unwrap(), Over::Ended);
        room.close().await.unwrap();
        assert!(matches!(room.read().await, Err(Error::Refused { status: 404, .. })));
    }

    #[tokio::test]
    async fn an_invite_opens_and_leaving_is_heard() {
        let (mock, client) = ready().await;
        let code = mock.foreign_room(FILM).unwrap();
        let spaced = format!(" {}-{} ", code[..4].to_lowercase(), &code[4..]);
        let (room, seen) = client.join_room(&Invite::read(&spaced).unwrap()).await.unwrap();
        assert!(!seen.self_can_manage_room && seen.invite_path.is_none());
        assert!(matches!(room.stage(FILM, None).await, Err(Error::Refused { status: 403, .. })));
        let mut seat = Seat::take(&Arc::new(room));
        seat.connected().await;
        assert_eq!(mock.room("state", None).unwrap()["members"].as_array().unwrap().len(), 2);
        drop(seat.says);
        assert_eq!(seat.over.await.unwrap(), Over::Left);
        let left = async {
            while mock.room("state", None).unwrap()["members"][1]["connected"] != false {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), left).await.unwrap();
        let nowhere = Invite::Code("ABCDEFGH".into());
        assert!(matches!(client.join_room(&nowhere).await, Err(Error::Refused { status: 404, .. })));
    }

    #[tokio::test]
    async fn another_device_takes_the_place() {
        let (_mock, client) = ready().await;
        let (room, seen) = client.open_room().await.unwrap();
        let mut first = Seat::take(&Arc::new(room));
        first.connected().await;
        let token = seen.invite_path.unwrap();
        let link = format!("{}{}", client.base().as_str().trim_end_matches('/'), token.0);
        assert_eq!(format!("{token:?}"), "…");
        let (room, _) = client.join_room(&Invite::read(&link).unwrap()).await.unwrap();
        let mut second = Seat::take(&Arc::new(room));
        second.connected().await;
        assert_eq!(first.over.await.unwrap(), Over::Replaced);
        assert!(!second.over.is_finished());
    }

    #[test]
    fn a_code_is_read_however_it_is_written() {
        assert!(Invite::read("abcd efgh") == Some(Invite::Code("ABCDEFGH".into())));
        assert!(
            Invite::read("https://films.example/rooms/join?token=aB%2Bc&x=1") == Some(Invite::Token("aB+c".into()))
        );
        for no in ["", "abcdefg", "abcdefgo", "un film", "https://films.example/?q=1"] {
            assert!(Invite::read(no).is_none(), "{no}");
        }
    }

    #[test]
    fn the_quickest_journey_gives_the_time() {
        let mut clock = Clock::new();
        let zero = Moment { at: clock.zero, wall: SystemTime::now() };
        let mut hear = |sent: f64, back: f64, server: f64| {
            let name = clock.send(zero + Duration::from_secs_f64(sent));
            clock.hear(&name, zero + Duration::from_secs_f64(back), server, server).map(|c| c.at(zero.at))
        };
        // 100 ms each way, on a clock 1000 s ahead.
        assert!((hear(1., 1.2, 1001.1).unwrap() - 1000.).abs() < 1e-6);
        // A slow answer does not count.
        assert!((hear(3., 4., 1003.1).unwrap() - 1000.).abs() < 1e-6);
        assert!(hear(5., 11., 1008.).is_none());
        // The clock of the server was set: what was known is wrong.
        assert!((hear(12., 12.2, 5012.1).unwrap() - 5000.).abs() < 1e-6);
        assert!(clock.hear("1", zero, 0., 0.).is_none());
    }

    #[test]
    fn a_sleep_is_not_taken_for_the_time_it_did_not_count() {
        let mut clock = Clock::new();
        let zero = Moment { at: clock.zero, wall: SystemTime::now() };
        let at = |seconds: f64| zero + Duration::from_secs_f64(seconds);
        // Ours stopped for 20 s; the one of the server did not.
        let slept = |seconds: f64| Moment { wall: at(seconds + 20.).wall, ..at(seconds) };
        for _ in 0..FIRST_SAMPLES {
            let name = clock.send(at(1.));
            clock.hear(&name, at(1.2), 1001.1, 1001.1).unwrap();
        }
        let name = clock.send(at(2.));
        let before = clock.hear(&name, at(2.2), 1002.1, 1002.1).unwrap();
        assert!(before.holds(&at(300.)) && !before.holds(&slept(2.5)));
        assert_eq!(clock.pause(), Duration::from_secs(15));
        // An answer that came during the sleep, and is only read now.
        let name = clock.send(at(2.4));
        assert!(clock.hear(&name, slept(2.5), 1002.5, 1002.5).is_none());
        // The next one is slower than all those before, and still the only one that is right.
        let name = clock.send(slept(3.));
        assert_eq!(clock.pause(), Duration::from_secs(2), "the first ones come close together again");
        let after = clock.hear(&name, slept(4.), 1023.5, 1023.5).unwrap();
        assert!((after.at(zero.at) - 1020.).abs() < 1e-6 && after.holds(&slept(5.)), "{after:?}");
        // A clock that was set back is not trusted either.
        assert!(!after.holds(&at(5.)));
    }
}
