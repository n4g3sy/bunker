//! A film being watched: what the user does with it, and what mpv and the server say.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, ScrollHandle, Task, Window};
use library::sheet::Episode;
use library::{Art, Title, sync};
use player::{Beside, EndReason, LoadRequest, PlayerEvent, PlayerStats, SeekTo, Track, TrackKind};
use silo::playback::{AUTO, Again, Machine};
use silo::types::{
    AudioPreferenceUpdate, SelectedTracksV3, SubtitleInventoryItemV3, SubtitlePreferenceUpdate, SubtitleSearchResult,
    TrackIdentityV3, WatchDetail, WatchFileVersion, WatchMarker, WatchTrickplay,
};
use tokio::sync::mpsc;
use ui::anim::Entrance;
use ui::spring::{Spring, Tune};

use super::Screen;
use super::controls::sound_icon;
use super::player_menu::Panel;
use crate::data::language;
use crate::desktop::{Desktop, Now, Remote};
use crate::engine::Engine;
use crate::i18n::tr;
use crate::knob::{self, DELAY, Knob};
use crate::layout::{self, Box2};
use crate::meter;
use crate::pictures;
use crate::play::{self, Load, Order, Place, Refusal, Told, Window as Reach, Worth};
use crate::report::Fault;
use crate::settings::Sight;
use crate::state::{State, Tab, View};
use crate::timeline::Timeline;
use crate::together::{Here, Want};

/// Dolby Vision without a base layer that other players understand.
pub(super) fn unshowable(tracks: &[Track]) -> bool {
    tracks.iter().any(|t| t.kind == TrackKind::Video && t.dolby_vision_profile == Some(5))
}

/// The controls leave this long after the last sign of the user.
const CALM: Duration = Duration::from_millis(2800);
/// Without news of mpv for this long, a film that should go on does not.
const STUCK: Duration = Duration::from_millis(500);
/// Without a new picture, the film waits: said after this long…
const STALL: Duration = Duration::from_secs(2);
/// …and the server is asked again after this one.
const LOST: Duration = Duration::from_secs(12);
/// A film that stops this long before its end was cut.
const CUT: f64 = 8.;
/// How many times a film is taken back without having played in between.
const TRIES: u32 = 3;
/// The picture is taken along more softly when a film starts.
const LAUNCH: Duration = Duration::from_millis(1500);
/// A film that stops here is over: the end of the credits does not have to be watched.
const OVER: f64 = 0.95;
const STILL: Duration = Duration::from_millis(260);
/// Jump of the arrows.
pub(super) const JUMP: f64 = 10.;
/// A card that became the picture leaves after this long, once the film is behind it.
const FLIGHT: Duration = Duration::from_millis(950);
const LAND: Duration = Duration::from_millis(500);
pub(super) const FADE: Duration = Duration::from_millis(420);
/// Between the subtitles and the line of time.
const ABOVE: f32 = 14.;
/// What a key did is said for this long.
pub(super) const FLASH: Duration = Duration::from_millis(900);
/// A film that others move has to play for this long somewhere before that place is worth keeping.
const WATCHED: f64 = 10.;
/// Two positions mpv says one after the other are not further apart than this.
const STRIDE: std::ops::RangeInclusive<f64> = -0.5..=2.;
/// The chapter before, rather than the start of this one, for this many seconds after it started.
const AGAIN: f64 = 3.;

/// A film or an episode.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct What {
    /// On the server when it is there, on this PC otherwise.
    pub id: String,
    pub file: Option<PathBuf>,
    pub title: String,
    /// Season and number.
    pub episode: Option<(u32, u32)>,
    pub minutes: f32,
}

/// How a film is opened for a room.
pub(super) struct Shared {
    /// Its title in the library, which may not have it.
    pub key: Option<String>,
    pub file: Option<String>,
    /// The room is not paused.
    pub on: bool,
}

/// When the film stops by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sleep {
    At(Instant),
    /// With the film, or with the episode.
    End,
}

impl Sleep {
    pub fn after(minutes: u32) -> Self {
        Self::At(Instant::now() + Duration::from_secs(u64::from(minutes) * 60))
    }

    /// Minutes left, the one that runs included. None when it waits for the end.
    pub fn left(self, now: Instant) -> Option<u32> {
        match self {
            Self::At(at) => Some(at.saturating_duration_since(now).as_secs().div_ceil(60) as u32),
            Self::End => None,
        }
    }

    fn due(self, now: Instant) -> bool {
        matches!(self, Self::At(at) if at <= now)
    }
}

/// What a key just did, for a moment on the picture.
pub(super) struct Flash {
    pub icon: &'static str,
    pub text: String,
    pub since: Instant,
    /// Seconds jumped so far: several presses add up.
    jumped: f64,
}

/// Subtitles, as they were chosen.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Subtitle {
    #[default]
    Nothing,
    /// A track of a file of this PC, as mpv numbers them.
    File(i64),
    /// A track the server knows.
    Silo(String),
}

/// Subtitles looked for outside of the file.
#[derive(Default)]
pub(super) enum Search {
    #[default]
    No,
    Asked,
    Found(Vec<SubtitleSearchResult>),
    /// One was asked for. The tracks there were before tell which one it is.
    Taken(Vec<String>),
}

pub(super) struct Playing {
    pub what: What,
    pub engine: Option<Engine>,
    orders: Option<mpsc::UnboundedSender<Order>>,
    /// What the user wants, whatever the film does.
    pub on: bool,
    place: Place,
    /// When mpv last said so.
    placed: Instant,
    /// Where the film is being taken, until it is there.
    seeking: Option<f64>,
    /// Where the room was asked to go. The film goes when it answers.
    pub wanted: Option<f64>,
    /// The film of the room: what the user does with it goes through the room.
    pub shared: bool,
    /// Others chose where it is: only what is really watched is kept.
    guided: bool,
    /// It was started from its beginning, wherever it had been left.
    again: bool,
    /// Seconds played since the last jump, and the last one worth keeping.
    played: f64,
    watched: Option<f64>,
    /// The file everyone in the room watches.
    fixed: Option<String>,
    /// How fast it goes to come back to the room.
    rate: f64,
    pub load: Option<Box<Load>>,
    pub detail: Option<Box<WatchDetail>>,
    /// The file is open, and its tracks were chosen.
    loaded: bool,
    settled: bool,
    /// The last picture that is not of this film, and when the first one of it came.
    before: u64,
    shown: Option<Instant>,
    asked: Instant,
    /// When the film last went on.
    moved: Instant,
    /// Position the last attempt to take it back started from.
    tries: (u32, f64),
    pub waiting: bool,
    /// The server ended the session.
    gone: bool,
    /// The end was refused once: it goes on to its last image.
    pub stay: bool,
    ended: bool,
    /// The intro was skipped by itself.
    skipped: bool,
    pub tracks: Vec<Track>,
    pub audio: Option<usize>,
    pub subtitle: Subtitle,
    pub search: Search,
    /// Texts already fetched, by track.
    texts: HashMap<String, PathBuf>,
    /// In percent.
    pub speed: u32,
    /// Milliseconds the subtitles come later. For this film: the next one has others.
    pub delay: i32,
    /// What was asked for, see [`silo::playback::Wanted::quality`].
    pub quality: String,
    /// The film waits here for another stream that the user asked for.
    held: Option<f64>,
    /// The tracks before that, to go back to when it does not come.
    undo: (Option<usize>, Subtitle),
    /// Seconds of the film, and their names.
    pub chapters: Vec<(f64, String)>,
    pub sleep: Option<Sleep>,
    pub flash: Option<Flash>,
    /// The list of the keys is open.
    pub keys: bool,
    /// The episodes that follow, kept when the film goes to the corner: its page may be left.
    pub after: VecDeque<What>,
    /// The options mpv was told.
    dressed: Vec<(&'static str, String)>,
    /// Nothing is said at this moment: the look of the subtitles is shown on a sample.
    pub quiet: bool,
    /// The last click paused the film or let it go on: a second one takes it back.
    clicked: bool,
    pub mute: bool,
    pub stats: PlayerStats,
    pub tiles: Option<WatchTrickplay>,
    pub line: Timeline,
    /// Where the film was when the hand took the line: what is looked for with it is not watched.
    pub taken: Option<f64>,
    /// The hand rests on the line: the exact image, after the nearest one that came at once.
    exact: Task<()>,
    pub controls: Spring,
    last: Option<Instant>,
    pub born: Entrance,
    /// The menu that is open, and the one still on screen while it closes.
    pub menu: Option<Panel>,
    pub drawn: Panel,
    /// The ones that led to it.
    pub trail: Vec<Panel>,
    /// When it took the place of another one, and whether it was further in.
    pub turned: Option<(Instant, bool)>,
    /// Row of the menu the arrows are on.
    pub row: Option<usize>,
    pub menu_scroll: ScrollHandle,
    size: (u32, u32),
    /// Its title in the library, or the series.
    pub key: String,
    /// The window was made full for the film.
    pub full: bool,
    launched: Option<Instant>,
    _tasks: Vec<Task<()>>,
}

/// A card that becomes the picture.
pub(super) struct Flight {
    pub art: Art,
    pub at: [Spring; 5],
    born: Instant,
    /// When the film was there to take its place.
    landing: Option<Instant>,
    last: Option<Instant>,
}

/// What follows this film.
#[derive(Clone)]
pub(super) struct Next {
    pub title: usize,
    pub name: String,
    pub text: String,
    /// None when the page has to be read first.
    pub what: Option<What>,
    /// The next episode starts by itself after this many seconds.
    wait: Option<u32>,
}

impl Next {
    pub fn left(&self) -> Option<u32> {
        self.wait
    }
}

/// Percents offered at once, the ends of what can be chosen, and one step of the keys.
pub(super) const SPEEDS: [u32; 7] = [50, 75, 100, 125, 150, 175, 200];
const SPEED_STEP: u32 = 5;

/// `1,25×`
pub(super) fn speed_text(percent: u32) -> String {
    let text = format!("{:.2}", f64::from(percent) / 100.);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{}×", if crate::i18n::french() { text.replace('.', ",") } else { text.to_owned() })
}

impl Playing {
    fn new(what: What) -> Self {
        let place = Place { duration: f64::from(what.minutes) * 60., ..Place::default() };
        Self {
            what,
            engine: None,
            orders: None,
            on: true,
            place,
            placed: Instant::now(),
            seeking: None,
            wanted: None,
            shared: false,
            guided: false,
            again: false,
            played: 0.,
            watched: None,
            fixed: None,
            rate: 1.,
            load: None,
            detail: None,
            loaded: false,
            settled: false,
            before: 0,
            shown: None,
            asked: Instant::now(),
            moved: Instant::now(),
            tries: (0, 0.),
            waiting: false,
            gone: false,
            stay: false,
            ended: false,
            skipped: false,
            tracks: Vec::new(),
            audio: None,
            subtitle: Subtitle::Nothing,
            search: Search::No,
            texts: HashMap::new(),
            speed: 100,
            delay: 0,
            quality: AUTO.to_owned(),
            after: VecDeque::new(),
            held: None,
            undo: (None, Subtitle::Nothing),
            chapters: Vec::new(),
            sleep: None,
            flash: None,
            keys: false,
            dressed: Vec::new(),
            quiet: true,
            clicked: false,
            mute: false,
            stats: PlayerStats::default(),
            tiles: None,
            line: Timeline::new(),
            taken: None,
            exact: Task::ready(()),
            controls: Spring::unit(0., Tune::CONTROLS),
            last: None,
            born: Entrance::now(),
            menu: None,
            drawn: Panel::Root,
            trail: Vec::new(),
            turned: None,
            row: None,
            menu_scroll: ScrollHandle::new(),
            size: (0, 0),
            key: String::new(),
            full: false,
            launched: Some(Instant::now()),
            _tasks: Vec::new(),
        }
    }

