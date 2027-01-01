//! One film being played, away from the window: talks to Silo, writes where the film is, finds another way when one
//! fails. The window owns mpv and tells what it sees with [`Order`]; it hears what to do as [`Told`].

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use library::db::begun;
use library::{Db, sync};
use silo::playback::{self, AUTO, Again, Attempt, Machine, Opened, Wanted};
use silo::types::{
    AudioPreferenceUpdate, AvailableQualityV3, EffectiveRecipeV3, PlaybackSource, SelectedTracksV3,
    SubtitleInventoryItemV3, SubtitlePreferenceUpdate, SubtitleSearchResult, TrackIdentityV3, WatchDetail,
};
use silo::{Client, Error};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

/// Between two reports to the server. It forgets a film after 45 seconds of silence.
const REPORT: Duration = Duration::from_secs(10);
/// The connection was lost: tried again after this long, then twice that…
const FIRST_TRY: Duration = Duration::from_secs(1);
const LAST_TRY: Duration = Duration::from_secs(15);
/// …until this much time went by.
const PATIENCE: Duration = Duration::from_secs(120);
/// The same when the film could go on as it is: the user waits for another quality, not for the film.
const BRIEF: Duration = Duration::from_secs(15);
/// A move of more than this between two positions is a seek.
const JUMP: f64 = 5.;
/// A film that is less than this from where it was did not move.
const STILL: f64 = 0.5;

/// How long a session that is given up may take to close.
const LEAVE: Duration = Duration::from_secs(5);

/// What to play.
pub struct Film {
    /// Identifier of the film or of the episode, on the server or on this PC.
    pub id: String,
    /// A video file of this PC. The server is then only told where it was left.
    pub file: Option<PathBuf>,
    /// From the start, whatever is known.
    pub from: Option<f64>,
    /// See [`Wanted::quality`].
    pub quality: String,
    /// The only file that will do: the one of a room.
    pub fixed: Option<String>,
    /// A room says where it goes. Only what was really watched is kept, see [`Worth`].
    pub shared: bool,
}

/// Where the film is, in seconds of the film.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub worth: Worth,
}

/// What is kept of a place, here and on the server. Past nine tenths of a film the server marks it as watched for good:
/// whoever is taken there by somebody else must not be told to have seen it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Worth {
    #[default]
    Here,
    /// The last second that was really watched, somewhere else.
    Only(f64),
    /// Nothing was watched: what was known before stays.
    Nothing,
}

impl Place {
    /// The second to keep. The server takes 0 for nothing to say, and leaves what it knows.
    fn kept(&self) -> f64 {
        match self.worth {
            Worth::Here => self.position,
            Worth::Only(at) => at,
            Worth::Nothing => 0.,
        }
    }
}

pub enum Order {
    /// Every second, and at each pause or seek.
    At(Place),
    Again(Again, f64),
    /// mpv changed the tracks by itself: the next question to the server has to say it.
    Chose(SelectedTracksV3),
    /// Another file of the same film, from this second, with the audio track at this place in it.
    Version(String, f64, Option<i64>),
    /// Fetch the text of a subtitle track.
    Subtitle(Box<SubtitleInventoryItemV3>),
    /// Search subtitles in a language.
    Search(String),
    Keep(Box<SubtitleSearchResult>),
    PreferAudio(AudioPreferenceUpdate),
    PreferSubtitle(SubtitlePreferenceUpdate),
    /// The user left.
    Stop(Place),
}

/// What mpv has to load.
pub struct Load {
    pub url: String,
    /// Names it for a room. None for a file of this PC.
    pub session: Option<String>,
    /// The same stream goes on: only what surrounds it is new.
    pub same: bool,
    /// Second of the stream to start from.
    pub start: f64,
    /// What to add to the time of the stream to have the time of the film.
    pub offset: f64,
    /// The file as it is. Otherwise the server chose its tracks.
    pub original: bool,
    /// Place of the audio track in the file.
    pub audio: Option<i64>,
    pub subtitles: Vec<SubtitleInventoryItemV3>,
    /// The one the server gives with this stream.
    pub subtitle: Option<String>,
    pub source: PlaybackSource,
    /// What was asked for, what the server offers, and what it sends.
    pub quality: String,
    /// The label of the conversion that is sent. None for the file as it is.
    pub active: Option<String>,
    pub qualities: Vec<AvailableQualityV3>,
    pub recipe: EffectiveRecipeV3,
    /// Whether the player may move by itself, and where.
    pub window: Window,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Window {
    pub whole: bool,
    pub known: Option<(f64, f64)>,
}

impl Window {
    /// Whether the stream has this second of the film.
    pub fn has(&self, position: f64) -> bool {
        self.whole || self.known.is_some_and(|(from, to)| (from..to).contains(&position))
    }
}

pub enum Told {
    Detail(Box<WatchDetail>),
    Load(Box<Load>),
    /// What was asked for is not possible: the film goes on as it was.
    Kept,
    /// The quality or the file that was asked for is not possible, the film starts with another one.
    Instead,
    /// The connection is lost, and being looked for.
    Waiting,
    /// This film does not play, and nothing more will be tried.
    Refused(Refusal),
    /// The server ended the session.
    Gone {
        paused_too_long: bool,
    },
    /// The text of a track is in this file.
    Subtitle(String, PathBuf),
    NoSubtitle,
    Found(Vec<SubtitleSearchResult>),
}

#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// The reason the server gives.
    Server(String),
    Offline,
    Other,
}

