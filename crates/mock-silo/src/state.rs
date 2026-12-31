//! What the server knows: the immutable catalog, and everything a client can change.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::{broadcast, watch};

use crate::art::Art;
use crate::auth::Account;
use crate::data::{Catalog, Node};
use crate::media::Media;
use crate::room::{Chosen, Room, letters};
use crate::{Error, Options};

/// What `POST /playback/start` answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackMode {
    /// The file as it is, with range requests.
    #[default]
    Direct,
    /// `201` with a refusal.
    Refuse,
    /// A plan that says it transcodes; it points at the same file.
    Transcode,
    /// A plan whose stream fails until the client replans.
    FailThenRepair,
    /// The file as it is, and a refusal for any other quality.
    RefuseQuality,
    /// A refusal for now: the account already watches as many films as it may.
    Busy,
}

/// What the server says of watching together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RoomsMode {
    #[default]
    Full,
    /// This session may join a room and not open one.
    JoinOnly,
    Off,
}

/// The profile of the member who is made up.
pub const DOUBLE: &str = "pr-noe";
const DOUBLE_NAME: &str = "Noé";

/// One received request.
#[derive(Debug, Clone, Serialize)]
pub struct LogEntry {
    pub method: String,
    pub path: String,
    /// 0 when the connection was dropped without an answer.
    pub status: u16,
}

pub(crate) const LOG_LIMIT: usize = 2000;

#[derive(Default)]
pub(crate) struct Switches {
    pub slow: Option<Duration>,
    pub failures: Vec<Failure>,
    pub playback: PlaybackMode,
    pub rooms: RoomsMode,
    /// How far ahead the clock of the rooms is, in seconds.
    pub ahead: f64,
}

pub(crate) struct Failure {
    pub path: String,
    pub status: u16,
    pub times: u32,
}

pub(crate) struct Session {
    pub refresh_generation: u64,
    pub revoked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeviceStatus {
    Pending,
    Approved,
    Consumed,
    Canceled,
    Expired,
}

pub(crate) struct DeviceLogin {
    pub device_code: String,
    pub status: DeviceStatus,
    pub started: Timestamp,
    pub expires: Timestamp,
}

#[derive(Default)]
pub(crate) struct PinAttempts {
    pub wrong: u32,
    pub window_ends: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub(crate) struct Progress {
    pub position: f64,
    pub duration: f64,
    pub completed: bool,
    pub updated_at: Timestamp,
}

/// One line of the history. Progress has only the last state of a title: this stays when the title is marked unwatched.
#[derive(Debug, Clone)]
pub(crate) struct Play {
    pub item: String,
    pub at: Timestamp,
    pub duration: f64,
    pub completed: bool,
    /// `playback` or `manual`.
    pub source: &'static str,
}

/// What belongs to one household profile.
#[derive(Default, Clone)]
pub(crate) struct ProfileData {
    pub progress: BTreeMap<String, Progress>,
    pub history: Vec<Play>,
    pub watchlist: BTreeMap<String, Timestamp>,
    pub favorites: BTreeMap<String, Timestamp>,
    /// Films and series taken out of what to go on with, until they are played again.
    pub dismissed: BTreeMap<String, Timestamp>,
    /// From 1 to 10.
    pub ratings: BTreeMap<String, (u8, Timestamp)>,
    pub settings: BTreeMap<String, Value>,
}

/// Past this share of the runtime a title counts as watched.
const COMPLETED_AT: f64 = 0.9;

impl ProfileData {
    /// Writes in the history the state a title is in.
    pub fn watched(&mut self, id: &str, source: &'static str) {
        if let Some(p) = self.progress.get(id) {
            let play =
                Play { item: id.to_owned(), at: p.updated_at, duration: p.duration, completed: p.completed, source };
            self.history.push(play);
        }
    }