    /// The next size is given to mpv at once.
    pub fn forget_size(&mut self) {
        self.size = (0, 0);
    }

    /// Second of the film to show: where it is, or is asked to go.
    pub fn position(&self) -> f64 {
        self.wanted.unwrap_or(self.at())
    }

    /// Second of the film on screen, or being taken to. The room may refuse the one it was asked for.
    fn at(&self) -> f64 {
        self.seeking.unwrap_or(self.place.position)
    }

    /// mpv is at this second.
    fn advance(&mut self, at: f64) {
        let step = at - self.place.position;
        if !STRIDE.contains(&step) {
            self.played = 0.;
        } else if self.seeking.is_none() {
            self.played += step.max(0.);
        }
        self.place.position = at;
        self.watch();
    }

    fn watch(&mut self) {
        if self.guided && self.played >= WATCHED {
            self.watched = Some(self.place.position);
            // Nobody else moves it any more, and it was watched where they left it.
            self.guided = self.shared;
        }
    }

    #[cfg(test)]
    pub fn seeking(&self) -> Option<f64> {
        self.seeking
    }

    /// What a room has to know of it.
    pub fn beside_others(&self, now: Instant) -> Here {
        let since = now.saturating_duration_since(self.placed);
        let busy = self.seeking.is_some() || self.held.is_some();
        let still = self.on && self.loaded && !busy && since > STUCK;
        // mpv does not speak at each image.
        let since = if self.on && self.loaded && !busy { since.min(STUCK).as_secs_f64() * self.rate } else { 0. };
        Here {
            position: self.place.position + since,
            duration: self.place.duration,
            on: self.on,
            open: self.loaded || self.ended,
            busy,
            still,
            ended: self.ended,
            window: self.load.as_ref().map_or(Reach::default(), |l| l.window),
        }
    }

    pub fn set_rate(&mut self, rate: f64) {
        self.rate = rate;
        self.tell(|p| p.set_speed(rate));
    }

    pub fn duration(&self) -> f64 {
        self.place.duration
    }

    pub fn share(&self) -> f32 {
        if self.place.duration > 0. { (self.position() / self.place.duration) as f32 } else { 0. }
    }

    /// The server made this stream, with the tracks it was asked for.
    pub fn converted(&self) -> bool {
        self.load.as_ref().is_some_and(|l| !l.original)
    }

    pub fn local(&self) -> bool {
        self.what.file.is_some()
    }

    /// The file that plays, among those the server has of this film.
    pub fn version(&self) -> Option<&WatchFileVersion> {
        let versions = &self.detail.as_ref()?.versions;
        let playing = self.load.as_ref().map(|l| l.source.media_file_id.as_str());
        versions.iter().find(|v| Some(v.file_id.as_str()) == playing).or(versions.first())
    }

    /// The other files that hold the whole film, and this one.
    pub fn versions(&self) -> impl Iterator<Item = &WatchFileVersion> {
        let all = self.detail.as_ref().map_or(&[][..], |d| &d.versions);
        all.iter().filter(|v| v.presentation_part_index.is_none_or(|part| part <= 1))
    }

    /// Number of the chapter this second is in.
    pub fn chapter_at(&self, at: f64) -> Option<usize> {
        self.chapters.iter().rposition(|(start, _)| *start <= at + 0.05)
    }

    fn read_chapters(&mut self) {
        let named = self.version().map(|v| &v.chapters).filter(|c| !c.is_empty());
        if let Some(chapters) = named {
            self.chapters = chapters.iter().map(|c| (c.start_seconds, c.title.clone())).collect();
        }
    }

    pub fn read_stats(&mut self) {
        if let Some(player) = self.engine.as_ref().and_then(|e| e.player()) {
            (self.stats, self.quiet) = (player.stats(), player.subtitle_text().is_none());
        }
    }

    /// Whether the picture has more light than the screen, and has to be brought back to it.
    pub fn wide_range(&self) -> bool {
        matches!(self.stats.gamma.as_deref(), Some("pq" | "hlg"))
    }

    /// Where the chapters start, as shares of the film.
    pub fn marks(&self) -> Vec<f32> {
        let share = |(at, _): &(f64, String)| (at / self.place.duration.max(1.)) as f32;
        let inside = |at: &f32| (0.002..0.998).contains(at);
        self.chapters.iter().map(share).filter(inside).collect()
    }

    /// Stops on this image until another stream comes.
    fn hold(&mut self) {
        if self.held.is_none() {
            self.undo = (self.audio, self.subtitle.clone());
        }
        (self.held, self.waiting) = (Some(self.at()), true);
        self.tell(|p| p.pause());
    }

    fn let_go(&mut self) -> Option<f64> {
        let held = self.held.take()?;
        (self.waiting, self.moved) = (false, Instant::now());
        let on = self.on;
        self.tell(|p| p.set_paused(!on));
        Some(held)
    }

    fn here(&self) -> Place {
        let looking = self.taken.filter(|_| self.line.held().is_some());
        let worth = match self.watched {
            _ if !self.guided => Worth::Here,
            Some(at) => Worth::Only(at),
            None => Worth::Nothing,
        };
        Place { position: looking.unwrap_or(self.at()), paused: !self.on, worth, ..self.place }
    }

    /// Opens `load` at this second of it, with the tracks that were chosen.
    fn request(&self, load: &Load, start: f64) -> LoadRequest {
        LoadRequest {
            url: load.url.clone(),
            start: (start > 0.).then_some(start),
            paused: !self.on,
            audio: self.audio.filter(|_| load.original && !self.local()).map(|k| k as i64 + 1),
            without_subtitles: !self.local(),
            beside: match &self.what.file {
                Some(file) if library::offline::is_copy(file) => Beside::Folder,
                Some(_) => Beside::Named,
                None => Beside::Nothing,
            },
            ..LoadRequest::default()
        }
    }

    fn order(&self, order: Order) {
        if let Some(orders) = &self.orders {
            _ = orders.send(order);
        }
    }

    fn tell(&self, command: impl FnOnce(&player::Player) -> player::Result<()>) {
        if let Some(engine) = &self.engine {
            engine.tell(command);
        }
    }

    /// The frame to paint, and its opacity.
    pub fn picture(&self) -> Option<(stage::Picture, f32)> {
        let shown = self.shown?;
        let picture = self.engine.as_ref()?.film()?.picture().filter(|p| p.sequence() > self.before)?;
        Some((picture, (ui::anim::since(shown).as_secs_f32() / FADE.as_secs_f32()).min(1.)))
    }

    pub fn tracks_of(&self, kind: TrackKind) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(move |t| t.kind == kind)
    }

    pub fn inventory(&self) -> &[SubtitleInventoryItemV3] {
        self.load.as_ref().map_or(&[], |l| &l.subtitles)
    }

    /// The tracks as the server has to be asked for them.
    fn selection(&self) -> SelectedTracksV3 {
        let file = self.load.as_ref().map(|l| l.source.media_file_id.clone()).unwrap_or_default();
        let audio = self.audio.map(|k| TrackIdentityV3 { id: format!("file:{file}:audio:{k}"), index: Some(k as i64) });
        let subtitle = match &self.subtitle {
            Subtitle::Silo(id) => self.inventory().iter().find(|t| &t.track_id == id).map(play::identity),
            _ => None,
        };
        SelectedTracksV3 { audio, subtitle }
    }

    /// The part of the film where something can be skipped, and what.
    pub fn skippable(&self) -> Option<(&'static str, f64)> {
        let intro = self.intro().map(|end| (tr("Passer le générique", "Skip intro"), end));
        let recap = || self.inside(self.version()?.recap);
        intro.or_else(|| recap().map(|end| (tr("Passer le résumé", "Skip recap"), end)))
    }

    /// Where the intro ends, when the film is in it.
    fn intro(&self) -> Option<f64> {
        self.inside(self.version()?.intro)
    }

    fn inside(&self, marker: Option<WatchMarker>) -> Option<f64> {
        let at = self.position();
        marker.filter(|m| (m.start_seconds..m.end_seconds - 1.).contains(&at)).map(|m| m.end_seconds)
    }

    /// Second the credits start at, when the server knows it and nothing follows them.
    fn credits(&self) -> Option<f64> {
        let credits = self.version()?.credits?;
        let to_the_end = self.place.duration - credits.end_seconds < 60.;
        (to_the_end && credits.start_seconds > self.place.duration / 2.).then_some(credits.start_seconds)
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.order(Order::Stop(self.here()));
    }
}

impl Flight {
    fn new(art: Art, from: Box2, to: Box2) -> Self {
        let mut at = [from.x, from.y, from.w, from.h, from.r].map(|v| Spring::px(v, Tune::STILL));
        for (spring, goal) in at.iter_mut().zip([to.x, to.y, to.w, to.h, 0.]) {
            spring.goal = goal;
        }
        Self { art, at, born: Instant::now(), landing: None, last: None }
    }

    pub fn opacity(&self) -> f32 {
        self.landing.map_or(1., |since| 1. - (ui::anim::since(since).as_secs_f32() / LAND.as_secs_f32()).min(1.))
    }
}

impl Screen {
    /// The film or the episode the button of the page plays. None when the episodes are not known yet.
    pub(super) fn what(&self, title: usize) -> Option<What> {
        let t = self.library.titles.get(title)?;
        if !t.is_series() {
            return Some(What {
                id: t.silo.clone().unwrap_or_else(|| t.id.clone()),
                file: t.file.clone(),
                title: t.title.clone(),
                episode: None,
                minutes: t.minutes,
            });
        }
        if let Some(next) = &t.next {
            return Some(What {
                id: next.id.clone(),
                file: self.library.files.get(&next.id).cloned(),
                title: t.title.clone(),
                episode: Some((next.season, next.number)),
                minutes: if next.minutes > 0. { next.minutes } else { t.minutes },
            });
        }
        let sheet = Some(&self.page.sheet).filter(|s| s.id == t.id)?;
        let regular = || sheet.episodes.iter().filter(|e| e.season > 0);
        let episode = regular().find(|e| !e.seen).or_else(|| regular().next()).or(sheet.episodes.first())?;
        Some(self.episode_of(t, episode))
    }

    pub(super) fn episode_of(&self, title: &Title, e: &Episode) -> What {
        What {
            id: e.id.clone(),
            file: self.library.files.get(&e.id).cloned(),
            title: title.title.clone(),
            episode: Some((e.season, e.number)),
            minutes: if e.minutes > 0. { e.minutes } else { title.minutes },
        }
    }

    /// Whether there is a video to play for this title.
    pub(super) fn playable(&self, title: &Title) -> bool {
        let local = title.file.is_some()
            || title.next.as_ref().is_some_and(|next| self.library.files.contains_key(&next.id))
            // Which episode comes first is known once its page is read.
            || title.is_series() && title.here && title.next.is_none();
        local || !self.offline && self.backend.as_ref().is_some_and(|b| b.client.is_some()) && title.silo.is_some()
    }

