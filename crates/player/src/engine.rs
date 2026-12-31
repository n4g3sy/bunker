//! mpv core creation and the event thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use flume::Sender;
use libmpv2::events::{Event, PropertyData, mpv_event_id};
use libmpv2::{Error, Format, Mpv, mpv_end_file_reason, mpv_error};

use crate::config::{Backend, PlayerConfig};
use crate::error::Result;
use crate::hdr::HdrKind;
use crate::parse::{dolby_vision_profile, parse_chapters, parse_tracks};
use crate::types::{EndReason, PlayerEvent, Track, VideoParams};

const POLL: f64 = 0.1;
const POSITION_STEP: f64 = 0.2;

// Observation ids.
const TIME_POS: u64 = 1;
const DURATION: u64 = 2;
const PAUSE: u64 = 3;
const VOLUME: u64 = 4;
const SPEED: u64 = 5;
const TRACKS: u64 = 6;
const CHAPTERS: u64 = 7;
const PRIMARIES: u64 = 8;
const GAMMA: u64 = 9;
const COLORMATRIX: u64 = 10;
const DWIDTH: u64 = 11;
const DHEIGHT: u64 = 12;

/// mpv options that close the local-code and local-file avenues (see `create_core`).
const HARDENING: &[(&str, &str)] = &[
    ("config", "no"),
    ("load-scripts", "no"),
    ("load-unsafe-playlists", "no"),
    ("input-ipc-server", ""),
    ("input-terminal", "no"),
    ("terminal", "no"),
    ("sub-auto", "no"),
    ("audio-file-auto", "no"),
];

/// Switches of the Lua scripts of mpv. An mpv built without Lua has neither the scripts nor
/// the options.
const LUA_ONLY: &[(&str, &str)] = &[("ytdl", "no"), ("osc", "no")];

/// Whether mpv answered that it has no option of that name.
fn is_unknown_option(error: &Error) -> bool {
    matches!(error, Error::Raw(code) if *code == mpv_error::OptionNotFound)
}

/// Create and configure an mpv core for `backend`.
pub(crate) fn create_core(cfg: &PlayerConfig, backend: Backend) -> Result<Mpv> {
    let mpv = Mpv::with_initializer(|init| {
        init.set_option("hwdec", cfg.hwdec.mpv_value())?;
        // The URLs come from a server we do not fully trust: no scripts, youtube-dl, config
        // files, terminal/IPC control or sidecar-file autoloading. `extra_options` may override.
        for (name, value) in HARDENING {
            init.set_option(name, *value)?;
        }
        for (name, value) in LUA_ONLY {
            match init.set_option(name, *value) {
                Err(error) if is_unknown_option(&error) => {}
                result => result?,
            }
        }
        init.set_option("keep-open", "no")?;
        // On its own it keeps up to 200 MiB of a film: ten seconds of the heaviest ones are enough.
        init.set_option("demuxer-max-bytes", "96MiB")?;
        init.set_option("demuxer-max-back-bytes", "16MiB")?;
        init.set_option("force-seekable", "no")?;
        match backend {
            Backend::Embedded => {
                init.set_option("vo", "libmpv")?;
                init.set_option("input-default-bindings", "no")?;
            }
            Backend::Headless => {
                init.set_option("vo", "null")?;
                init.set_option("ao", "null")?;
            }
        }
        if cfg.audio_passthrough {
            init.set_option("audio-spdif", "ac3,eac3,dts,dts-hd,truehd")?;
            init.set_option("audio-exclusive", "no")?;
        }
        for (name, value) in &cfg.extra_options {
            init.set_option(name, value.as_str())?;
        }
        Ok(())
    })?;
    Ok(mpv)
}