    /// Keeps a resume position; a report older than what is stored is ignored.
    pub fn record(&mut self, id: &str, position: f64, duration: f64, at: Timestamp) {
        let done = duration > 0.0 && position >= duration * COMPLETED_AT;
        let entry = self.progress.entry(id.to_owned()).or_insert(Progress {
            position: 0.0,
            duration,
            completed: false,
            updated_at: at,
        });
        if at >= entry.updated_at {
            entry.position = if done { 0.0 } else { position };
            entry.duration = duration;
            entry.completed |= done;
            entry.updated_at = at;
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct MediaRequest {
    pub id: String,
    pub media_type: String,
    pub tmdb_id: u32,
    pub title: String,
    pub year: Option<u16>,
    pub overview: String,
    pub seasons: Vec<u32>,
    pub profile: String,
    pub created: Timestamp,
    /// When the download begins; before that the request is waiting.
    pub downloads_from: Option<Timestamp>,
    pub outcome: &'static str,
}

pub(crate) struct PlaySession {
    pub profile: String,
    pub attempt_id: String,
    /// Digest of the start request, to tell a retry from a reused attempt id.
    pub request: u64,
    pub content_id: String,
    pub file_id: String,
    pub client_features: Vec<String>,
    /// False when the client keeps resume positions itself.
    pub persist: bool,
    /// Where it was started: what a stop keeps when nothing was ever reported.
    pub started_at: f64,
    pub plan_number: u32,
    pub decision: Value,
    pub replans: HashMap<String, Value>,
    pub sample: Option<Sample>,
    /// The stop receipt: the session is over once it is set.
    pub stopped: Option<Value>,
    /// The stream answers an error until the client replans.
    pub broken: bool,
    /// Lines of the picture that is sent, when they are not those of the file.
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub(crate) struct Sample {
    pub sequence: i64,
    pub position: f64,
    pub is_paused: bool,
}

/// A subtitle fetched through the search.
pub(crate) struct Downloaded {
    pub id: String,
    pub file_id: String,
    pub language: String,
    pub provider: String,
    pub release_name: String,
    pub hearing_impaired: bool,
    pub score: f64,
    pub created: Timestamp,
}

/// A row of the download registry.
#[derive(Debug, Clone)]
pub(crate) struct Download {
    pub id: String,
    /// Absent for a one-off download, which no device keeps track of.
    pub device: Option<String>,
    pub profile: String,
    pub content_id: String,
    pub episode_id: Option<String>,
    pub file_id: String,
    pub quality: String,
    pub batch_id: Option<String>,
    pub revision: u32,
    pub created: Timestamp,
    /// When a prepared version is ready; the source needs no preparation.
    pub ready_at: Timestamp,
    pub status: &'static str,
    pub status_event_at: Option<Timestamp>,
    pub completed_at: Option<Timestamp>,
}

/// What the events sockets are told.
#[derive(Debug, Clone)]
pub(crate) enum Signal {
    Event {
        channel: &'static str,
        name: &'static str,
        /// Set when only one profile may hear it.
        profile: Option<String>,
        data: Value,
    },
    /// Ends every socket with this close code.
    Close(u16),
}

/// A pass for one socket.
pub(crate) struct Ticket {
    pub account: Account,
    pub profile: Option<String>,
    /// The only room it opens, when it is not for the events.
    pub room: Option<String>,
    pub expires: Timestamp,
}

#[derive(Default)]
pub(crate) struct Store {
    pub rooms: HashMap<String, Room>,
    pub tickets: HashMap<String, Ticket>,
    /// The request changes already announced: request id and notification type.
    pub announced: HashSet<(String, &'static str)>,
    pub downloads: Vec<Download>,
    pub playback: HashMap<String, PlaySession>,
    pub subtitles: Vec<Downloaded>,
    pub sessions: HashMap<String, Session>,
    pub revoked_before_us: i64,
    pub serial: u64,
    pub devices: Vec<DeviceLogin>,
    pub pins: HashMap<String, PinAttempts>,
    pub profiles: HashMap<String, ProfileData>,
    pub requests: Vec<MediaRequest>,
    pub log: VecDeque<LogEntry>,
}

impl Store {
    pub fn next_serial(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    pub fn profile(&mut self, id: &str) -> &mut ProfileData {
        self.profiles.entry(id.to_owned()).or_default()
    }

    pub fn record(&mut self, method: &str, path: &str, status: u16) {
        if self.log.len() >= LOG_LIMIT {
            self.log.pop_front();
        }
        self.log.push_back(LogEntry { method: method.to_owned(), path: path.to_owned(), status });
    }
}

pub(crate) struct App {
    pub options: Options,
    pub catalog: Catalog,
    pub art: Art,
    pub media: Media,
    store: Mutex<Store>,
    switches: Mutex<Switches>,
    pub offline: watch::Sender<bool>,
    pub events: broadcast::Sender<Signal>,
    pub started: Timestamp,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic in one handler must not take the whole server down with it.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl App {
    pub fn new(options: Options) -> Result<Self, Error> {
        let media = Media::new(options.media_dir.clone());
        let catalog = Catalog::load(options.extra_titles)?;
        let mut store = Store::default();
        seed(&mut store, &catalog, &media, &options);
        Ok(Self {
            options,
            catalog,
            art: Art::default(),
            media,
            store: Mutex::new(store),
            switches: Mutex::new(Switches::default()),
            offline: watch::Sender::new(false),
            events: broadcast::Sender::new(64),
            started: Timestamp::now(),
        })
    }

    pub fn publish(&self, channel: &'static str, name: &'static str, profile: Option<&str>, data: Value) {
        // No socket open is not a failure.
        let _ = self.events.send(Signal::Event { channel, name, profile: profile.map(str::to_owned), data });
    }

    /// Tells the profile's sockets that its history or lists moved. `extra` holds the new flag.
    pub fn user_changed(&self, profile: &str, content_id: &str, change: &str, extra: Value) {
        let series = self.catalog.find(content_id).map(|n| n.title().id.clone()).filter(|id| id != content_id);
        let mut data = json!({ "profile_id": profile, "content_id": content_id, "change": change });
        if let Some(series) = series {
            data["series_id"] = json!(series);
        }
        if let (Some(all), Value::Object(more)) = (data.as_object_mut(), extra) {
            all.extend(more);
        }
        self.publish("user_state", "user_state.changed", Some(profile), data);
    }

    /// Ends the request of a title badly.
    pub fn settle(&self, title: &str, outcome: &'static str) -> bool {
        let mut store = self.store();
        let found = store.requests.iter_mut().find(|r| r.title == title);
        found.map(|r| r.outcome = outcome).is_some()
    }

    /// Tells every socket that a title of the library changed.
    pub fn item_changed(&self, content_id: &str) -> bool {
        let Some(node) = self.catalog.find(content_id) else {
            return false;
        };
        let data = json!({
            "library_id": node.title().library_id(),
            "content_id": content_id,
            "change": "metadata_updated",
        });
        self.publish("catalog", "catalog.item.changed", None, data);
        true
    }

    pub fn close_events(&self, code: u16) {
        let _ = self.events.send(Signal::Close(code));
    }

    pub fn store(&self) -> MutexGuard<'_, Store> {
        lock(&self.store)
    }

    pub fn switches(&self) -> MutexGuard<'_, Switches> {
        lock(&self.switches)
    }

    pub fn set_offline(&self, offline: bool) {
        self.offline.send_replace(offline);
    }

    pub fn is_offline(&self) -> bool {
        *self.offline.borrow()
    }

    pub fn add_failure(&self, path: &str, status: u16, times: u32) {
        let mut switches = self.switches();
        switches.failures.retain(|f| f.path != path);
        if times > 0 {
            switches.failures.push(Failure { path: path.to_owned(), status, times });
        }
    }

    /// The status to answer instead of serving `path`, counting the use down.
    pub fn take_failure(&self, path: &str) -> Option<u16> {
        let mut switches = self.switches();
        let found = switches
            .failures
            .iter_mut()
            .find(|f| f.path.strip_suffix('*').map_or(f.path == path, |prefix| path.starts_with(prefix)))?;
        found.times -= 1;
        let status = found.status;
        switches.failures.retain(|f| f.times > 0);
        Some(status)
    }

    /// Now, for the rooms: seconds since 1970 on the clock of the server.
    pub fn room_time(&self) -> f64 {
        Timestamp::now().as_microsecond() as f64 / 1e6 + self.switches().ahead
    }

    /// What somebody else does in the only room, or what happens to it. Returns the room afterwards.
    pub fn act_in_room(&self, act: &str, at: Option<f64>) -> Option<Value> {
        let now = self.room_time();
        let mut store = self.store();
        let id = store.rooms.keys().next()?.clone();
        let room = store.rooms.get_mut(&id)?;
        let _ = match act {
            "state" => Ok(()),
            "join" => {
                room.invent(DOUBLE, DOUBLE_NAME, now);
                Ok(())
            }
            "leave" => {
                room.dismiss(DOUBLE, now);
                Ok(())
            }
            "play" | "pause" | "seek" => room.transport(DOUBLE, act, at, false, now),
            "stall" => room.stall(DOUBLE, true, now),
            "recover" => room.stall(DOUBLE, false, now),
            "start" => room.start(false, now),
            "guests" => {
                room.let_guests(true, true, now);
                Ok(())
            }
            "stop" => {
                room.stop(None, false, now);
                Ok(())
            }
            "cut" => {
                room.cut(None);
                Ok(())
            }
            "renew" => {
                room.cut(Some(4003));
                Ok(())
            }
            "close" => {
                room.close("ended");
                store.rooms.remove(&id);
                return Some(json!({}));
            }
            _ => return None,
        };
        Some(room.report(now))
    }

    /// Opens a room held by the member who is made up. Returns its code.
    pub fn foreign_room(&self, content_id: &str) -> Option<String> {
        let now = self.room_time();
        let node = self.catalog.find(content_id).filter(|node| node.file_id().is_some())?;
        let (content, file, duration) = (node.id(), node.file_id(), self.duration_of(node));
        let id = format!("foreign-{}", self.store().next_serial());
        let (code, token) = (letters(&id, 8), letters(&format!("{id}+"), 24));
        let mut room = Room::new(id.clone(), code.clone(), token, DOUBLE.into(), DOUBLE_NAME.into(), now);
        room.invent(DOUBLE, DOUBLE_NAME, now);
        room.stage(Chosen { content, file, duration, resume: 0. }, now).ok()?;
        self.store().rooms.insert(id, room);
        Some(code)
    }

    pub fn approve_pending(&self) -> bool {
        let now = Timestamp::now();
        let mut any = false;
        for device in &mut self.store().devices {
            if device.status == DeviceStatus::Pending && device.expires > now {
                device.status = DeviceStatus::Approved;
                any = true;
            }
        }
        any
    }

    pub fn expire_tokens(&self) {
        self.store().revoked_before_us = Timestamp::now().as_microsecond();
    }

    /// Runtime of what `id` names, in seconds: the length of the file behind it when there is one.
    pub fn duration_of(&self, node: Node<'_>) -> f64 {
        duration_of(&self.media, node)
    }

    pub fn snapshot(&self) -> Value {
        let now = self.room_time();
        let store = self.store();
        let profiles: serde_json::Map<String, Value> = store
            .profiles
            .iter()
            .map(|(id, p)| {
                (
                    id.clone(),
                    json!({
                        "progress": p.progress,
                        "history": p.history.iter().map(|play| &play.item).collect::<Vec<_>>(),
                        "watchlist": p.watchlist.keys().collect::<Vec<_>>(),
                        "favorites": p.favorites.keys().collect::<Vec<_>>(),
                        "settings": p.settings,
                    }),
                )
            })
            .collect();
        let requests: Vec<Value> = store
            .requests
            .iter()
            .map(|r| {
                json!({
                    "id": r.id,
                    "media_type": r.media_type,
                    "tmdb_id": r.tmdb_id,
                    "title": r.title,
                    "seasons": r.seasons,
                })
            })
            .collect();
        let sessions: Vec<Value> = store
            .playback
            .iter()
            .filter(|(_, s)| s.stopped.is_none())
            .map(|(id, s)| {
                json!({
                    "session_id": id,
                    "profile_id": s.profile,
                    "content_id": s.content_id,
                    "file_id": s.file_id,
                    "sample": s.sample,
                })
            })
            .collect();
        let rooms: Vec<Value> = store.rooms.values().map(|room| room.report(now)).collect();
        json!({
            "profiles": profiles,
            "requests": requests,
            "playback_sessions": sessions,
            "rooms": rooms,
        })
    }
}

pub(crate) fn duration_of(media: &Media, node: Node<'_>) -> f64 {
    media.duration(node.media_name()).unwrap_or_else(|| f64::from(node.minutes()) * 60.0)
}

/// Timestamps as the server writes them: UTC, millisecond precision.
pub(crate) fn stamp(time: Timestamp) -> String {
    time.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

pub(crate) fn hours_ago(hours: i64) -> Timestamp {
    let now = Timestamp::now();
    now.checked_sub(SignedDuration::from_hours(hours)).unwrap_or(now)
}

/// Gives the first profile a life: things half watched, a list, requests under way.
fn seed(store: &mut Store, catalog: &Catalog, media: &Media, options: &Options) {
    let Some(primary) = catalog.profiles.first() else {
        return;
    };
    let data = store.profile(&primary.id);
    for entry in &catalog.seed.progress {
        if let Some(node) = catalog.find(&entry.item) {
            let duration = duration_of(media, node);
            let completed = entry.fraction >= 1.0;
            data.progress.insert(
                entry.item.clone(),
                Progress {
                    position: if completed { 0.0 } else { (duration * entry.fraction).floor() },
                    duration,
                    completed,
                    updated_at: hours_ago(entry.hours_ago),
                },
            );
            data.watched(&entry.item, "playback");
        }
    }
    for (age, id) in (0_i64..).zip(&catalog.seed.watched) {
        if let Some(node) = catalog.find(id) {
            data.progress.insert(
                id.clone(),
                Progress {
                    position: 0.0,
                    duration: duration_of(media, node),
                    completed: true,
                    updated_at: hours_ago(200 + age * 24),
                },
            );
            data.watched(id, "playback");
        }
    }
    for (age, id) in (0_i64..).zip(&catalog.seed.watchlist) {
        data.watchlist.insert(id.clone(), hours_ago(30 + age * 40));
    }
    for (age, id) in (0_i64..).zip(&catalog.seed.favorites) {
        data.favorites.insert(id.clone(), hours_ago(60 + age * 40));
    }

    // One request per stage of its life: waiting, downloading, arrived.
    let half = SignedDuration::try_from(options.download_time / 2).unwrap_or_default();
    let halfway = Timestamp::now().checked_sub(half).ok();
    let mut add = |media_type: &str, tmdb_id, title: &str, year, overview: &str, age, downloads_from| {
        let id = format!("req-{}", store.next_serial());
        store.requests.push(MediaRequest {
            id,
            media_type: media_type.to_owned(),
            tmdb_id,
            title: title.to_owned(),
            year,
            overview: overview.to_owned(),
            seasons: (media_type == "series").then_some(1).into_iter().collect(),
            profile: primary.id.clone(),
            created: hours_ago(age),
            downloads_from,
            outcome: "active",
        });
    };
    for (tmdb_id, age, downloads_from) in [(910_003, 1, None), (920_001, 5, halfway)] {
        if let Some(r) = catalog.requestable.iter().find(|r| r.tmdb_id == tmdb_id) {
            add(&r.kind, tmdb_id, &r.title, r.year, &r.overview, age, downloads_from);
        }
    }
    if let Some(t) = catalog.title("rivage-numero-deux") {
        add(t.kind.as_str(), t.tmdb_id, &t.title, t.year, &t.overview, 72, Some(hours_ago(70)));
    }
}