/// An order, and the date its place was written under.
type Orders = mpsc::UnboundedReceiver<(Order, Option<String>)>;

/// Plays `film` until told to stop. `machine` is not needed for a file of this PC.
pub async fn run(
    client: Option<Client>,
    db: Option<Db>,
    machine: Arc<Machine>,
    film: Film,
    orders: mpsc::UnboundedReceiver<Order>,
    told: flume::Sender<Told>,
) {
    let keeper = Keeper { db, id: film.id.clone() };
    let known = keeper.place().await;
    let from = film.from.unwrap_or(known);
    // Started again from its beginning, it keeps its place until it is well under way: that may be a slip, or a look
    // at the opening. In a room, `Worth` says it already.
    let old = Some(known).filter(|at| *at > 0. && !film.shared && !begun(from, f64::INFINITY));
    keeper.watching(true).await;
    let (pass, mut written) = mpsc::unbounded_channel();
    let playing = async {
        match (&film.file, &client) {
            (Some(file), _) => local(file, from, &mut written, &told).await,
            (None, Some(client)) => {
                let server = Server {
                    client: client.clone(),
                    machine,
                    quality: film.quality.clone(),
                    film,
                    keeper: keeper.clone(),
                    told,
                    scratch: Scratch::default(),
                    series: None,
                    file: String::new(),
                    before: None,
                };
                server.play(from, &mut written).await;
            }
            (None, None) => _ = told.send(Told::Refused(Refusal::Offline)),
        }
    };
    tokio::select! {
        () = playing => {}
        // The film ends after its last order, not with it.
        () = async { keeper.write(orders, pass, old, from).await; std::future::pending().await } => {}
    }
    keeper.watching(false).await;
    // What the server does not know yet: the film was a file, or the last report did not arrive.
    if let (Some(client), Some(db)) = (client, keeper.db)
        && let Err(error) = sync::catch_up(&client, &db).await
    {
        log::debug!("the server will be told later: {error}");
    }
}

/// Opens the stream of a film that runs behind a page, and closes it when `left` is dropped. The server keeps nothing
/// of it. Says the address and the second to start at, or None when the server would have to convert the film: that is
/// too much for a background.
pub async fn preview(
    client: Client,
    machine: Arc<Machine>,
    id: String,
    position: f64,
    tell: oneshot::Sender<Option<(String, f64)>>,
    mut left: oneshot::Receiver<()>,
) {
    let opened = async {
        let detail = client.watch(&id).await?;
        let Some(version) = detail.versions.first() else { return Ok(None) };
        if left.try_recv() == Err(oneshot::error::TryRecvError::Closed) {
            return Ok(None);
        }
        let file = version.file_id.clone();
        let wanted = Wanted {
            id: playback::uuid()?,
            file,
            position,
            audio: None,
            subtitle: None,
            quality: AUTO.into(),
            fixed: false,
        };
        match Attempt::preview(&client, machine.clone(), &wanted).await {
            // The answer may be lost and the session open: the same question gives the same session, to close it.
            Err(Error::Offline) => Attempt::preview(&client, machine, &wanted).await.map(Some),
            opened => opened.map(Some),
        }
    };
    let attempt = match opened.await {
        Ok(Some(Opened::Ready(attempt))) => attempt,
        Ok(Some(Opened::Refused(_))) => {
            _ = tell.send(None);
            return;
        }
        Ok(None) => return,
        Err(error) => return log::debug!("no film behind the picture: {error}"),
    };
    if !attempt.is_original() {
        _ = tell.send(None);
    } else if let Ok(url) = attempt.stream()
        && tell.send(Some((url, attempt.plan.timeline.player_start_seconds))).is_ok()
    {
        _ = left.await;
    }
    if let Err(error) = attempt.discard().await {
        log::debug!("a preview was not closed: {error}");
    }
}

/// Writes where the film is.
#[derive(Clone)]
struct Keeper {
    db: Option<Db>,
    id: String,
}

impl Keeper {
    async fn watching(&self, on: bool) {
        let (Some(db), id) = (self.db.clone(), self.id.clone()) else { return };
        if let Ok(Err(error)) = tokio::task::spawn_blocking(move || db.watching(&id, on)).await {
            log::error!("{error}");
        }
    }

    async fn place(&self) -> f64 {
        let (Some(db), id) = (self.db.clone(), self.id.clone()) else { return 0. };
        let read = tokio::task::spawn_blocking(move || db.place(&id)).await;
        read.ok().and_then(|r| r.map_err(|error| log::error!("{error}")).ok()).unwrap_or(0.)
    }