    /// Plays what the button of the title in the picture says.
    pub(super) fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.state.current;
        if !self.library.titles.get(title).is_some_and(|t| self.playable(t)) {
            return;
        }
        // Leaving the film leads to its page, and from there to where it was started.
        if self.state.view != View::Title {
            self.open_title(title, window, cx);
        }
        match self.what(title) {
            Some(what) => self.play(what, None, window, cx),
            None => self.page.play = true,
        }
    }

    /// Same, from the first second.
    pub(super) fn watch_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(what) = self.what(self.state.current) {
            self.play(what, Some(0.), window, cx);
        }
    }

    /// Plays it here, for the room when `shared` says so.
    pub(super) fn play_here(
        &mut self,
        what: What,
        from: Option<f64>,
        shared: Option<Shared>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let again = self.state.mini && shared.is_none();
        if again && self.playing.as_ref().is_some_and(|p| p.what.id == what.id) {
            self.grow_film(window, cx);
            return from.into_iter().for_each(|at| self.seek(at, cx));
        }
        self.begin(what, from, shared, false, window, cx);
    }

    /// Starts a film in the place of the one that plays: in the picture, or where that one is, in the corner.
    fn begin(
        &mut self,
        what: What,
        from: Option<f64>,
        shared: Option<Shared>,
        corner: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !corner {
            self.state.mini = false;
            self.close_over_film();
        }
        self.small_makes_room(corner, window, cx);
        let before = self.playing.as_ref().map(|p| p.key.clone()).filter(|_| corner);
        let known = self.left.take().filter(|(id, _)| *id == what.id).map(|(_, at)| at);
        // Without a database, the library is all that says where it was left.
        let sample = || {
            let title = self.library.titles.get(self.state.current).filter(|_| self.backend.is_none())?;
            Some(f64::from(title.progress * title.minutes) * 60.)
        };
        let from = match self.settings.resume {
            true => from.or(known).or_else(sample),
            false => from.or(Some(0.)),
        };
        // The same mpv goes from one film to the next.
        let mut playing = Playing::new(what);
        playing.quality.clone_from(&self.settings.quality);
        let engine = match self.playing.take() {
            Some(mut last) => {
                (playing.full, playing.mute, playing.sleep) = (last.full, last.mute, last.sleep);
                // From one episode to the next, what was chosen for the series stays.
                if last.what.title == playing.what.title {
                    (playing.speed, playing.quality) = (last.speed, std::mem::take(&mut last.quality));
                }
                last.engine.take()
            }
            None => {
                self.fade_preview();
                let engine = self.preview.take_engine();
                engine.iter().for_each(|e| e.tell(|p| p.stop()));
                engine
            }
        };
        playing.key = match &shared {
            Some(shared) => shared.key.clone(),
            None if corner => before,
            None => self.library.titles.get(self.state.current).map(|t| t.id.clone()),
        }
        .unwrap_or_default();
        if let Some(Shared { file, on, .. }) = shared {
            (playing.shared, playing.guided) = (true, true);
            (playing.fixed, playing.on, playing.speed) = (file, on, 100);
        }
        playing.place.position = from.unwrap_or(0.);
        playing.again = from == Some(0.) && !playing.shared;
        self.playing = Some(playing);
        if !corner {
            self.aspect = None;
            self.state.view = View::Play;
            self.state.scenes = false;
            self.state.hot_card = None;
            self.motion.tune_picture(Tune::PICTURE_LAUNCH);
            self.last_input = Instant::now();
            window.focus(&self.focus, cx);
        }
        self.read_tiles(cx);
        match engine {
            #[cfg(test)]
            _ if self.pretends.is_some() => self.run_film(Arc::default(), from, window, cx),
            Some(engine) => self.start(engine, from, window, cx),
            None => {
                let ahead = self.preview.ahead.take();
                let built = ahead.unwrap_or_else(|| cx.background_executor().spawn(async { Engine::new() }));
                let task = cx.spawn_in(window, async move |this, cx| {
                    let built = built.await;
                    _ = this.update_in(cx, |this, window, cx| match built {
                        Ok(engine) => this.start(engine, from, window, cx),
                        Err(error) => {
                            log::error!("no player: {error}");
                            this.close_film(window, cx);
                            let text = tr("La vidéo ne démarre pas sur ce PC.", "Video does not start on this PC.");
                            this.fail(Fault::new(text), cx);
                        }
                    });
                });
                if let Some(playing) = &mut self.playing {
                    playing._tasks.push(task);
                }
            }
        }
        self.listen_to_desktop(window, cx);
        self.tell_desktop();
        self.changed(cx);
    }

    fn start(&mut self, engine: Engine, from: Option<f64>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(playing) = &mut self.playing else { return };
        // What the last film still had to say.
        while engine.events.try_recv().is_ok() {}
        playing.before = engine.film().and_then(|f| f.picture()).map_or(0, |p| p.sequence());
        let (frames, events) = (engine.frames.clone(), engine.events.clone());
        let (mute, speed) = (playing.mute, f64::from(playing.speed) / 100.);
        engine.tell(|p| p.set_mute(mute));
        engine.tell(|p| p.set_speed(speed));
        engine.tell(|p| p.shift_subtitles(0.));
        let machine = engine.machine.clone();
        playing.engine = Some(engine);
        self.run_film(machine, from, window, cx);
        let Some(playing) = &mut self.playing else { return };
        playing._tasks.extend([
            cx.spawn(async move |this, cx| {
                while frames.recv_async().await.is_ok() {
                    if this.update(cx, |this, cx| this.new_frame(cx)).is_err() {
                        break;
                    }
                }
            }),
            cx.spawn_in(window, async move |this, cx| {
                while let Ok(event) = events.recv_async().await {
                    if this.update_in(cx, |this, window, cx| this.player_said(event, window, cx)).is_err() {
                        break;
                    }
                }
            }),
        ]);
        self.size_film(window);
        self.dress_film();
        self.send_sound(cx);
    }

    /// What talks to the server about the film, for as long as it plays.
    fn run_film(&mut self, machine: Arc<Machine>, from: Option<f64>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(playing) = &mut self.playing else { return };
        let (orders, receive) = mpsc::unbounded_channel();
        let (tell, told) = flume::unbounded();
        let film = play::Film {
            id: playing.what.id.clone(),
            file: playing.what.file.clone(),
            from,
            quality: playing.quality.clone(),
            fixed: playing.fixed.clone(),
            shared: playing.shared,
        };
        let (client, db) = self.backend.as_ref().map_or((None, None), |b| (b.client.clone(), b.db()));
        let work = play::run(client, db, machine, film, receive, tell);
        match &mut self.backend {
            Some(backend) => {
                let done = backend.run_film(work);
                cx.spawn(async move |this, cx| {
                    done.await;
                    // How far each title is changed.
                    _ = this.update(cx, |this, _| this.backend.as_ref().map(|b| b.show_again()));
                })
                .detach();
            }
            None => cx.background_executor().spawn(work).detach(),
        }
        playing.orders = Some(orders);
        playing._tasks = vec![
            cx.spawn_in(window, async move |this, cx| {
                while let Ok(told) = told.recv_async().await {
                    if this.update_in(cx, |this, window, cx| this.told(told, window, cx)).is_err() {
                        break;
                    }
                }
            }),
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if this.update_in(cx, |this, window, cx| this.tick(window, cx)).is_err() {
                        break;
                    }
                }
            }),
        ];
    }

    /// Sends the sound where the settings say.
    pub(super) fn send_sound(&self, cx: &mut Context<Self>) {
        let engine = self.playing.as_ref().and_then(|p| p.engine.as_ref());
        let Some(outputs) = engine.and_then(|e| e.player()).map(|p| p.outputs()) else { return };
        let output = self.settings.output.clone().unwrap_or_else(|| "auto".into());
        let chosen = cx.background_executor().spawn(async move { outputs.choose(&output) });
        cx.spawn(async move |_, _| {
            if let Err(error) = chosen.await {
                log::warn!("the output of the sound: {error}");
            }
        })
        .detach();
    }

    pub(super) fn outputs(&self) -> Option<player::Outputs> {
        self.playing.as_ref()?.engine.as_ref()?.player().map(|p| p.outputs())
    }

    fn read_tiles(&mut self, cx: &mut Context<Self>) {
        let Some(playing) = &mut self.playing else { return };
        let id = playing.what.id.clone();
        let Some(backend) = &self.backend else {
            playing.tiles = self.library.tiles.get(&id).cloned();
            return;
        };
        let (Some(db), client) = (backend.db(), backend.client.clone().filter(|_| !self.offline)) else { return };
        let asked = id.clone();
        let read = backend.run(async move { sync::tiles(client.as_ref(), &db, &asked).await });
        cx.spawn(async move |this, cx| {
            let tiles = match read.await {
                Some(Ok(tiles)) => tiles,
                Some(Err(error)) => return log::debug!("no images for seeking: {error}"),
                None => return,
            };
            _ = this.update(cx, |this, _| {
                if let Some(playing) = this.playing.as_mut().filter(|p| p.what.id == id) {
                    playing.tiles = tiles;
                }
            });
        })
        .detach();
    }

    // ---- what the player and the server say ----------------------------------------------

    fn new_frame(&mut self, cx: &mut Context<Self>) {
        let Some(playing) = &mut self.playing else { return };
        if playing.loaded && playing.shown.is_none() {
            let picture = playing.engine.as_ref().and_then(|e| e.film()).and_then(|f| f.picture());
            if picture.is_some_and(|p| p.sequence() > playing.before) {
                playing.shown = Some(Instant::now());
                meter::took("first image", playing.asked);
            }
        }
        cx.notify();
    }

    fn player_said(&mut self, event: PlayerEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        match event {
            PlayerEvent::Loaded => {
                (p.loaded, p.ended, p.moved) = (true, false, Instant::now());
                if p.shown.is_none() {
                    let last = p.engine.as_ref().and_then(|e| e.film()).and_then(|f| f.picture());
                    p.before = last.map_or(p.before, |f| f.sequence());
                }
                self.settle_tracks();
            }
            PlayerEvent::Position(at) if p.loaded => {
                let at = at + p.load.as_ref().map_or(0., |l| l.offset);
                if at != p.place.position {
                    (p.moved, p.waiting) = (Instant::now(), false);
                }
                p.advance(at);
                p.placed = Instant::now();
                if (at - p.tries.1).abs() > 20. {
                    p.tries = (0, at);
                }
                self.skip_intro(cx);
                self.look_for_end(window, cx);
            }
            PlayerEvent::Restarted => {
                if p.held.is_none() {
                    (p.seeking, p.waiting) = (None, false);
                }
                (p.moved, p.placed) = (Instant::now(), Instant::now());
            }
            // The server knows the length better than a stream that starts in the middle.
            PlayerEvent::Duration(length) if p.load.as_ref().is_some_and(|l| l.source.duration_seconds.is_none()) => {
                p.place.duration = length + p.load.as_ref().map_or(0., |l| l.offset);
            }
            PlayerEvent::VideoSize(w, h) => {
                self.aspect = Some(w as f32 / h as f32);
                self.changed(cx);
                self.size_film(window);
            }
            PlayerEvent::Tracks(tracks) => {
                p.tracks = tracks;
                if p.local() {
                    p.tracks.iter_mut().filter(|t| t.external).for_each(read_name);
                }
                self.settle_tracks();
            }
            // The server has names for them, the stream it makes may have none.
            PlayerEvent::Chapters(chapters) if p.version().is_none_or(|v| v.chapters.is_empty()) => {
                let offset = p.load.as_ref().map_or(0., |l| l.offset);
                p.chapters = chapters.into_iter().map(|c| (c.time + offset, c.title)).collect();
            }
            PlayerEvent::Ended(EndReason::Eof) if p.loaded => {
                p.loaded = false;
                let missing = p.place.duration - p.place.position;
                // The length of some files of this PC is only a guess.
                let cut = missing > CUT && (!p.local() || p.place.position < p.place.duration * OVER);
                if cut {
                    self.broken("cut", window, cx);
                } else {
                    p.ended = true;
                    p.place.position = p.place.duration;
                    p.watch();
                    self.finish(window, cx);
                }
            }
            // Before that, it is about the last film.
            PlayerEvent::Failed(error) if p.load.is_some() => {
                log::warn!("the player stopped: {error}");
                p.loaded = false;
                self.broken("load_failed", window, cx);
            }
            PlayerEvent::Error(error) => log::debug!("player: {error}"),
            PlayerEvent::Shutdown => self.close_film(window, cx),
            _ => {}
        }
        cx.notify();
    }

    /// The film stopped before its end.
    fn broken(&mut self, why: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        let at = p.at();
        p.tries.0 += 1;
        if p.local() || p.tries.0 > TRIES {
            let text = tr("La lecture s’est arrêtée : ce fichier ne se lit pas.", "Playback stopped: unreadable file.");
            self.close_film(window, cx);
            return self.fail(Fault::coded(text, why), cx);
        }
        (p.seeking, p.waiting, p.moved) = (Some(at), true, Instant::now());
        // Before the first picture this way of playing does not work. After it, the connection was cut.
        let again = if p.shown.is_none() { Again::Failed(why) } else { Again::Lost };
        p.order(Order::Again(again, at));
    }

    fn told(&mut self, told: Told, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        match told {
            Told::Detail(detail) => {
                if let Some(version) = detail.versions.first() {
                    if version.duration_seconds > 0. {
                        p.place.duration = version.duration_seconds;
                    }
                    p.audio = version.effective_audio_track_index.and_then(|k| usize::try_from(k).ok());
                }
                p.detail = Some(detail);
                p.read_chapters();
            }
            Told::Load(load) => self.load(load, cx),
            Told::Kept => {
                if p.held.is_some() {
                    (p.audio, p.subtitle) = std::mem::take(&mut p.undo);
                }
                if let Some(load) = &p.load {
                    p.quality.clone_from(&load.quality);
                }
                p.search = Search::No;
                let place = p.let_go();
                self.fail(
                    Fault::new(tr("Silo n’a pas pu changer la lecture.", "Silo could not change the playback.")),
                    cx,
                );
                if let Some(at) = place {
                    self.seek_here(at, false, cx);
                }
            }
            Told::Instead => {
                let text = tr("Silo ne propose pas cette qualité ici.", "Silo does not offer this quality here.");
                self.complain(text, cx);
            }
            Told::Waiting => p.waiting = true,
            Told::Refused(refusal) => {
                let (text, shared) = (refused(&refusal, p.local()), p.shared);
                if let Refusal::Server(reason) = &refusal
                    && shared
                    && self.ask_another_file(reason, window, cx)
                {
                    return cx.notify();
                }
                let fault = match &refusal {
                    Refusal::Offline => None,
                    // The file is gone from the server.
                    Refusal::Server(reason) if reason.starts_with("source_") => None,
                    Refusal::Server(reason) => Some(Fault::coded(text, reason)),
                    Refusal::Other => Some(Fault::new(text)),
                };
                self.close_film(window, cx);
                self.complain_with(text, fault, cx);
            }
            Told::Gone { paused_too_long } => {
                // Asked again when the user comes back.
                (p.gone, p.on, p.loaded) = (true, false, false);
                p.tell(|p| p.pause());
                if !paused_too_long {
                    self.complain(tr("Silo a arrêté la lecture.", "Silo stopped the playback."), cx);
                }
            }
            Told::Subtitle(id, path) => {
                p.texts.insert(id, path);
                self.apply_subtitle();
            }
            Told::NoSubtitle => {
                (p.subtitle, p.search) = (Subtitle::Nothing, Search::No);
                self.fail(Fault::new(tr("Ces sous-titres ne viennent pas.", "These subtitles cannot be fetched.")), cx);
            }
            Told::Found(found) => p.search = Search::Found(found),
        }
        cx.notify();
    }

    fn load(&mut self, load: Box<Load>, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        if let Some(length) = load.source.duration_seconds.filter(|d| *d > 0.) {
            p.place.duration = length;
        }
        if let (Some(w), Some(h)) = (load.source.width, load.source.height)
            && self.aspect.is_none()
            && w > 0
            && h > 0
        {
            self.aspect = Some(w as f32 / h as f32);
        }
        if p.audio.is_none() {
            p.audio = load.audio.and_then(|k| usize::try_from(k).ok());
        }
        (p.waiting, p.moved) = (false, Instant::now());
        let taken = match &p.search {
            Search::Taken(before) => load.subtitles.iter().find(|t| !before.contains(&t.track_id)),
            _ => None,
        };
        if let Some(taken) = taken {
            (p.subtitle, p.search) = (Subtitle::Silo(taken.track_id.clone()), Search::No);
        }
        // Another file of the film has the same subtitles under other names.
        if let Subtitle::Silo(id) = &p.subtitle
            && !load.subtitles.iter().any(|t| &t.track_id == id)
        {
            let before = p.inventory().iter().find(|t| &t.track_id == id);
            let same = before.and_then(|b| same_subtitle(b, &load.subtitles));
            p.subtitle = same.map_or(Subtitle::Nothing, Subtitle::Silo);
        }
        let known = p.load.as_ref().map(|l| l.source.media_file_id.clone());
        let other = known.is_some_and(|known| known != load.source.media_file_id);
        if other && let Some(k) = load.audio.and_then(|k| usize::try_from(k).ok()) {
            p.audio = Some(k);
        }
        p.quality.clone_from(&load.quality);
        let held = p.let_go();
        // A stream that was cut has to be opened again, even at the same address.
        if load.same && p.loaded {
            p.load = Some(load);
            self.apply_subtitle();
            if let Some(at) = held {
                self.seek_here(at, false, cx);
            }
            return self.changed(cx);
        }
        // The film was taken elsewhere while this stream was on its way.
        let start = match held.map(|at| at - load.offset) {
            Some(at) if load.window.has(at + load.offset) => at.max(0.),
            Some(at) if (at - load.start).abs() > 1. => {
                p.order(Order::Again(Again::Moved, at + load.offset));
                load.start
            }
            _ => load.start,
        };
        p.seeking = Some(held.unwrap_or(start + load.offset));
        let request = p.request(&load, start);
        (p.loaded, p.settled) = (false, false);
        p.tracks.clear();
        let offset = load.offset;
        p.load = Some(load);
        p.read_chapters();
        let late = f64::from(p.delay) / 1000.;
        p.tell(|p| p.shift_subtitles(late - offset));
        p.tell(|p| p.load(&request));
        self.changed(cx);
    }

    /// The tracks of a file that was just opened.
    fn settle_tracks(&mut self) {
        let Some(p) = &mut self.playing else { return };
        if !p.loaded || p.settled || p.tracks.is_empty() {
            return;
        }
        p.settled = true;
        if !p.local() && p.tracks_of(TrackKind::Video).any(|t| t.dolby_vision_profile == Some(5)) {
            // Its colours only make sense to a Dolby Vision screen: green and purple faces otherwise.
            return p.order(Order::Again(Again::Failed("unsupported_dynamic_range"), p.at()));
        }
        if p.local() {
            let number = |p: &Playing, k: usize| p.tracks_of(TrackKind::Audio).nth(k).map(|t| t.id);
            // Opened again, the file keeps the tracks that were chosen.
            let (heard, read) = match (p.audio.and_then(|k| number(p, k)), &p.subtitle) {
                (Some(id), Subtitle::File(read)) => (Some(id), Some(*read)),
                (Some(id), _) => (Some(id), None),
                _ => self.settings.tracks(&p.tracks, tr("fr", "en")),
            };
            let place = p.tracks_of(TrackKind::Audio).position(|t| Some(t.id) == heard);
            p.audio = place;
            p.subtitle = read.map_or(Subtitle::Nothing, Subtitle::File);
            if heard.is_some() {
                p.tell(|p| p.select_audio(heard));
            }
            return p.tell(|p| p.select_subtitle(read));
        }
        if p.subtitle == Subtitle::Nothing
            && p.shown.is_none()
            && let Some(id) = p.detail.as_ref().and_then(|d| first_subtitle(d, p.audio, p.inventory()))
        {
            p.subtitle = Subtitle::Silo(id);
            p.order(Order::Chose(p.selection()));
        }
        self.apply_subtitle();
    }

    /// Makes mpv show the subtitles that were chosen.
    fn apply_subtitle(&mut self) {
        let Some(p) = &self.playing else { return };
        let id = match &p.subtitle {
            Subtitle::Nothing => return p.tell(|p| p.select_subtitle(None)),
            Subtitle::File(id) => return p.tell(|p| p.select_subtitle(Some(*id))),
            Subtitle::Silo(id) => id,
        };
        let load = p.load.as_ref();
        // Drawn in the picture by the server.
        if load.is_some_and(|l| !l.original && l.subtitle.as_ref() == Some(id)) && !p.texts.contains_key(id) {
            let burned = p.inventory().iter().any(|t| &t.track_id == id && t.delivery == "burn_in_only");
            if burned {
                return;
            }
        }
        let Some(track) = p.inventory().iter().find(|t| &t.track_id == id).cloned() else { return };
        let inside = p
            .tracks_of(TrackKind::Subtitle)
            .find(|t| match t.external {
                true => t.title.as_ref() == Some(id),
                false => !p.converted() && track.source == "embedded" && t.stream == track.stream_index,
            })
            .map(|t| t.id);
        if let Some(inside) = inside {
            return p.tell(|p| p.select_subtitle(Some(inside)));
        }
        if track.delivery == "burn_in_only" {
            return p.order(Order::Again(Again::Tracks(p.selection()), p.at()));
        }
        match p.texts.get(id) {
            Some(path) => p.tell(|p| p.add_subtitle(&path.to_string_lossy(), Some(id), track.language.as_deref())),
            None => p.order(Order::Subtitle(Box::new(track))),
        }
    }

    /// Once a second.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let menu = self.playing.as_ref().and_then(|p| p.menu);
        let Some(p) = &mut self.playing else { return };
        if p.loaded && p.seeking.is_none() {
            p.order(Order::At(p.here()));
        }
        if let Some(player) = p.engine.as_ref().and_then(|e| e.player()) {
            match menu {
                Some(Panel::Facts | Panel::Picture) => p.stats = player.stats(),
                Some(Panel::Subtitles) => p.quiet = player.subtitle_text().is_none(),
                _ => {}
            }
        }
        if p.sleep.is_some_and(|sleep| sleep.due(Instant::now())) {
            p.sleep = None;
            if let Some(next) = &mut self.next {
                next.wait = None;
            }
            // The others go on without who sleeps, unless they are their host: then everyone stops.
            if !self.hosts() {
                self.leave_room(cx);
            }
            self.set_playing(false, window, cx);
            self.flash("moon", tr("Bonne nuit", "Good night").to_owned(), cx);
        }
        let Some(p) = &mut self.playing else { return };
        let quiet = p.moved.elapsed();
        if p.on && p.held.is_none() && !p.ended && !p.gone && p.line.held().is_none() && quiet > STALL {
            p.waiting = true;
            if p.loaded && !p.local() && quiet > LOST {
                p.loaded = false;
                self.broken("stalled", window, cx);
            }
        }
        self.size_film(window);
        self.tell_desktop();
        cx.notify();
        let on = self.state.view == View::End && self.playing.as_ref().is_some_and(|p| p.on);
        if let Some(left) = self.next.as_mut().filter(|_| on).and_then(|n| n.wait.as_mut()) {
            *left = left.saturating_sub(1);
            if *left == 0 {
                // Nobody pressed anything: it is not for the room this window may be in.
                self.go_on(false, window, cx);
            }
        }
    }

    /// Media keys, headsets, and the player of the desktop.
    pub(super) fn listen_to_desktop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.desktop.is_some() {
            return;
        }
        let (desktop, remote) = Desktop::start();
        self.desktop = Some(desktop);
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(remote) = remote.recv_async().await {
                if this.update_in(cx, |this, window, cx| this.remote(remote, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn remote(&mut self, remote: Remote, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(live) = self.live.clone().filter(|_| self.live_on || self.small_channel()) {
            return live.update(cx, |live, cx| live.remote(remote, window, cx));
        }
        let end = self.state.view == View::End;
        let Some(p) = &self.playing else { return };
        match remote {
            Remote::PlayPause => self.toggle_play(window, cx),
            Remote::Play => self.set_playing(true, window, cx),
            Remote::Pause => self.set_playing(false, window, cx),
            // A headset that is put down says so too: it is not for everyone.
            Remote::Stop => self.close_film(window, cx),
            Remote::Next if end => self.play_next(window, cx),
            // Only from one episode to the next: a film left by mistake is a nuisance.
            Remote::Next if p.what.episode.is_some() && (!p.shared || self.hosts()) => {
                self.next = self.what_next();
                self.play_next(window, cx);
            }
            Remote::Next => {}
            Remote::SeekBy(by) => self.jump(by, cx),
            Remote::SeekTo(to) => self.seek(to, cx),
        }
    }

    pub(super) fn tell_desktop(&self) {
        let Some(desktop) = &self.desktop else { return };
        desktop.show(self.playing.as_ref().map(|p| Now {
            title: heading(&p.what),
            length: p.place.duration,
            position: p.position(),
            playing: p.on && !p.ended && !p.gone,
        }));
    }

    /// Makes mpv render at the size of the picture at rest. Never while it moves: each change makes new buffers.
    pub(super) fn size_film(&mut self, window: &Window) {
        if let Some((size, _)) = self.small_film() {
            return self.set_film_size(size);
        }
        let calm = self.playing.as_ref().is_some_and(|p| p.size == (0, 0) || p.shown.is_none());
        let still = match self.state.mini {
            true => self.motion.corner_at_rest(),
            false => self.state.view == View::Play && !self.state.scenes && self.motion.picture_at_rest(),
        };
        if !calm && !still {
            return;
        }
        let b = match self.state.mini {
            true => layout::corner(self.motion.frame, self.aspect()),
            false => self.full_picture(),
        };
        let scale = window.scale_factor();
        self.set_film_size(((b.w * scale).round() as u32, (b.h * scale).round() as u32));
    }

    fn set_film_size(&mut self, size: (u32, u32)) {
        let Some(p) = &mut self.playing else { return };
        if size != p.size
            && let Some(film) = p.engine.as_ref().and_then(|e| e.film())
        {
            p.size = size;
            film.set_size(size.0, size.1);
            self.dress_film();
        }
    }

    /// Where the subtitles have to fit.
    pub(super) fn sight(&self) -> Sight {
        if let Some((_, height)) = self.small_film() {
            return Sight { window: height, picture: height, covered: 0. };
        }
        let up = self.playing.as_ref().is_some_and(|p| p.controls.goal > 0.) && self.controls_on();
        let covered = if up { self.motion.frame.h - layout::timeline(self.motion.frame).y + ABOVE } else { 0. };
        Sight { window: self.motion.frame.h, picture: self.full_picture().h, covered }
    }

    /// Tells mpv how the picture, the sound and the subtitles have to be.
    pub(super) fn dress_film(&mut self) {
        let sight = self.sight();
        let Some(p) = &mut self.playing else { return };
        if let Some(player) = p.engine.as_ref().and_then(|e| e.player()) {
            self.settings.apply(player, sight, &mut p.dressed);
        }
    }

    /// Where the film is when nothing else is on screen.
    pub(super) fn full_picture(&self) -> Box2 {
        let alone = State { view: View::Play, fill: self.state.fill, ..State::default() };
        layout::layout(&alone, self.motion.frame, self.aspect()).picture
    }

    // ---- what the user does --------------------------------------------------------------

    pub(super) fn toggle_play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = !self.playing.as_ref().is_some_and(|p| p.on);
        self.set_playing(on, window, cx);
    }

    pub(super) fn set_playing(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        if p.gone {
            return if on {
                self.play_again(window, cx)
            };
        }
        if !p.shared {
            return self.set_playing_here(on, window, cx);
        }
        self.ask_company(if on { Want::Play } else { Want::Pause }, window, cx);
    }

    /// Opens again a film whose session the server ended.
    fn play_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.playing else { return };
        let (what, at) = (p.what.clone(), p.position());
        if p.shared {
            return self.open_shared(window, cx);
        }
        self.play_here(what, Some(at), None, window, cx);
    }

    /// Without asking the room.
    pub(super) fn set_playing_here(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        if p.gone && on {
            return self.play_again(window, cx);
        }
        if p.on == on {
            return;
        }
        // Counted from now: nothing was said while it was paused.
        p.placed = Instant::now();
        (p.on, p.moved, p.waiting) = (on, Instant::now(), p.held.is_some());
        if p.held.is_none() {
            p.tell(|p| p.set_paused(!on));
        }
        if p.loaded {
            p.order(Order::At(p.here()));
        }
        self.motion.nudge_picture(on);
        self.last_input = Instant::now();
        self.tell_desktop();
        cx.notify();
    }

    /// To a second of the film.
    pub(super) fn seek(&mut self, to: f64, cx: &mut Context<Self>) {
        self.seek_to(to, false, cx);
    }

    pub(super) fn seek_to(&mut self, to: f64, near: bool, cx: &mut Context<Self>) {
        self.last_input = Instant::now();
        let Some(p) = self.playing.as_ref().filter(|p| p.shared) else {
            // A place that was chosen here is ours, wherever the film was before.
            self.playing.iter_mut().for_each(|p| p.guided = false);
            return self.seek_here(to, near, cx);
        };
        // What the hand looks for on the line is not for everyone: only where it stops.
        if !near {
            let to = to.clamp(0., (p.place.duration - 1.).max(0.));
            self.ask_company_to_seek(to, cx);
        }
    }

    /// Without asking the room.
    pub(super) fn seek_here(&mut self, to: f64, near: bool, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        let to = to.clamp(0., (p.place.duration - 1.).max(0.));
        if p.held.is_some() {
            // Another stream is on its way: it starts there.
            (p.held, p.seeking) = (Some(to), Some(to));
            return cx.notify();
        }
        let Some(load) = p.load.as_ref().filter(|_| !p.gone) else { return };
        let (whole, inside) = (load.original, load.window.has(to));
        if near && !(p.loaded && inside) {
            return;
        }
        if near {
            p.exact = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(STILL).await;
                _ = this.update(cx, |this, cx| {
                    let held = this.playing.as_ref().and_then(|p| Some(f64::from(p.line.held()?) * p.duration()));
                    if let Some(at) = held {
                        this.seek_here(at, false, cx);
                    }
                });
            });
        }
        (p.seeking, p.moved) = (Some(to), Instant::now());
        // mpv let go of the file at its end.
        if p.ended && whole {
            // Going back in it starts it again. In a room, the room says.
            p.on |= !p.shared;
            let request = p.request(load, to - load.offset);
            (p.ended, p.settled) = (false, false);
            p.tracks.clear();
            p.tell(|p| p.load(&request));
        } else if p.loaded && inside {
            let at = to - load.offset;
            p.tell(|p| p.seek(if near { SeekTo::Near(at) } else { SeekTo::Absolute(at) }));
        } else if !p.local() {
            p.ended = false;
            p.order(Order::Again(Again::Moved, to));
        }
        if !near {
            p.order(Order::At(p.here()));
        }
        cx.notify();
    }

    pub(super) fn jump(&mut self, by: f64, cx: &mut Context<Self>) {
        let Some(at) = self.playing.as_ref().map(Playing::position) else { return };
        self.seek(at + by, cx);
    }

    pub(super) fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        p.mute = !p.mute;
        let mute = p.mute;
        p.tell(|p| p.set_mute(mute));
        cx.notify();
    }

    pub(super) fn set_speed(&mut self, percent: u32, cx: &mut Context<Self>) {
        let Some(p) = self.playing.as_mut().filter(|p| !p.shared) else { return };
        p.speed = percent.clamp(SPEEDS[0], SPEEDS[SPEEDS.len() - 1]);
        let speed = f64::from(p.speed) / 100.;
        p.tell(|p| p.set_speed(speed));
        cx.notify();
    }

    pub(super) fn turn_speed(&mut self, up: bool, cx: &mut Context<Self>) {
        let Some(speed) = self.playing.as_ref().map(|p| p.speed) else { return };
        self.set_speed(if up { speed + SPEED_STEP } else { speed - SPEED_STEP }, cx);
    }

    // The keys act where no menu shows it: they say what they did.

    pub(super) fn speed_said(&mut self, up: bool, cx: &mut Context<Self>) {
        if self.playing.as_ref().is_some_and(|p| p.shared) {
            return;
        }
        self.turn_speed(up, cx);
        let speed = self.playing.as_ref().map_or(100, |p| p.speed);
        self.flash("play", speed_text(speed), cx);
    }

    pub(super) fn delay_said(&mut self, later: bool, cx: &mut Context<Self>) {
        let Some(delay) = self.playing.as_ref().map(|p| p.delay) else { return };
        self.delay_subtitles(if later { delay + DELAY } else { delay - DELAY }, cx);
        let delay = self.playing.as_ref().map_or(0, |p| p.delay);
        self.flash("cc", knob::seconds(delay), cx);
    }

    pub(super) fn mute_said(&mut self, cx: &mut Context<Self>) {
        self.toggle_mute(cx);
        let mute = self.playing.as_ref().is_some_and(|p| p.mute);
        let level = Knob::Volume.text(Knob::Volume.get(&self.settings));
        let text = if mute { tr("Son coupé", "Muted").to_owned() } else { level };
        self.flash(sound_icon(if mute { 0 } else { self.settings.volume }), text, cx);
    }

    /// Milliseconds the subtitles come later.
    pub(super) fn delay_subtitles(&mut self, ms: i32, cx: &mut Context<Self>) {
        const MOST: i32 = 60_000;
        let Some(p) = &mut self.playing else { return };
        p.delay = ms.clamp(-MOST, MOST);
        let late = f64::from(p.delay) / 1000. - p.load.as_ref().map_or(0., |l| l.offset);
        p.tell(|p| p.shift_subtitles(late));
        cx.notify();
    }

    /// Says what a key did.
    pub(super) fn flash(&mut self, icon: &'static str, text: String, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.playing {
            p.flash = Some(Flash { icon, text, since: Instant::now(), jumped: 0. });
        }
        cx.notify();
    }

    /// Keeps the image on screen as a file, without the subtitles.
    pub(super) fn keep_image(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.playing.as_ref().filter(|p| p.shown.is_some()) else { return };
        let Some(camera) = p.engine.as_ref().and_then(|e| e.player()).map(|p| p.camera()) else { return };
        let named = [Some(p.what.title.clone()), p.what.episode.map(|(s, e)| format!("S{s:02}E{e:02}"))];
        let at = library::text::clock(p.position() as f32).replace(':', ".");
        let name: Vec<String> = named.into_iter().flatten().chain([at]).collect();
        // Making the file of a 4K image takes a while.
        let kept = cx.background_executor().spawn(async move {
            let file = pictures::free(&pictures::folder(), &name.join(" "))?;
            camera.keep(&file).map_err(std::io::Error::other)?;
            Ok::<_, std::io::Error>(file)
        });
        cx.spawn(async move |this, cx| {
            let kept = kept.await;
            _ = this.update(cx, |this, cx| match kept {
                Ok(file) => {
                    let folder = file.parent().and_then(|f| f.file_name()).unwrap_or_default().to_string_lossy();
                    this.flash("camera", format!("{} {folder}", tr("Image dans", "Image in")), cx);
                }
                Err(error) => {
                    log::error!("an image cannot be kept: {error}");
                    this.fail(Fault::new(tr("L’image ne s’enregistre pas.", "The image cannot be saved.")), cx);
                }
            });
        })
        .detach();
    }

    /// A jump of the arrows. Presses that follow each other are one longer jump.
    pub(super) fn jump_said(&mut self, by: f64, cx: &mut Context<Self>) {
        let before = self.playing.as_ref().and_then(|p| p.flash.as_ref());
        let before = before.filter(|f| f.jumped * by > 0. && f.since.elapsed() < FLASH).map_or(0., |f| f.jumped);
        self.jump(by, cx);
        let jumped = before + by;
        let (icon, sign) = if by > 0. { ("fwd", "+") } else { ("back", "−") };
        self.flash(icon, format!("{sign}{:.0} s", jumped.abs()), cx);
        if let Some(flash) = self.playing.as_mut().and_then(|p| p.flash.as_mut()) {
            flash.jumped = jumped;
        }
    }

    /// One image further or back, on a film that is paused.
    pub(super) fn step_image(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.playing.as_ref().is_some_and(|p| p.shared) {
            return;
        }
        self.set_playing(false, window, cx);
        if let Some(p) = self.playing.as_ref().filter(|p| p.loaded && p.held.is_none()) {
            p.tell(|p| p.step_frame(forward));
        }
    }

    pub(super) fn step_chapter(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(p) = &self.playing else { return };
        let at = p.position();
        let here = p.chapter_at(at);
        let to = match (forward, here) {
            (true, here) => here.map_or(0, |k| k + 1),
            // Its own start first, unless it was just left.
            (false, Some(k)) if at - p.chapters[k].0 > AGAIN => k,
            (false, Some(k)) if k > 0 => k - 1,
            (false, _) => 0,
        };
        let Some((start, name)) = p.chapters.get(to).cloned() else { return };
        self.seek(start, cx);
        self.flash(if forward { "next" } else { "prev" }, chapter_name(&name, to), cx);
    }

    /// The episode before or after this one, in the order of the page.
    pub(super) fn beside(&self, forward: bool) -> Option<What> {
        // What a room watches is for its host to choose.
        let playing = self.playing.as_ref().filter(|p| !p.shared || self.hosts())?;
        let title = self.library.titles.get(self.state.current).filter(|t| t.is_series())?;
        let episodes = &Some(&self.page.sheet).filter(|s| s.id == title.id)?.episodes;
        let at = episodes.iter().position(|e| e.id == playing.what.id)?;
        let to = if forward { at + 1 } else { at.checked_sub(1)? };
        let episode = episodes.get(to).filter(|e| e.season > 0 || episodes[at].season == 0)?;
        Some(self.episode_of(title, episode))
    }

    /// The buttons around the play button: episodes of a series, chapters of a film.
    pub(super) fn go_beside(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.playing.as_ref().is_some_and(|p| p.what.episode.is_some()) {
            true => self.go_episode(forward, window, cx),
            false => self.step_chapter(forward, cx),
        }
    }

    pub(super) fn go_episode(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(what) = self.beside(forward) {
            self.play(what, None, window, cx);
        }
    }

    pub(super) fn sleep(&mut self, sleep: Option<Sleep>, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.playing {
            p.sleep = sleep;
        }
        cx.notify();
    }

    /// Another quality of the same film. It goes on from the same image, with the same tracks.
    pub(super) fn choose_quality(&mut self, label: String, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        if p.quality == label || p.local() || p.gone {
            return;
        }
        p.hold();
        p.quality.clone_from(&label);
        p.order(Order::Again(Again::Quality(label, p.selection()), p.at()));
        cx.notify();
    }

    /// Another file of the same film, with the sound in the same language.
    pub(super) fn choose_version(&mut self, file: &str, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        // Before the first image, the place to start at is only known by the server.
        if p.load.is_none() || p.gone || p.shared {
            return;
        }
        let here = p.version().map(|v| v.file_id.clone());
        let Some(wanted) = p.versions().find(|v| v.file_id == file && here.as_deref() != Some(file)) else { return };
        let spoken = |of: &WatchFileVersion, k: usize| of.audio_tracks.get(k)?.language.as_deref().map(language);
        let heard = p.version().zip(p.audio).and_then(|(v, k)| spoken(v, k));
        let same = (0..wanted.audio_tracks.len()).find(|k| heard.is_some() && spoken(wanted, *k) == heard);
        let audio = same.map(|k| k as i64).or(wanted.effective_audio_track_index);
        p.hold();
        p.order(Order::Version(file.to_owned(), p.at(), audio));
        cx.notify();
    }

    /// A click on the film. The second one of a double click takes the first one back.
    pub(super) fn click_picture(&mut self, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        if count == 2 {
            if std::mem::take(&mut p.clicked) {
                self.toggle_play(window, cx);
            }
            return self.toggle_full(window, cx);
        }
        let closed = std::mem::take(&mut p.keys) | p.menu.take().is_some();
        p.clicked = !closed;
        if closed {
            return cx.notify();
        }
        self.toggle_play(window, cx);
    }

    pub(super) fn toggle_full(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.playing {
            p.full = !window.is_fullscreen();
        }
        window.toggle_fullscreen();
        cx.notify();
    }

    pub(super) fn show_scenes(&mut self, on: bool, cx: &mut Context<Self>) {
        let on = on && self.state.strip.count > 0 && !self.state.strip.people;
        if self.state.view == View::Play && self.state.scenes != on {
            (self.state.scenes, self.state.hot_card) = (on, None);
            self.page.strip |= on;
            if let Some(p) = &mut self.playing {
                (p.menu, p.keys) = (None, false);
                p.line.leave();
            }
            self.changed(cx);
        }
    }

    pub(super) fn choose_audio(&mut self, k: usize, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        if p.audio == Some(k) {
            return;
        }
        if p.converted() {
            p.hold();
            p.audio = Some(k);
            p.order(Order::Again(Again::Tracks(p.selection()), p.at()));
        } else {
            p.audio = Some(k);
            if let Some(id) = p.tracks_of(TrackKind::Audio).nth(k).map(|t| t.id) {
                p.tell(|p| p.select_audio(Some(id)));
            }
            p.order(Order::Chose(p.selection()));
        }
        let language = p.version().and_then(|v| v.audio_tracks.get(k)).and_then(|t| t.language.clone());
        p.order(Order::PreferAudio(AudioPreferenceUpdate { audio_track_index: k as i64, audio_language: language }));
        cx.notify();
    }

    pub(super) fn choose_subtitle(&mut self, wanted: Subtitle, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        let find = |s: &Subtitle| match s {
            Subtitle::Silo(id) => p.inventory().iter().find(|t| &t.track_id == id),
            _ => None,
        };
        // What the server drew in the picture only leaves with another stream.
        let burned = p.converted() && find(&p.subtitle).is_some_and(|t| t.delivery == "burn_in_only");
        let chosen = find(&wanted);
        p.order(Order::PreferSubtitle(habit(chosen)));
        if burned {
            p.hold();
        }
        p.subtitle = wanted;
        if burned {
            p.order(Order::Again(Again::Tracks(p.selection()), p.at()));
        } else {
            p.order(Order::Chose(p.selection()));
            self.apply_subtitle();
        }
        cx.notify();
    }

    /// Subtitles that are not in the file, in the language of the profile or of the app.
    pub(super) fn search_subtitles(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        let habit = p.detail.as_ref().and_then(|d| d.effective_subtitle_language.clone()).filter(|l| !l.is_empty());
        p.search = Search::Asked;
        p.order(Order::Search(habit.unwrap_or_else(|| tr("fr", "en").to_owned())));
        cx.notify();
    }

    pub(super) fn take_subtitles(&mut self, k: usize, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        let Search::Found(found) = &mut p.search else { return };
        if k < found.len() {
            let wanted = found.swap_remove(k);
            p.search = Search::Taken(p.inventory().iter().map(|t| t.track_id.clone()).collect());
            p.order(Order::Keep(Box::new(wanted)));
        }
        cx.notify();
    }

    /// The way back from the film. The one of a room goes on in the corner: leaving is a choice of its own.
    pub(super) fn leave_film(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.playing.as_ref().is_some_and(|p| p.shared) {
            true => self.shrink_film(window, cx),
            false => self.quit_film(window, cx),
        }
    }

    /// The film is over for this window, and for the room when it is its host who says so.
    pub(super) fn quit_film(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.playing.as_ref().is_some_and(|p| p.shared) {
            self.stop_company(window, cx);
        }
        self.close_film(window, cx);
    }

    /// Back to the page of the title. A room goes on without this window, which may come back: that is all a failure
    /// of this PC may do. The last picture stays while the still comes back.
    pub(super) fn close_film(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_over_film();
        if !self.small_channel() {
            self.drop_small(window, cx);
        }
        let Some(mut p) = self.playing.take() else { return };
        let mini = std::mem::take(&mut self.state.mini);
        self.leaving = p.picture().filter(|_| !mini).map(|(picture, _)| (picture, Instant::now()));
        let kept = match p.here() {
            Place { worth: Worth::Here, position, .. } => Some(position),
            Place { worth: Worth::Only(at), .. } => Some(at),
            _ => None,
        };
        // Started again and left at once, it is still where it was before.
        let slip = |at: &f64| p.again && !library::db::begun(*at, p.place.duration);
        if let Some(at) = kept.filter(|at| p.shown.is_some() && !slip(at)) {
            let share = at / p.place.duration.max(1.);
            let over = share >= OVER;
            // Only looked at, it starts again from its beginning.
            let none = over || !library::db::begun(at, p.place.duration);
            self.left = Some((p.what.id.clone(), if none { 0. } else { at }));
            // The button says so at once: the database is read again a little later.
            let film = self.library.find(&p.key).and_then(|k| self.library.titles.get_mut(k));
            if let Some(film) = film.filter(|t| !t.is_series()) {
                film.progress = if none { 0. } else { share as f32 };
                film.seen |= over;
            }
        }
        if p.full && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.preview.keep_engine(p.engine.take());
        drop(p);
        crate::heap::give_back_soon(cx);
        self.flight = None;
        self.tell_desktop();
        if !mini {
            self.state.view = View::Title;
            self.page.strip = false;
            (self.state.scenes, self.state.hot_card) = (false, None);
            self.motion.tune_picture(Tune::PICTURE);
            window.focus(&self.focus, cx);
        }
        // The server ended the session while the film was playing from what was already there.
        if let Some(step) = self.hello.ended {
            self.greet(step, window, cx);
        }
        self.changed(cx);
    }

    // ---- the end -------------------------------------------------------------------------

    /// Once: going back to an intro means it is wanted.
    fn skip_intro(&mut self, cx: &mut Context<Self>) {
        let wanted = self.settings.skip_intros && self.state.view == View::Play;
        let Some(p) = self.playing.as_mut().filter(|p| wanted && !p.shared && !p.skipped && p.seeking.is_none()) else {
            return;
        };
        if let Some(end) = p.intro().filter(|_| p.line.held().is_none()) {
            p.skipped = true;
            self.seek(end, cx);
        }
    }

    fn look_for_end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.playing else { return };
        let there = p.credits().is_some_and(|at| p.place.position >= at);
        if there
            && !p.stay
            && !p.shared
            && p.seeking.is_none()
            && p.line.held().is_none()
            && self.state.view == View::Play
        {
            self.finish(window, cx);
        }
    }

    /// Presents what follows. A film that has nothing after it goes on to its last image.
    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ended = self.playing.as_ref().is_some_and(|p| p.ended);
        if self.playing.as_ref().is_some_and(|p| p.shared) {
            // The room says what comes after, once everyone is there.
            return;
        }
        if self.state.mini {
            // Nothing takes the place of what is being looked at: the next episode comes in the corner too.
            if ended {
                self.go_on_in_corner(window, cx);
            }
            return;
        }
        if self.playing.as_ref().is_some_and(|p| p.sleep == Some(Sleep::End)) {
            // To its last image, and nothing after it.
            if ended {
                self.quit_film(window, cx);
            }
            return;
        }
        self.next = self.what_next();
        if self.next.is_none() || ended && self.playing.as_ref().is_some_and(|p| p.stay) {
            if ended {
                self.quit_film(window, cx);
            }
            return;
        }
        if self.state.view == View::End {
            return;
        }
        self.state.view = View::End;
        self.state.scenes = false;
        if let Some(p) = &mut self.playing {
            (p.menu, p.keys) = (None, false);
        }
        self.changed(cx);
    }

    fn go_on_in_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        let wanted = self.settings.next.is_some() && !p.stay && p.sleep != Some(Sleep::End);
        let mut after = std::mem::take(&mut p.after);
        let Some(next) = after.pop_front().filter(|_| wanted) else { return self.quit_film(window, cx) };
        self.begin(next, None, None, true, window, cx);
        if let Some(p) = &mut self.playing {
            p.after = after;
        }
    }

    /// The episodes after the one that plays, while the page of their series is at hand.
    pub(super) fn episodes_after(&self) -> VecDeque<What> {
        let title = self.library.titles.get(self.state.current).filter(|t| t.is_series() && self.plays_here());
        let sheet = Some(&self.page.sheet).filter(|s| title.is_some_and(|t| t.id == s.id));
        let at = sheet.zip(self.playing.as_ref()).and_then(|(s, p)| s.episodes.iter().position(|e| e.id == p.what.id));
        let Some(((title, sheet), at)) = title.zip(sheet).zip(at) else { return VecDeque::new() };
        let bonus = sheet.episodes[at].season == 0;
        let after = sheet.episodes[at + 1..].iter().filter(|e| e.season > 0 || bonus);
        after.map(|e| self.episode_of(title, e)).collect()
    }

    /// Left during its credits, a film was seen to its end.
    fn close_over_film(&mut self) {
        if self.state.view == View::End
            && let Some(p) = &mut self.playing
        {
            (p.seeking, p.place.position) = (None, p.place.duration);
        }
    }

    fn what_next(&self) -> Option<Next> {
        let playing = self.playing.as_ref()?;
        let current = self.state.current;
        let title = self.library.titles.get(current).filter(|_| self.plays_here())?;
        if title.is_series() {
            let sheet = Some(&self.page.sheet).filter(|s| s.id == title.id)?;
            let at = sheet.episodes.iter().position(|e| e.id == playing.what.id)?;
            let next = sheet.episodes.get(at + 1).filter(|e| e.season > 0 || sheet.episodes[at].season == 0)?;
            let what = self.episode_of(title, next);
            return Some(Next {
                title: current,
                name: next.name.clone(),
                text: heading(&what),
                what: Some(what),
                wait: self.settings.next,
            });
        }
        let row = &self.state.row;
        let after = row.iter().position(|&t| t == current).map_or(0, |k| k + 1);
        let follows = |k: &&usize| **k != current && self.library.titles.get(**k).is_some_and(|t| self.playable(t));
        let next = *row[after..].iter().find(follows)?;
        let title = &self.library.titles[next];
        Some(Next {
            title: next,
            name: title.title.clone(),
            text: title.overview.clone(),
            what: self.what(next),
            wait: None,
        })
    }

    pub(super) fn play_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.go_on(true, window, cx);
    }

    /// Plays what follows, for the room too when it was `asked`.
    fn go_on(&mut self, asked: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = self.next.take() else { return };
        if next.title != self.state.current {
            self.state.current = next.title;
            if let Some(k) = self.state.row.iter().position(|&t| t == next.title) {
                self.state.focus = k;
            }
            (self.state.season, self.state.tx) = (None, 0.);
            self.side = 1.;
            self.read_sheet(cx);
        }
        match next.what {
            Some(what) if asked => self.play(what, None, window, cx),
            Some(what) => self.play_alone(what, None, window, cx),
            None => {
                self.quit_film(window, cx);
                self.page.play = true;
            }
        }
    }

    /// The film again, to its last image.
    pub(super) fn see_the_end(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playing else { return };
        p.stay = true;
        let back = p.ended.then(|| p.credits().unwrap_or(p.place.duration - 60.));
        self.state.view = View::Play;
        self.last_input = Instant::now();
        if let Some(at) = back {
            self.seek(at, cx);
        }
        self.changed(cx);
    }

    // ---- motion --------------------------------------------------------------------------

    /// A card of the strip leaves it and becomes the picture.
    pub(super) fn fly(&mut self, k: usize) {
        let Some(y) = self.motion.card_y(k) else { return };
        let from = Box2 { x: self.motion.card_x(k), y, w: layout::CARD_W, h: layout::CARD_H, r: 12. };
        let art = match self.tab() {
            Some(Tab::Scenes) => self.page.sheet.scenes.get(k).map(|s| s.image.clone()),
            _ => self.episodes().nth(k).and_then(|e| e.image.clone()),
        };
        self.flight = art.map(|art| Flight::new(art, from, self.full_picture()));
    }

    /// Advances what only exists during a film. Returns whether something still moves.
    pub(super) fn step_film(&mut self, reduced: bool, cx: &mut Context<Self>) -> bool {
        let mut moving = false;
        let ready = self.playing.as_ref().is_none_or(|p| p.shown.is_some());
        if let Some(flight) = &mut self.flight {
            let now = ui::anim::now(cx);
            let dt = flight.last.map_or(0., |last| (now - last).as_secs_f32()).min(ui::anim::MAX_STEP);
            flight.last = Some(now);
            flight.at.iter_mut().for_each(|s| _ = s.step(dt, reduced));
            if ready && flight.born.elapsed() > FLIGHT {
                flight.landing.get_or_insert(now);
            }
            moving = true;
            if flight.landing.is_some_and(|since| since.elapsed() > LAND) {
                self.flight = None;
            }
        }
        if let Some((_, since)) = &mut self.leaving {
            // The film that starts takes the place of its preview: nothing shows between the two.
            if !ready {
                *since = Instant::now();
            } else if since.elapsed() > FADE {
                self.leaving = None;
            }
        }
        moving |= self.leaving.is_some() && ready;
        let (idle, view, scenes) = (self.last_input.elapsed() > CALM, self.state.view, self.state.scenes);
        let Some(p) = &mut self.playing else { return moving };
        if p.launched.is_some_and(|since| since.elapsed() > LAUNCH) {
            p.launched = None;
            self.motion.tune_picture(Tune::PICTURE);
        }
        let busy = p.menu.is_some() || p.keys || p.line.busy();
        let show = view == View::Play && !scenes && !(idle && p.on && !busy);
        if !show && p.controls.goal > 0. && view == View::Play && !scenes {
            cx.hide_cursor_until_mouse_moves();
        }
        let changed = (p.controls.goal > 0.) != show;
        p.controls.goal = if show { 1. } else { 0. };
        if p.flash.as_ref().is_some_and(|f| f.since.elapsed() > FLASH + FADE) {
            p.flash = None;
        }
        let now = ui::anim::now(cx);
        let dt = p.last.map_or(0., |last| (now - last).as_secs_f32()).min(ui::anim::MAX_STEP);
        let stepping = p.controls.step(dt, reduced);
        p.last = stepping.then_some(now);
        let fading = p.shown.is_some_and(|since| since.elapsed() < FADE);
        let moving = moving | stepping | p.line.step(now, reduced) | fading | p.launched.is_some();
        let moving = moving | !p.born.done(1900) | p.flash.is_some();
        if changed {
            // The subtitles make room for the controls.
            self.dress_film();
        }
        moving
    }
}