/// Handle to the running event thread; stops and joins it on drop.
pub(crate) struct EventThread {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl EventThread {
    /// Spawn the thread on a dedicated client handle of `core`.
    pub(crate) fn spawn(core: &Mpv, tx: Sender<PlayerEvent>) -> Result<Self> {
        let client = core.create_client(None)?;
        client.disable_event(mpv_event_id::ClientMessage)?;
        client.observe_property("time-pos", Format::Double, TIME_POS)?;
        client.observe_property("duration", Format::Double, DURATION)?;
        client.observe_property("pause", Format::Flag, PAUSE)?;
        client.observe_property("volume", Format::Double, VOLUME)?;
        client.observe_property("speed", Format::Double, SPEED)?;
        client.observe_property("track-list", Format::String, TRACKS)?;
        client.observe_property("chapter-list", Format::String, CHAPTERS)?;
        client.observe_property("video-params/primaries", Format::String, PRIMARIES)?;
        client.observe_property("video-params/gamma", Format::String, GAMMA)?;
        client.observe_property("video-params/colormatrix", Format::String, COLORMATRIX)?;

        client.observe_property("dwidth", Format::Int64, DWIDTH)?;
        client.observe_property("dheight", Format::Int64, DHEIGHT)?;

        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let handle = std::thread::Builder::new().name("player-events".into()).spawn(move || run(client, tx, flag))?;
        Ok(Self { stop, handle: Some(handle) })
    }
}

impl Drop for EventThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take()
            && handle.join().is_err()
        {
            tracing::error!("player event thread panicked");
        }
    }
}

#[derive(Default)]
struct State {
    last_position: Option<f64>,
    tracks: Vec<Track>,
    params: VideoParams,
    size: (i64, i64),
}

impl State {
    /// Recompute the HDR kind; returns the params if they changed.
    fn refresh_params(&mut self) -> Option<VideoParams> {
        let hdr = HdrKind::from_params(&self.params, dolby_vision_profile(&self.tracks));
        if hdr == self.params.hdr {
            return None;
        }
        self.params.hdr = hdr;
        Some(self.params.clone())
    }
}

fn run(client: Mpv, tx: Sender<PlayerEvent>, stop: Arc<AtomicBool>) {
    let mut state = State::default();
    let send = |ev: PlayerEvent| tx.send(ev).is_ok();
    while !stop.load(Ordering::Acquire) {
        let outgoing = match client.wait_event(POLL) {
            None => continue,
            Some(Ok(Event::Shutdown)) => {
                let _ = send(PlayerEvent::Shutdown);
                return;
            }
            // The size is not said again when two files in a row have the same.
            Some(Ok(Event::VideoReconfig)) => {
                let read = |name: &str| client.get_property::<i64>(name).unwrap_or(0);
                let size = (read("dwidth"), read("dheight"));
                let new = size != state.size;
                match (u32::try_from(size.0), u32::try_from(size.1)) {
                    (Ok(w), Ok(h)) if w > 0 && h > 0 && new => {
                        state.size = size;
                        vec![PlayerEvent::VideoSize(w, h)]
                    }
                    _ => Vec::new(),
                }
            }
            Some(Ok(ev)) => translate(ev, &mut state),
            Some(Err(err)) => {
                tracing::warn!(%err, "mpv event error");
                // The binding does not say which event failed: with nothing left to play, it was the end of the file.
                if client.get_property("idle-active").unwrap_or(false) {
                    state.size = (0, 0);
                    let played = state.last_position.take().is_some();
                    // Without a sound card the film plays silent, and mpv gives that as the reason of its end.
                    if played && matches!(err, Error::Raw(mpv_error::AoInitFailed)) {
                        vec![PlayerEvent::Ended(EndReason::Eof)]
                    } else {
                        vec![PlayerEvent::Failed(err.to_string())]
                    }
                } else {
                    vec![PlayerEvent::Error(err.to_string())]
                }
            }
        };
        for ev in outgoing {
            if !send(ev) {
                return;
            }
        }
    }
}

fn string_of(change: &PropertyData<'_>) -> Option<String> {
    match change {
        PropertyData::Str(s) | PropertyData::OsdStr(s) => Some((*s).to_owned()),
        _ => None,
    }
}