    /// Writes each place as soon as it comes, whatever the server is being asked meanwhile: the app may be killed.
    async fn write(
        &self,
        mut orders: mpsc::UnboundedReceiver<Order>,
        pass: mpsc::UnboundedSender<(Order, Option<String>)>,
        old: Option<f64>,
        from: f64,
    ) {
        // The place that is known, and its date. Until the film moved, that is where it opened: nobody watched it now.
        let mut last = (old.unwrap_or(from), None);
        while let Some(mut order) = orders.recv().await {
            let date = match &mut order {
                Order::At(place) | Order::Stop(place) => {
                    if let Some(old) = old.filter(|_| !begun(place.position, place.duration)) {
                        place.worth = Worth::Only(old);
                    }
                    self.keep(*place, &mut last).await
                }
                _ => None,
            };
            if pass.send((order, date)).is_err() {
                return;
            }
        }
    }

    /// Returns the date it is kept under. A film that did not move since `last` was not watched since: it keeps that
    /// date, or the server would take it for newer than what was watched on another device.
    async fn keep(&self, place: Place, last: &mut (f64, Option<String>)) -> Option<String> {
        // Nothing was seen yet, or the length is not known: that would erase what is.
        let position = place.kept();
        if place.duration <= 0. || position <= 0. {
            return None;
        }
        if (position - last.0).abs() < STILL {
            return last.1.clone();
        }
        let (db, id, now) = (self.db.clone()?, self.id.clone(), jiff::Timestamp::now().to_string());
        let at = now.clone();
        let write = move || db.leave_at(&id, position, place.duration, &at);
        match tokio::task::spawn_blocking(write).await {
            Ok(Ok(())) => {
                *last = (position, Some(now.clone()));
                Some(now)
            }
            Ok(Err(error)) => {
                log::error!("the place in the film is not kept: {error}");
                None
            }
            Err(_) => None,
        }
    }

    async fn sent(&self, date: String) {
        let (Some(db), id) = (self.db.clone(), self.id.clone()) else { return };
        if let Ok(Err(error)) = tokio::task::spawn_blocking(move || db.sent(&id, &date)).await {
            log::error!("{error}");
        }
    }
}

async fn local(file: &Path, from: f64, orders: &mut Orders, told: &flume::Sender<Told>) {
    _ = told.send(Told::Load(Box::new(Load {
        url: file.to_string_lossy().into_owned(),
        session: None,
        same: false,
        start: from,
        offset: 0.,
        original: true,
        audio: None,
        subtitles: Vec::new(),
        subtitle: None,
        source: PlaybackSource::default(),
        quality: AUTO.to_owned(),
        active: None,
        qualities: Vec::new(),
        recipe: EffectiveRecipeV3::default(),
        window: Window { whole: true, known: None },
    })));
    while let Some((order, _)) = orders.recv().await {
        match order {
            Order::Stop(_) => return,
            // A file does not come back by asking again.
            Order::Again(..) => _ = told.send(Told::Refused(Refusal::Other)),
            _ => {}
        }
    }
}

/// Files that live as long as the film.
#[derive(Default)]
struct Scratch(Vec<PathBuf>);

impl Drop for Scratch {
    fn drop(&mut self) {
        for file in &self.0 {
            _ = std::fs::remove_file(file);
        }
    }
}

/// Something asked to the server that did not get its answer yet.
struct Pending {
    /// Names the start this asks for, until the server answers.
    id: Option<String>,
    why: Again,
    position: f64,
    wait: Duration,
    next: Instant,
    until: Instant,
}

impl Pending {
    fn new(why: Again, position: f64) -> Self {
        let now = Instant::now();
        Self { id: None, why, position, wait: FIRST_TRY, next: now, until: now + PATIENCE }
    }

    /// What was asked and is not there yet does not get lost when something else is asked: a seek right after another
    /// quality, for one.
    fn then(self, why: Again, position: f64) -> Self {
        let why = match (self.why, why) {
            (Again::Quality(quality, _), Again::Tracks(tracks)) => Again::Quality(quality, tracks),
            (before @ (Again::Quality(..) | Again::Tracks(_)), Again::Moved | Again::Lost) => before,
            (_, why) => why,
        };
        Self::new(why, position)
    }

    fn since(&self) -> Duration {
        (Instant::now() + PATIENCE).saturating_duration_since(self.until)
    }

    /// Later. False when it lasted long enough.
    fn later(&mut self) -> bool {
        let now = Instant::now();
        (self.next, self.wait) = (now + self.wait, (self.wait * 2).min(LAST_TRY));
        self.next < self.until
    }
}

/// What an answer to a new plan means.
enum Turn {
    Done,
    Now,
    Later,
    Over,
}

struct Server {
    client: Client,
    machine: Arc<Machine>,
    film: Film,
    keeper: Keeper,
    told: flume::Sender<Told>,
    scratch: Scratch,
    /// Whose habits a choice of track changes. None for a film.
    series: Option<String>,
    /// The version of the film that plays.
    file: String,
    quality: String,
    /// The version that played before the user asked for this one, with its tracks.
    before: Option<(String, SelectedTracksV3)>,
}