/// `The White Lotus, saison 1, épisode 4`.
pub(super) fn heading(what: &What) -> String {
    match what.episode {
        None => what.title.clone(),
        Some((0, number)) => format!("{}, {} {number}", what.title, tr("bonus", "special")),
        Some((season, number)) => {
            format!("{}, {} {season}, {} {number}", what.title, tr("saison", "season"), tr("épisode", "episode"))
        }
    }
}

/// The name of a chapter, or its number when the film does not name it.
pub(super) fn chapter_name(name: &str, k: usize) -> String {
    match name.trim() {
        "" => format!("{} {}", tr("Chapitre", "Chapter"), k + 1),
        name => name.to_owned(),
    }
}

/// What the name of a subtitle file says, `1.fre.forced.srt` once the name of the film is taken off: mpv takes all of it
/// for a title, and finds the language only when it comes last.
fn read_name(track: &mut Track) {
    let Some(name) = track.title.take() else { return };
    let words: Vec<String> = name.split('.').map(str::to_lowercase).collect();
    // The last one says how the file is written.
    let words = &words[..words.len().saturating_sub(1)];
    let says = |word: &str| words.iter().any(|w| w == word);
    track.forced |= says("forced");
    let code = |w: &&String| (2..=3).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_lowercase());
    let code = words.iter().filter(|w| !matches!(w.as_str(), "sdh" | "cc" | "hi" | "und")).rfind(code);
    if track.lang.is_none() {
        track.lang = code.cloned();
    }
    if says("sdh") || says("cc") {
        track.title = Some(tr("malentendants", "SDH").to_owned());
    }
}