fn translate(ev: Event<'_>, state: &mut State) -> Vec<PlayerEvent> {
    match ev {
        Event::FileLoaded => vec![PlayerEvent::Loaded],
        Event::PlaybackRestart => vec![PlayerEvent::Restarted],
        Event::QueueOverflow => vec![PlayerEvent::Error("mpv event queue overflow".into())],
        Event::EndFile(reason) => {
            (state.last_position, state.size) = (None, (0, 0));
            let reason = match reason {
                r if r == mpv_end_file_reason::Eof => EndReason::Eof,
                r if r == mpv_end_file_reason::Stop => EndReason::Stop,
                r if r == mpv_end_file_reason::Quit => EndReason::Quit,
                r if r == mpv_end_file_reason::Redirect => EndReason::Redirect,
                _ => EndReason::Other,
            };
            vec![PlayerEvent::Ended(reason)]
        }
        Event::PropertyChange { change, reply_userdata, .. } => property(reply_userdata, &change, state),
        _ => Vec::new(),
    }
}

fn property(id: u64, change: &PropertyData<'_>, state: &mut State) -> Vec<PlayerEvent> {
    match (id, change) {
        (TIME_POS, PropertyData::Double(t)) => {
            let report = state.last_position.is_none_or(|last| *t < last || *t - last >= POSITION_STEP);
            if report {
                state.last_position = Some(*t);
                vec![PlayerEvent::Position(*t)]
            } else {
                Vec::new()
            }
        }
        (DURATION, PropertyData::Double(d)) => vec![PlayerEvent::Duration(*d)],
        (PAUSE, PropertyData::Flag(p)) => vec![PlayerEvent::Paused(*p)],
        (VOLUME, PropertyData::Double(v)) => vec![PlayerEvent::Volume(*v)],
        (SPEED, PropertyData::Double(s)) => vec![PlayerEvent::Speed(*s)],
        (DWIDTH | DHEIGHT, PropertyData::Int64(v)) => {
            let before = state.size;
            *(if id == DWIDTH { &mut state.size.0 } else { &mut state.size.1 }) = *v;
            match (u32::try_from(state.size.0), u32::try_from(state.size.1)) {
                (Ok(w), Ok(h)) if w > 0 && h > 0 && state.size != before => vec![PlayerEvent::VideoSize(w, h)],
                _ => Vec::new(),
            }
        }
        (TRACKS, change) => {
            let Some(json) = string_of(change) else {
                state.tracks.clear();
                return vec![PlayerEvent::Tracks(Vec::new())];
            };
            match parse_tracks(&json) {
                Ok(tracks) => {
                    state.tracks = tracks.clone();
                    let mut out = vec![PlayerEvent::Tracks(tracks)];
                    out.extend(state.refresh_params().map(PlayerEvent::VideoParams));
                    out
                }
                Err(err) => vec![PlayerEvent::Error(format!("track-list: {err}"))],
            }
        }
        (CHAPTERS, change) => match string_of(change) {
            None => vec![PlayerEvent::Chapters(Vec::new())],
            Some(json) => match parse_chapters(&json) {
                Ok(chapters) => vec![PlayerEvent::Chapters(chapters)],
                Err(err) => vec![PlayerEvent::Error(format!("chapter-list: {err}"))],
            },
        },
        (PRIMARIES | GAMMA | COLORMATRIX, change) => {
            let value = string_of(change);
            let slot = match id {
                PRIMARIES => &mut state.params.primaries,
                GAMMA => &mut state.params.gamma,
                _ => &mut state.params.colormatrix,
            };
            if *slot == value {
                return Vec::new();
            }
            *slot = value;
            state.params.hdr = HdrKind::from_params(&state.params, dolby_vision_profile(&state.tracks));
            vec![PlayerEvent::VideoParams(state.params.clone())]
        }
        _ => Vec::new(),
    }
}