impl Server {
    fn tell(&self, told: Told) {
        _ = self.told.send(told);
    }

    async fn play(mut self, from: f64, orders: &mut Orders) {
        let mut attempt: Option<Box<Attempt>> = None;
        let mut pending = Some(Pending::new(Again::Lost, from));
        let shared = self.film.shared;
        let mut last = shared.then(|| Place { position: from, worth: Worth::Nothing, ..Place::default() });
        // The date of the last place that was written, to say that the server knows it.
        let mut kept: Option<String> = None;
        let mut reports = tokio::time::interval(REPORT);
        reports.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let stop = loop {
            let next = pending.as_ref().map(|p| p.next);
            let try_again = async {
                match next {
                    Some(next) => tokio::time::sleep_until(next).await,
                    None => std::future::pending().await,
                }
            };
            let mut report = false;
            tokio::select! {
                order = orders.recv() => match order {
                    None => break last,
                    Some((Order::Stop(place), date)) => {
                        kept = date.or(kept);
                        break Some(place);
                    }
                    Some((Order::At(place), date)) => {
                        report = last.is_some_and(|l| {
                            l.paused != place.paused || (l.kept() - place.kept()).abs() > JUMP
                        });
                        last = Some(place);
                        kept = date.or(kept);
                    }
                    Some((Order::Again(why, position), _)) => {
                        pending = Some(match pending.take() {
                            Some(before) => before.then(why, position),
                            None => Pending::new(why, position),
                        });
                    }
                    Some((Order::Chose(tracks), _)) => {
                        if let Some(running) = &mut attempt {
                            running.chose(tracks);
                        }
                    }
                    Some((Order::Version(file, position, audio), _)) => {
                        // Closed first: the account may only have the right to a few at a time.
                        let kept = last.filter(|l| l.worth != Worth::Here).map_or(position, |l| l.kept());
                        let tracks = match self.leave(attempt.take(), kept, Again::Lost).await {
                            Again::Tracks(tracks) => tracks,
                            _ => SelectedTracksV3::default(),
                        };
                        let last = std::mem::replace(&mut self.file, file);
                        // One that never played is not worth coming back to.
                        self.before.get_or_insert((last, tracks));
                        pending = Some(Pending::new(Again::Tracks(heard(audio)), position));
                    }
                    Some((order, _)) => {
                        if let Some(why) = self.aside(order, attempt.as_deref()).await {
                            pending = Some(Pending::new(why, last.map_or(from, |l| l.position)));
                        }
                    }
                },
                () = try_again => {
                    let Some(mut asked) = pending.take() else { continue };
                    let turn = match &mut attempt {
                        Some(running) => match self.ask_again(running, &asked).await {
                            // The session is lost, the film is not: from the same place, with a new one.
                            None => {
                                let kept = last.filter(|l| l.worth != Worth::Here).map_or(asked.position, |l| l.kept());
                                asked.why = self.leave(attempt.take(), kept, asked.why).await;
                                asked.next = Instant::now();
                                pending = Some(asked);
                                continue;
                            }
                            Some(turn) => turn,
                        },
                        none => match self.start(&mut asked).await {
                            Ok(started) => {
                                *none = Some(started);
                                Turn::Done
                            }
                            Err(turn) => turn,
                        },
                    };
                    match turn {
                        // The server would keep where the stream starts if this were the last it hears.
                        Turn::Done => report = shared,
                        Turn::Over => break last,
                        Turn::Now => {
                            asked.next = Instant::now();
                            pending = Some(asked);
                        }
                        Turn::Later if chosen(&asked.why) && attempt.is_some() && asked.since() > BRIEF => {
                            self.tell(Told::Kept);
                        }
                        Turn::Later if asked.later() => {
                            self.tell(Told::Waiting);
                            pending = Some(asked);
                        }
                        Turn::Later => {
                            self.tell(Told::Refused(Refusal::Offline));
                            break last;
                        }
                    }
                }
                _ = reports.tick() => report = true,
            }
            let (Some(running), Some(place), true, None) = (&mut attempt, last, report, &pending) else { continue };
            match running.report(place.kept(), place.paused).await {
                Ok(true) => {
                    if let Some(date) = kept.take() {
                        self.keeper.sent(date).await;
                    }
                }
                Ok(false) => {}
                // Forgotten by the server, after a sleep of this PC for one.
                Err(Error::Refused { status: 404, .. }) => {
                    let why = Again::Tracks(running.tracks().clone());
                    attempt = None;
                    pending = Some(Pending::new(why, place.position));
                }
                Err(Error::Refused { status: 410, kind, .. }) => {
                    self.tell(Told::Gone { paused_too_long: kind == "playback_session_paused_timeout" });
                    attempt = None;
                    break last;
                }
                // The stream itself tells when it no longer comes.
                Err(error) => log::debug!("the server was not told where the film is: {error}"),
            }
        };
        if let Some(running) = attempt {
            match running.stop(stop.map_or(from, |s| s.kept())).await {
                Ok(taken) => {
                    if let Some(date) = kept.filter(|_| taken) {
                        self.keeper.sent(date).await;
                    }
                }
                Err(error) => log::warn!("a session was not closed: {error}"),
            }
        }
    }