/// The same subtitles in another file of the film.
fn same_subtitle(wanted: &SubtitleInventoryItemV3, tracks: &[SubtitleInventoryItemV3]) -> Option<String> {
    let spoken = |t: &SubtitleInventoryItemV3| t.language.as_deref().map(language);
    let same = |t: &&SubtitleInventoryItemV3| !t.unplayable && spoken(t) == spoken(wanted) && t.forced == wanted.forced;
    let near = |t: &&SubtitleInventoryItemV3| t.hearing_impaired == wanted.hearing_impaired;
    let exact = tracks.iter().filter(same).filter(near).find(|t| t.label == wanted.label);
    let found = exact.or_else(|| tracks.iter().filter(same).find(near)).or_else(|| tracks.iter().find(same))?;
    Some(found.track_id.clone())
}

fn refused(refusal: &Refusal, local: bool) -> &'static str {
    let reason = match refusal {
        Refusal::Offline => return tr("Silo ne répond pas.", "Silo does not answer."),
        Refusal::Other if local => return tr("Ce fichier ne se lit pas.", "This file cannot be played."),
        Refusal::Other => return tr("La lecture ne démarre pas.", "Playback does not start."),
        Refusal::Server(reason) => reason.as_str(),
    };
    if reason.starts_with("source_") {
        tr("Silo ne trouve plus ce fichier.", "Silo cannot find this file any more.")
    } else if reason.ends_with("_unsupported") || reason.contains("transcod") || reason.contains("version") {
        tr("Ni ce PC ni Silo ne savent lire ce fichier.", "Neither this PC nor Silo can play this file.")
    } else {
        tr("Silo refuse la lecture.", "Silo refuses to play it.")
    }
}