    /// Gives up a session the server no longer agrees about, for a new one with the same tracks. Closed first: the
    /// account may only have the right to a few at a time.
    async fn leave(&mut self, attempt: Option<Box<Attempt>>, position: f64, why: Again) -> Again {
        let Some(attempt) = attempt else { return why };
        let tracks = match why {
            Again::Tracks(tracks) => tracks,
            Again::Quality(quality, tracks) => {
                self.quality = quality;
                tracks
            }
            _ => attempt.tracks().clone(),
        };
        if let Ok(Err(error)) = tokio::time::timeout(LEAVE, attempt.stop(position)).await {
            log::debug!("a session was not closed: {error}");
        }
        Again::Tracks(tracks)
    }

    async fn start(&mut self, asked: &mut Pending) -> Result<Box<Attempt>, Turn> {
        if self.file.is_empty() {
            let mut detail = self.client.watch(&self.film.id).await.map_err(|error| self.failed(error))?;
            if let Some(wanted) = &self.film.fixed
                && let Some(k) = detail.versions.iter().position(|v| v.file_id == *wanted)
            {
                detail.versions.swap(0, k);
            }
            let Some(version) = detail.versions.first() else {
                self.tell(Told::Refused(Refusal::Server("source_unavailable".into())));
                return Err(Turn::Over);
            };
            self.file = self.film.fixed.clone().unwrap_or_else(|| version.file_id.clone());
            self.series = detail.series_id.clone();
            self.tell(Told::Detail(Box::new(detail)));
        }
        let tracks = match &asked.why {
            Again::Tracks(tracks) => tracks.clone(),
            Again::Quality(quality, tracks) => {
                self.quality = quality.clone();
                tracks.clone()
            }
            _ => SelectedTracksV3::default(),
        };
        let audio = tracks.audio.and_then(|t| t.index);
        let id = asked.id.take().map_or_else(playback::uuid, Ok).map_err(|error| self.failed(error))?;
        let (file, position, quality) = (self.file.clone(), asked.position, self.quality.clone());
        let fixed = self.film.fixed.is_some();
        let wanted =
            Wanted { id: id.clone(), file, position, audio, subtitle: tracks.subtitle.clone(), quality, fixed };
        match Attempt::start(&self.client, self.machine.clone(), &wanted).await {
            Ok(Opened::Ready(attempt)) => {
                log::info!("playing through {}", attempt.plan.delivery);
                self.before = None;
                self.load(&attempt, None)?;
                Ok(attempt)
            }
            // The film before this one may still be closing, for an account with the right to one at a time.
            Ok(Opened::Refused(terminal)) if terminal.retryable && asked.since() < BRIEF => {
                log::info!("not yet: {} {}", terminal.reason, terminal.message);
                Err(Turn::Later)
            }
            Ok(Opened::Refused(terminal)) => {
                log::warn!("refused: {} {}", terminal.reason, terminal.message);
                // Better the film as it can be than no film.
                let mut tracks = SelectedTracksV3 { subtitle: tracks.subtitle, ..heard(audio) };
                if let Some(before) = self.before.take() {
                    (self.file, tracks) = before;
                } else if self.quality != AUTO {
                    self.quality = AUTO.to_owned();
                } else {
                    self.tell(Told::Refused(Refusal::Server(terminal.reason)));
                    return Err(Turn::Over);
                }
                self.tell(Told::Instead);
                asked.why = Again::Tracks(tracks);
                Err(Turn::Now)
            }
            Err(Error::Refused { status: 404, detail, .. }) if self.before.is_some() => {
                log::warn!("this version is gone: {detail}");
                if let Some((file, tracks)) = self.before.take() {
                    (self.file, asked.why) = (file, Again::Tracks(tracks));
                }
                self.tell(Told::Instead);
                Err(Turn::Now)
            }
            Err(error) => {
                asked.id = error.is_offline().then_some(id);
                Err(self.failed(error))
            }
        }
    }

    /// None when the session no longer exists.
    async fn ask_again(&mut self, running: &mut Attempt, asked: &Pending) -> Option<Turn> {
        let before = running.is_original().then(|| running.plan.stream.url.clone());
        Some(match running.again(&asked.why, asked.position).await {
            Ok(None) => {
                log::info!("playing through {}", running.plan.delivery);
                self.quality = running.quality().to_owned();
                let kept = before.filter(|_| chosen(&asked.why));
                self.load(running, kept).map_or_else(|turn| turn, |()| Turn::Done)
            }
            Ok(Some(terminal)) if terminal.retryable && asked.since() < BRIEF => {
                log::info!("not yet: {} {}", terminal.reason, terminal.message);
                Turn::Later
            }
            Ok(Some(terminal)) if chosen(&asked.why) => {
                log::info!("kept as it was: {} {}", terminal.reason, terminal.message);
                self.tell(Told::Kept);
                Turn::Done
            }
            Ok(Some(terminal)) => {
                log::warn!("refused: {} {}", terminal.reason, terminal.message);
                self.tell(Told::Refused(Refusal::Server(terminal.reason)));
                Turn::Over
            }
            Err(Error::Refused { status: 410, kind, .. }) => {
                self.tell(Told::Gone { paused_too_long: kind == "playback_session_paused_timeout" });
                Turn::Over
            }
            Err(Error::Refused { status, kind, detail, .. }) if status < 500 && status != 408 && status != 429 => {
                log::info!("the session is lost: {kind} {detail}");
                return None;
            }
            Err(error) => self.failed(error),
        })
    }

    fn failed(&self, error: Error) -> Turn {
        match error {
            Error::Offline => Turn::Later,
            Error::Refused { status, .. } if status >= 500 || status == 408 || status == 429 => Turn::Later,
            error => {
                log::warn!("the film does not start: {error}");
                self.tell(Told::Refused(Refusal::Other));
                Turn::Over
            }
        }
    }

    /// `before` is the address that plays, when it may go on.
    fn load(&self, attempt: &Attempt, before: Option<String>) -> Result<(), Turn> {
        let (plan, line) = (&attempt.plan, &attempt.plan.timeline);
        let url = attempt.stream().map_err(|error| self.failed(error))?;
        // The signature changes, the stream does not.
        let path = |address: &str| address.split('?').next().unwrap_or_default().to_owned();
        let same = attempt.is_original() && before.is_some_and(|b| path(&b) == path(&plan.stream.url));
        self.tell(Told::Load(Box::new(Load {
            url,
            session: Some(attempt.session().to_owned()),
            same,
            start: line.player_start_seconds,
            offset: line.timeline_offset_seconds,
            original: attempt.is_original(),
            audio: plan.selected_tracks.audio.as_ref().and_then(|t| t.index),
            subtitles: plan.subtitle.inventory.clone(),
            subtitle: plan.subtitle.track_id.clone().filter(|_| plan.subtitle.mode != "off"),
            source: plan.source.clone(),
            quality: attempt.quality().to_owned(),
            active: plan.active_quality.clone(),
            qualities: plan.available_qualities.iter().filter(|q| !q.preserves_source).cloned().collect(),
            recipe: plan.effective_recipe.clone(),
            window: Window {
                whole: line.can_seek_anywhere,
                known: line.seek_window_start_seconds.zip(line.seek_window_end_seconds),
            },
        })));
        Ok(())
    }

    /// What does not touch the film. Returns what the server has to be asked after it.
    async fn aside(&mut self, order: Order, attempt: Option<&Attempt>) -> Option<Again> {
        let file = &self.file;
        match order {
            Order::Subtitle(track) => {
                let text = match (attempt, &track.url) {
                    (Some(attempt), Some(url)) => attempt.subtitle(url).await,
                    _ => Err(Error::Unexpected("a track without an address".into())),
                };
                let kept = text.map_err(|e| e.to_string()).and_then(|text| {
                    let end = track.url.as_deref().and_then(|u| u.split('?').next()?.rsplit('.').next());
                    let end = end.filter(|e| e.len() < 5 && e.chars().all(char::is_alphanumeric)).unwrap_or("srt");
                    self.scratch.keep(&text, end).map_err(|e| e.to_string())
                });
                match kept {
                    Ok(path) => self.tell(Told::Subtitle(track.track_id.clone(), path)),
                    Err(error) => {
                        log::warn!("a subtitle track does not come: {error}");
                        self.tell(Told::NoSubtitle);
                    }
                }
            }
            Order::Search(language) => {
                let found = self.client.search_subtitles(file, &language).await;
                let found = found.map_err(|error| log::warn!("no subtitle search: {error}")).unwrap_or_default();
                self.tell(Told::Found(found));
            }
            Order::Keep(found) => match self.client.keep_subtitle(file, *found).await {
                // It is in the list of the next plan.
                Ok(()) => {
                    let tracks = attempt.map(|a| a.tracks().clone()).unwrap_or_default();
                    return Some(Again::Tracks(tracks));
                }
                Err(error) => {
                    log::warn!("the subtitles were not kept: {error}");
                    self.tell(Told::NoSubtitle);
                }
            },
            Order::PreferAudio(wanted) => {
                if let Some(series) = &self.series
                    && let Err(error) = self.client.prefer_audio(series, &wanted).await
                {
                    log::warn!("the audio track is not remembered: {error}");
                }
            }
            Order::PreferSubtitle(wanted) => {
                if let Some(series) = &self.series
                    && let Err(error) = self.client.prefer_subtitle(series, &wanted).await
                {
                    log::warn!("the subtitles are not remembered: {error}");
                }
            }
            Order::At(_) | Order::Again(..) | Order::Chose(_) | Order::Version(..) | Order::Stop(_) => {}
        }
        None
    }
}

impl Scratch {
    fn keep(&mut self, text: &[u8], end: &str) -> std::io::Result<PathBuf> {
        let name = format!("bunker-{}-{}.{end}", std::process::id(), self.0.len());
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let path = dir.join(name);
        std::fs::write(&path, text)?;
        self.0.push(path.clone());
        Ok(path)
    }
}