/// What the server has to remember for the next episodes. None: no subtitles.
fn habit(chosen: Option<&SubtitleInventoryItemV3>) -> SubtitlePreferenceUpdate {
    SubtitlePreferenceUpdate {
        subtitle_track_index: chosen.map_or(-1, |t| t.combined_index),
        subtitle_language: chosen.and_then(|t| t.language.clone()),
        subtitle_mode: Some(if chosen.is_some() { "always" } else { "off" }.into()),
        track_signature: chosen.map(Into::into),
    }
}

/// The subtitles to start with, from the habits the server keeps for this profile.
fn first_subtitle(detail: &WatchDetail, audio: Option<usize>, tracks: &[SubtitleInventoryItemV3]) -> Option<String> {
    // Who never told the server what they read reads the language of the app.
    let habit = detail.effective_subtitle_language.as_deref().filter(|l| !l.is_empty());
    let wanted = Some(language(habit.unwrap_or(tr("fr", "en"))));
    let heard = detail.versions.first().and_then(|v| v.audio_tracks.get(audio?)).and_then(|t| t.language.as_deref());
    let heard = heard.map(language);
    let spoken = |t: &&SubtitleInventoryItemV3| t.language.as_deref().map(language);
    let playable = || tracks.iter().filter(|t| !t.unplayable);
    let forced = |of: &Option<String>| playable().find(|t| t.forced && spoken(t) == *of && of.is_some());
    let found = match detail.effective_subtitle_mode.as_deref().unwrap_or("auto") {
        "off" => None,
        "always" => {
            let same = detail.effective_subtitle_track_signature.as_ref().and_then(|s| {
                let of = s.language.as_deref().map(language);
                playable().find(|t| {
                    spoken(t) == of
                        && t.label == s.label
                        && t.forced == s.forced
                        && t.hearing_impaired == s.hearing_impaired
                })
            });
            let whole = || playable().filter(|t| spoken(t) == wanted && !t.forced && wanted.is_some());
            same.or_else(|| whole().find(|t| !t.hearing_impaired)).or_else(|| whole().next())
        }
        "forced_only" => forced(&heard),
        _ if wanted.is_some() && heard.is_some() && wanted != heard => {
            let whole = || playable().filter(|t| spoken(t) == wanted && !t.forced);
            whole().find(|t| !t.hearing_impaired).or_else(|| whole().next())
        }
        _ => forced(&heard),
    };
    found.map(|t| t.track_id.clone())
}

/// How a film plays when there is no mpv to play it.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pretence {
    Plays,
    /// No data comes.
    Dry,
}

/// A film without mpv, for the machines that have no graphics card: what the user does ends in the orders it returns,
/// and what the server says is told by hand.
#[cfg(test)]
impl Screen {
    pub(super) fn pretend(&mut self, what: What, cx: &mut Context<Self>) -> mpsc::UnboundedReceiver<Order> {
        let (orders, asked) = mpsc::unbounded_channel();
        let mut playing = Playing::new(what);
        (playing.orders, playing.loaded, playing.shown) = (Some(orders), true, Some(Instant::now()));
        playing.key = self.library.titles[self.state.current].id.clone();
        self.playing = Some(playing);
        self.state.view = View::Play;
        self.last_input = Instant::now();
        self.changed(cx);
        asked
    }

    /// What mpv would say by now of a film that plays without it.
    pub(super) fn play_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.playing.as_ref().filter(|p| p.load.is_some()) else { return };
        if self.pretends != Some(Pretence::Plays) || p.gone || p.ended {
            return;
        }
        let offset = p.load.as_ref().map_or(0., |l| l.offset);
        let went = p.placed.elapsed().as_secs_f64() * p.rate;
        let (loaded, seeking, on, held) = (p.loaded, p.seeking, p.on, p.held.is_some());
        let at = seeking.unwrap_or(p.place.position + if on { went } else { 0. });
        if !loaded {
            self.player_said(PlayerEvent::Loaded, window, cx);
        }
        let Some(p) = self.playing.as_mut().filter(|_| !held) else { return };
        p.shown.get_or_insert(Instant::now());
        if at >= p.place.duration - 0.05 {
            (p.place.position, p.seeking) = (p.place.duration, None);
            return self.player_said(PlayerEvent::Ended(EndReason::Eof), window, cx);
        }
        if on || seeking.is_some() {
            self.player_said(PlayerEvent::Position(at - offset), window, cx);
        }
        if seeking.is_some() {
            self.player_said(PlayerEvent::Restarted, window, cx);
        }
    }

    pub(super) fn answer(&mut self, told: Told, window: &mut Window, cx: &mut Context<Self>) {
        self.told(told, window, cx);
        // mpv would open it at once.
        if let Some(p) = &mut self.playing {
            p.loaded = p.load.is_some();
        }
    }

    pub(super) fn second(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tick(window, cx);
    }

    pub(super) fn waits(&self) -> bool {
        self.playing.as_ref().is_some_and(|p| p.held.is_some())
    }

    /// The last image was shown.
    pub(super) fn film_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.playing {
            (p.ended, p.place.position) = (true, p.place.duration);
        }
        self.finish(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detail(mode: &str, wanted: &str, heard: &str) -> WatchDetail {
        let version = serde_json::json!({
            "file_id": "1", "resolution": "1080p", "duration_seconds": 100.,
            "audio_tracks": [{ "language": heard }],
        });
        serde_json::from_value(serde_json::json!({
            "content_id": "a", "versions": [version],
            "effective_subtitle_language": wanted, "effective_subtitle_mode": mode,
        }))
        .unwrap()
    }

    fn track(id: &str, language: &str, forced: bool, impaired: bool) -> SubtitleInventoryItemV3 {
        serde_json::from_value(serde_json::json!({
            "track_id": id, "combined_index": 0, "source": "embedded", "delivery": "sidecar",
            "language": language, "forced": forced, "default": false, "hearing_impaired": impaired,
        }))
        .unwrap()
    }

    #[test]
    fn the_name_of_a_subtitle_file_is_read() {
        crate::i18n::set_french(true);
        let read = |name: &str, lang: Option<&str>| {
            let mut track = Track {
                id: 1,
                stream: None,
                kind: TrackKind::Subtitle,
                title: Some(name.into()),
                lang: lang.map(Into::into),
                codec: None,
                channels: None,
                default: false,
                forced: false,
                external: true,
                selected: false,
                dolby_vision_profile: None,
            };
            read_name(&mut track);
            (track.lang.unwrap_or_default(), track.forced, track.title.is_some())
        };
        assert_eq!(read("1.fre.forced.srt", None), ("fre".into(), true, false));
        assert_eq!(read("2.eng.sdh.srt", Some("eng")), ("eng".into(), false, true));
        assert_eq!(read("fr.srt", Some("fr")), ("fr".into(), false, false));
        assert_eq!(read("srt", None), (String::new(), false, false));
    }

    #[test]
    fn only_what_is_watched_is_worth_keeping() {
        let what = What { id: "a".into(), file: None, title: "A".into(), episode: None, minutes: 60. };
        let mut p = Playing::new(what);
        (p.shared, p.guided, p.place.duration) = (true, true, 3600.);
        let watch = |p: &mut Playing, from: f64, seconds: u32| {
            p.advance(from);
            (1..=seconds * 4).for_each(|k| p.advance(from + f64::from(k) / 4.));
        };
        watch(&mut p, 3420., 9);
        assert_eq!(p.here().worth, Worth::Nothing, "crossed");
        watch(&mut p, 600., 11);
        assert_eq!(p.here().worth, Worth::Only(611.), "watched");
        // Where the others are asked to go is not where the film is, nor is where it is being taken.
        p.wanted = Some(3420.);
        assert_eq!((p.position(), p.here().position), (3420., 611.));
        (p.wanted, p.seeking) = (None, Some(3420.));
        watch(&mut p, 3420., 30);
        assert_eq!(p.here().worth, Worth::Only(611.), "it is still loading");
        p.seeking = None;
        watch(&mut p, 3421., 5);
        assert_eq!(p.here().worth, Worth::Only(611.));
        // Alone again, it is ours as soon as it was watched a little.
        p.shared = false;
        assert_eq!(p.here().worth, Worth::Only(611.));
        watch(&mut p, 3426., 6);
        assert_eq!(p.here().worth, Worth::Here);
    }

    #[test]
    fn subtitles_follow_the_habits_of_the_profile() {
        let tracks = [
            track("sdh", "fre", false, true),
            track("fr", "fr", false, false),
            track("forced", "fra", true, false),
            track("en", "eng", false, false),
        ];
        let first = |mode, wanted, heard| first_subtitle(&detail(mode, wanted, heard), Some(0), &tracks);
        assert_eq!(first("auto", "fr", "eng").as_deref(), Some("fr"), "a film in another language");
        assert_eq!(first("auto", "fr", "fre").as_deref(), Some("forced"), "only what is not in French");
        assert_eq!(first("always", "en", "eng").as_deref(), Some("en"));
        assert_eq!(first("off", "fr", "eng"), None);
        assert_eq!(first("forced_only", "", "jpn"), None);
    }

    #[test]
    fn the_next_episode_starts_with_the_same_subtitles() {
        let named = |id, label: &str, forced, impaired| SubtitleInventoryItemV3 {
            label: Some(label.into()),
            ..track(id, "eng", forced, impaired)
        };
        let tracks = [
            named("en", "English", false, false),
            named("sdh", "English (SDH)", false, true),
            named("forced", "Forced", true, false),
        ];
        // As the server gives back what it was sent.
        let next = |chosen: Option<&SubtitleInventoryItemV3>, tracks: &[SubtitleInventoryItemV3]| {
            let sent = serde_json::to_value(habit(chosen)).unwrap();
            let mut detail = detail(sent["subtitle_mode"].as_str().unwrap(), "eng", "eng");
            detail.effective_subtitle_track_signature =
                sent.get("track_signature").map(|s| serde_json::from_value(s.clone()).unwrap());
            first_subtitle(&detail, Some(0), tracks)
        };
        for track in &tracks {
            assert_eq!(next(Some(track), &tracks).as_ref(), Some(&track.track_id));
        }
        assert_eq!(next(Some(&tracks[1]), &tracks[..1]).as_deref(), Some("en"), "an episode without that track");
        assert_eq!(next(None, &tracks), None);
        assert!(serde_json::to_value(habit(None)).unwrap().get("track_signature").is_none());
    }
}