/// Whether the user asked for it, and the film could do without.
fn chosen(why: &Again) -> bool {
    matches!(why, Again::Tracks(_) | Again::Quality(..))
}

/// The audio track at this place, for a file whose tracks have no name yet.
fn heard(place: Option<i64>) -> SelectedTracksV3 {
    let audio = place.map(|k| TrackIdentityV3 { id: String::new(), index: Some(k) });
    SelectedTracksV3 { audio, subtitle: None }
}

/// How a track is named to the server.
pub fn identity(track: &SubtitleInventoryItemV3) -> TrackIdentityV3 {
    TrackIdentityV3 { id: track.track_id.clone(), index: Some(track.combined_index) }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use mock_silo::{Mock, Options, PlaybackMode};
    use silo::{Proof, Url};

    use super::*;

    struct Run {
        mock: Mock,
        orders: mpsc::UnboundedSender<Order>,
        told: flume::Receiver<Told>,
        work: tokio::task::JoinHandle<()>,
    }

    impl Run {
        async fn start(mode: PlaybackMode, title: &str, quality: &str) -> Self {
            let mock = Mock::start(Options::default()).unwrap();
            mock.set_playback(mode);
            let client = Client::new(Url::parse(&mock.url()).unwrap(), None, None, || {}).unwrap();
            client.sign_in(mock_silo::USERNAME, mock_silo::PASSWORD).await.unwrap();
            let client = client.acting_as(Some(Proof { id: "pr-camille".into(), token: None }));
            let (orders, receive) = mpsc::unbounded_channel();
            let (tell, told) = flume::unbounded();
            let film = Film {
                id: title.into(),
                file: None,
                from: Some(20.),
                quality: quality.into(),
                fixed: None,
                shared: false,
            };
            let work = tokio::spawn(run(Some(client), None, Arc::default(), film, receive, tell));
            Self { mock, orders, told, work }
        }

        async fn hear(&self) -> Told {
            tokio::time::timeout(Duration::from_secs(20), self.told.recv_async()).await.unwrap().unwrap()
        }

        /// The next stream, with what was said before it.
        async fn load(&self) -> (Box<Load>, Vec<Told>) {
            let mut before = Vec::new();
            loop {
                match self.hear().await {
                    Told::Load(load) => return (load, before),
                    told => before.push(told),
                }
            }
        }

        fn again(&self, why: Again, at: f64) {
            self.orders.send(Order::Again(why, at)).unwrap();
        }

        async fn stop(self) {
            let place = Place { position: 60., duration: 700., ..Place::default() };
            self.orders.send(Order::Stop(place)).unwrap();
            self.work.await.unwrap();
        }
    }

    fn what(load: &Load) -> (&str, Option<&str>, f64) {
        (&load.quality, load.active.as_deref(), load.start + load.offset)
    }

    #[tokio::test]
    async fn a_seek_and_a_cut_keep_the_quality() {
        let run = Run::start(PlaybackMode::Direct, "aiguilles", AUTO).await;
        let (first, _) = run.load().await;
        assert_eq!(what(&first), (AUTO, None, 20.));
        let label = "480p".to_owned();
        assert!(first.qualities.iter().any(|q| q.label == label));
        run.again(Again::Quality(label.clone(), SelectedTracksV3::default()), 33.);
        assert_eq!(what(&run.load().await.0), ("480p", Some("480p"), 33.));
        // A seek that comes before the answer does not take its place.
        run.again(Again::Quality("720p-medium".into(), SelectedTracksV3::default()), 34.);
        run.again(Again::Moved, 50.);
        let mut last = run.load().await.0;
        while last.start + last.offset != 50. {
            last = run.load().await.0;
        }
        assert_eq!(what(&last), ("720p-medium", Some("720p-medium"), 50.));

        run.mock.set_offline(true);
        run.again(Again::Lost, 55.);
        assert!(matches!(run.hear().await, Told::Waiting));
        run.mock.set_offline(false);
        assert_eq!(what(&run.load().await.0), ("720p-medium", Some("720p-medium"), 55.));
        run.stop().await;
    }

    #[tokio::test]
    async fn a_refused_quality_changes_nothing() {
        let run = Run::start(PlaybackMode::Direct, "aiguilles", AUTO).await;
        run.load().await;
        run.mock.set_playback(PlaybackMode::RefuseQuality);
        run.again(Again::Quality("480p".into(), SelectedTracksV3::default()), 33.);
        assert!(matches!(run.hear().await, Told::Kept));
        // Still the file as it is, in the same session.
        run.again(Again::Moved, 40.);
        assert_eq!(what(&run.load().await.0), (AUTO, None, 40.));
        run.stop().await;
    }

    #[tokio::test]
    async fn another_file_of_the_film_starts_where_the_first_one_was() {
        let run = Run::start(PlaybackMode::Direct, "orbite-basse", "480p").await;
        let (first, before) = run.load().await;
        let Some(Told::Detail(detail)) = before.into_iter().next() else { panic!("no detail") };
        let other = detail.versions[1].file_id.clone();
        assert_ne!(first.source.media_file_id, other);
        run.orders.send(Order::Version(other.clone(), 70., Some(0))).unwrap();
        let (second, _) = run.load().await;
        assert_eq!(second.source.media_file_id, other);
        assert_eq!(what(&second), ("480p", Some("480p"), 70.));
        assert_eq!(run.mock.state()["playback_sessions"].as_array().unwrap().len(), 1, "the first one is closed");
        run.stop().await;
    }

    #[tokio::test]
    async fn a_file_that_does_not_come_leaves_the_first_one_as_it_was() {
        let run = Run::start(PlaybackMode::Direct, "orbite-basse", AUTO).await;
        let (first, before) = run.load().await;
        let Some(Told::Detail(detail)) = before.into_iter().next() else { panic!("no detail") };
        run.orders.send(Order::Chose(heard(Some(1)))).unwrap();
        run.mock.fail("/playback/start", 404, 1);
        run.orders.send(Order::Version(detail.versions[1].file_id.clone(), 70., Some(0))).unwrap();
        let (back, said) = run.load().await;
        assert!(matches!(said[..], [Told::Instead]));
        assert_eq!(back.source.media_file_id, first.source.media_file_id);
        assert_eq!((back.audio, what(&back)), (Some(1), (AUTO, None, 70.)));
        run.stop().await;
    }

    /// Left at 40 min, started again from its beginning.
    #[tokio::test]
    async fn started_again_and_left_at_once_it_keeps_its_place() {
        let db = Db::in_memory().unwrap();
        db.leave_at("f", 2400., 6000., "a").unwrap();
        let keeper = Keeper { db: Some(db.clone()), id: "f".into() };
        let (orders, receive) = mpsc::unbounded_channel();
        let (pass, mut passed) = mpsc::unbounded_channel();
        let at = |position| Place { position, duration: 6000., ..Place::default() };
        for position in [5., 300.] {
            orders.send(Order::At(at(position))).unwrap();
        }
        drop(orders);
        keeper.write(receive, pass, Some(2400.), 0.).await;
        let mut told = || match passed.try_recv() {
            Ok((Order::At(place), _)) => place.kept(),
            _ => panic!("nothing was passed on"),
        };
        assert_eq!((told(), told()), (2400., 300.), "what the server is told");
        assert_eq!(db.place("f").unwrap(), 300., "well under way, it is a new run");
    }

    /// A film left paused must not pass for newer than what another device watched meanwhile.
    #[tokio::test]
    async fn a_film_that_does_not_move_keeps_its_date() {
        let db = Db::in_memory().unwrap();
        db.leave_at("f", 1200., 6000., "a").unwrap();
        let keeper = Keeper { db: Some(db.clone()), id: "f".into() };
        let (orders, receive) = mpsc::unbounded_channel();
        let (pass, mut passed) = mpsc::unbounded_channel();
        let at = |position| Place { position, duration: 6000., ..Place::default() };
        let all = [
            Order::At(at(1200.)),
            Order::At(at(1201.)),
            Order::At(at(1201.)),
            Order::Stop(at(1201.)),
            Order::At(at(1202.)),
        ];
        all.into_iter().for_each(|order| orders.send(order).unwrap());
        drop(orders);
        keeper.write(receive, pass, None, 1200.).await;
        let dates: Vec<_> = std::iter::from_fn(|| passed.try_recv().ok()).map(|(_, date)| date).collect();
        assert_eq!(dates[0], None, "it only opened");
        assert!(dates[1].is_some());
        assert_eq!((&dates[2], &dates[3]), (&dates[1], &dates[1]), "paused, then left");
        assert!(dates[4] > dates[1], "it went on");
    }

    #[tokio::test]
    async fn a_film_that_was_only_opened_leaves_its_row_alone() {
        let db = Db::in_memory().unwrap();
        db.leave_at("f", 2400., 6000., "a").unwrap();
        let keeper = Keeper { db: Some(db.clone()), id: "f".into() };
        for (old, from) in [(None, 2400.), (Some(2400.), 0.)] {
            let (orders, receive) = mpsc::unbounded_channel();
            let (pass, mut passed) = mpsc::unbounded_channel();
            orders.send(Order::Stop(Place { position: from + 0.1, duration: 6000., ..Place::default() })).unwrap();
            drop(orders);
            keeper.write(receive, pass, old, from).await;
            assert_eq!(passed.try_recv().unwrap().1, None);
            assert_eq!(db.place("f").unwrap(), 2400.);
        }
    }

    #[tokio::test]
    async fn a_refusal_for_now_is_asked_again() {
        let run = Run::start(PlaybackMode::Busy, "aiguilles", "480p").await;
        while !matches!(run.hear().await, Told::Waiting) {}
        run.mock.set_playback(PlaybackMode::Direct);
        let (load, said) = run.load().await;
        assert!(!said.iter().any(|t| matches!(t, Told::Instead)));
        assert_eq!(what(&load), ("480p", Some("480p"), 20.));
        run.stop().await;
    }
}
