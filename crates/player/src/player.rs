//! The [`Player`] handle: typed commands over an mpv core plus its event thread.

use std::sync::Arc;

use flume::Receiver;
use libmpv2::Mpv;

use crate::config::{Backend, PlayerConfig};
use crate::engine::{EventThread, create_core};
use crate::error::{PlayerError, Result};
use crate::hdr::HdrKind;
use crate::header::{check_media_url, encode_header_fields};
use crate::options;
use crate::parse::{parse_chapters, parse_devices, parse_tracks};
use crate::types::{AudioDevice, Beside, Chapter, LoadRequest, PlayerEvent, PlayerStats, SeekTo, Track, VideoParams};

/// Handle to one mpv core running on its own event thread.
///
/// Commands may be called from any thread. Events arrive on the [`Receiver`] returned by
/// [`Player::new`].
pub struct Player {
    cfg: PlayerConfig,
    pub(crate) backend: Backend,
    pub(crate) core: Arc<Mpv>,
    // Declared after `core` is irrelevant: the thread owns its own client handle.
    _events: EventThread,
}

/// Keeps images of a player, for as long as it lives.
pub struct Camera(std::sync::Weak<Mpv>);

impl Camera {
    /// Writes the image on screen, without subtitles. The kind of file follows its name.
    pub fn keep(&self, file: &std::path::Path) -> Result<()> {
        let gone = || PlayerError::InvalidArgument("the player is closed".into());
        let path = file.to_str().ok_or_else(|| PlayerError::InvalidArgument("the path is not text".into()))?;
        let core = self.0.upgrade().ok_or_else(gone)?;
        Ok(core.command("screenshot-to-file", &[path, "video"])?)
    }
}

impl Player {
    /// Create a player for `backend` and the receiving end of its event stream.
    ///
    /// mpv requires `LC_NUMERIC=C`; GTK apps must reset it after `gtk::init` (see README).
    pub fn new(cfg: PlayerConfig, backend: Backend) -> Result<(Self, Receiver<PlayerEvent>)> {
        let (tx, rx) = flume::unbounded();
        let core = Arc::new(create_core(&cfg, backend)?);
        let events = EventThread::spawn(&core, tx)?;
        Ok((Self { cfg, backend, core, _events: events }, rx))
    }

    /// Current backend.
    pub fn backend(&self) -> Backend {
        self.backend
    }

    /// Configuration this player was created with.
    pub fn config(&self) -> &PlayerConfig {
        &self.cfg
    }

    // ---- loading -------------------------------------------------------------------------

    /// Load `req`, replacing whatever is playing.
    pub fn load(&self, req: &LoadRequest) -> Result<()> {
        if req.url.is_empty() {
            return Err(PlayerError::InvalidArgument("empty url".into()));
        }
        let generated = self.cfg.allow_generated_sources;
        check_media_url(&req.url, generated)?;
        if let Some(start) = req.start {
            check_finite(start, "start")?;
        }
        let headers = encode_header_fields(&req.headers)?;
        self.core.command("set", &["http-header-fields", &headers])?;

        let mut opts: Vec<String> = Vec::new();
        if let Some(start) = req.start.filter(|s| *s > 0.0) {
            opts.push(format!("start={start}"));
            // mpv may open HLS one segment of 2 s late. Nearer to the beginning, the same option makes it later still.
            let path = req.url.split('?').next().unwrap_or_default();
            if start >= 2.0 && path.ends_with(".m3u8") {
                opts.push("hr-seek-demuxer-offset=2".into());
            }
        }
        opts.push(format!("pause={}", yes_no(req.paused)));
        if let Some(audio) = req.audio {
            opts.push(format!("aid={audio}"));
        }
        if let Some(sound) = &req.sound {
            check_media_url(sound, generated)?;
            // With its length: it may hold commas.
            opts.push(format!("audio-file=%{}%{sound}", sound.len()));
        }
        if req.silent || req.live {
            let ahead = if req.silent { 32 } else { 64 };
            opts.extend([format!("demuxer-max-bytes={ahead}MiB"), "demuxer-max-back-bytes=1MiB".into()]);
        }
        if req.silent {
            opts.push("aid=no".into());
        }
        if req.without_subtitles {
            opts.push("sid=no".into());
        }
        match req.beside {
            Beside::Nothing => {}
            Beside::Named => opts.push("sub-auto=exact".into()),
            Beside::Folder => opts.push("sub-auto=fuzzy".into()),
        }
        self.core.command("loadfile", &[&req.url, "replace", "-1", &opts.join(",")])?;
        Ok(())
    }

    /// Stop playback and unload the current file.
    pub fn stop(&self) -> Result<()> {
        self.core.command("stop", &[])?;
        Ok(())
    }

    // ---- transport -----------------------------------------------------------------------

    /// Pause or resume.
    pub fn set_paused(&self, paused: bool) -> Result<()> {
        Ok(self.core.set_property("pause", paused)?)
    }

    /// Resume playback.
    pub fn play(&self) -> Result<()> {
        self.set_paused(false)
    }

    /// Pause playback.
    pub fn pause(&self) -> Result<()> {
        self.set_paused(true)
    }

    /// Toggle pause.
    pub fn toggle_pause(&self) -> Result<()> {
        Ok(self.core.command("cycle", &["pause"])?)
    }

    /// Seek (precise).
    pub fn seek(&self, to: SeekTo) -> Result<()> {
        let (secs, mode) = match to {
            // mpv reads a negative time as counted from the end.
            SeekTo::Absolute(s) => (s.max(0.), "absolute+exact"),
            SeekTo::Relative(s) => (s, "relative+exact"),
            SeekTo::Near(s) => (s.max(0.), "absolute+keyframes"),
        };
        check_finite(secs, "seek")?;
        Ok(self.core.command("seek", &[&secs.to_string(), mode])?)
    }

    /// Volume in percent, 0..=200 (mpv refuses values above `volume-max`, 130 unless raised).
    pub fn set_volume(&self, volume: f64) -> Result<()> {
        if !(0.0..=200.0).contains(&volume) {
            return Err(PlayerError::InvalidArgument(format!("volume {volume}")));
        }
        Ok(self.core.set_property("volume", volume)?)
    }

    /// Mute or unmute.
    pub fn set_mute(&self, mute: bool) -> Result<()> {
        Ok(self.core.set_property("mute", mute)?)
    }

    /// Playback speed, 0.25..=8 (the range the player offers; see [`options::ALLOWED`]).
    pub fn set_speed(&self, speed: f64) -> Result<()> {
        check_finite(speed, "speed")?;
        if speed <= 0.0 {
            return Err(PlayerError::InvalidArgument(format!("speed {speed}")));
        }
        let speed: f64 = options::sanitize("speed", &speed.to_string())?.parse().unwrap_or(1.0);
        Ok(self.core.set_property("speed", speed)?)
    }

    /// What keeps the image on screen, from another thread: it takes as long as a file of that size.
    pub fn camera(&self) -> Camera {
        Camera(Arc::downgrade(&self.core))
    }

    /// One image further or back. The film pauses.
    pub fn step_frame(&self, forward: bool) -> Result<()> {
        Ok(self.core.command(if forward { "frame-step" } else { "frame-back-step" }, &[])?)
    }

    // ---- options -------------------------------------------------------------------------

    /// Set an allowlisted mpv option (values are clamped, see [`options::ALLOWED`]). Returns the value mpv received.
    pub fn set_option(&self, name: &str, value: &str) -> Result<String> {
        let value = options::sanitize(name, value)?;
        self.core.set_property(name, value.as_str())?;
        Ok(value)
    }

    /// Read an allowlisted option back.
    pub fn option(&self, name: &str) -> Option<String> {
        options::ALLOWED.iter().any(|(n, _)| *n == name).then(|| self.property(name)).flatten()
    }

    /// Loudness normalisation and dialogue boost (`af`); both off clears the chain. Normalising
    /// re-encodes the audio, so it replaces passthrough.
    pub fn set_audio_filters(&self, normalize: bool, centre_boost_percent: u8) -> Result<()> {
        let af = options::audio_filter(normalize, centre_boost_percent);
        self.core.set_property("af", af.as_str())?;
        Ok(())
    }

    /// The outputs of the sound, to be asked from another thread than the one of the interface.
    pub fn outputs(&self) -> Outputs {
        Outputs(self.core.clone())
    }

    /// Deinterlacing: off, inverse telecine (film) or plain deinterlacing (video).
    pub fn set_deinterlace(&self, mode: &str) -> Result<()> {
        let (flag, vf) = match mode {
            "off" => ("no", ""),
            "film" => ("yes", "pullup"),
            "video" => ("yes", ""),
            other => {
                return Err(PlayerError::InvalidArgument(format!("deinterlace {other}")));
            }
        };
        self.core.set_property("deinterlace", flag)?;
        // A video filter chain can be refused by hardware decoders: deinterlacing alone still applies.
        match self.core.set_property("vf", vf) {
            Ok(()) => {}
            Err(err) => tracing::warn!(%err, "video filter not applied"),
        }
        Ok(())
    }

    /// Everything the stats overlay shows, one property read each. Cheap, but not meant for a hot loop.
    pub fn stats(&self) -> PlayerStats {
        let text = |n: &str| self.property(n).filter(|s| !s.is_empty());
        let float = |n: &str| self.core.get_property::<f64>(n).ok().filter(|v| v.is_finite());
        let int = |n: &str| self.core.get_property::<i64>(n).ok();
        PlayerStats {
            video_codec: text("video-codec"),
            pixel_format: text("video-params/pixelformat"),
            width: int("video-params/w"),
            height: int("video-params/h"),
            container_fps: float("container-fps"),
            display_fps: float("estimated-vf-fps"),
            video_bitrate: float("video-bitrate"),
            audio_bitrate: float("audio-bitrate"),
            audio_codec: text("audio-codec-name"),
            audio_layout: text("audio-params/hr-channels"),
            audio_samplerate: int("audio-params/samplerate"),
            hwdec: text("hwdec-current"),
            vo: text("current-vo"),
            primaries: text("video-params/primaries"),
            gamma: text("video-params/gamma"),
            dropped_output: int("frame-drop-count"),
            dropped_decoder: int("decoder-frame-drop-count"),
            delayed: int("vo-delayed-frame-count"),
            av_sync: float("avsync"),
            cache_secs: float("demuxer-cache-duration"),
            cache_speed: float("cache-speed"),
        }
    }

    // ---- tracks and chapters -------------------------------------------------------------

    /// Select an audio track by id, or `None` to disable audio.
    pub fn select_audio(&self, id: Option<i64>) -> Result<()> {
        self.select_track("aid", id)
    }

    /// Select a subtitle track by id, or `None` to disable subtitles.
    pub fn select_subtitle(&self, id: Option<i64>) -> Result<()> {
        self.select_track("sid", id)
    }

    fn select_track(&self, prop: &str, id: Option<i64>) -> Result<()> {
        match id {
            Some(id) => self.core.set_property(prop, id)?,
            None => self.core.set_property(prop, "no")?,
        }
        Ok(())
    }

    /// Add and select an external subtitle file. Only a local one: mpv would download it while the caller waits, and
    /// send it the headers of the film, token included.
    pub fn add_subtitle(&self, url: &str, title: Option<&str>, lang: Option<&str>) -> Result<()> {
        if url.is_empty() {
            return Err(PlayerError::InvalidArgument("empty subtitle url".into()));
        }
        check_media_url(url, false)?;
        if url.split_once("://").is_some_and(|(scheme, _)| !scheme.eq_ignore_ascii_case("file")) {
            return Err(PlayerError::InvalidArgument("subtitles must be a local file".into()));
        }
        let mut args = vec![url, "select"];
        if title.is_some() || lang.is_some() {
            args.push(title.unwrap_or(""));
        }
        if let Some(lang) = lang {
            args.push(lang);
        }
        self.core.command("sub-add", &args)?;
        Ok(())
    }

    /// What the subtitles say now, without their style.
    pub fn subtitle_text(&self) -> Option<String> {
        self.property("sub-text").filter(|text| !text.trim().is_empty())
    }

    /// Moves external subtitles by `seconds`: their times are those of the film, the stream may start later.
    pub fn shift_subtitles(&self, seconds: f64) -> Result<()> {
        check_finite(seconds, "subtitle shift")?;
        Ok(self.core.set_property("sub-delay", seconds)?)
    }

    /// Current track list.
    pub fn tracks(&self) -> Result<Vec<Track>> {
        parse_tracks(&self.core.get_property::<String>("track-list")?)
    }

    /// Current chapter list.
    pub fn chapters(&self) -> Result<Vec<Chapter>> {
        parse_chapters(&self.core.get_property::<String>("chapter-list")?)
    }

    /// Jump to chapter `index` (0-based).
    pub fn set_chapter(&self, index: i64) -> Result<()> {
        Ok(self.core.set_property("chapter", index)?)
    }

    // ---- state queries -------------------------------------------------------------------

    /// Playback position in seconds, if a file is loaded.
    pub fn position(&self) -> Option<f64> {
        self.core.get_property::<f64>("time-pos").ok()
    }

    /// Media duration in seconds, if known.
    pub fn duration(&self) -> Option<f64> {
        self.core.get_property::<f64>("duration").ok()
    }

    /// Read any mpv property as a string (diagnostics such as `hwdec-current`), `None` if it is
    /// unavailable.
    pub fn property(&self, name: &str) -> Option<String> {
        self.core.get_property::<String>(name).ok()
    }

    /// Whether playback is paused.
    pub fn is_paused(&self) -> Result<bool> {
        Ok(self.core.get_property::<bool>("pause")?)
    }

    /// Current video colour parameters, if a video is loaded.
    pub fn video_params(&self) -> Option<VideoParams> {
        let get = |name: &str| self.core.get_property::<String>(name).ok();
        let tracks = self.tracks().unwrap_or_default();
        let mut params = VideoParams {
            primaries: get("video-params/primaries"),
            gamma: get("video-params/gamma"),
            colormatrix: get("video-params/colormatrix"),
            hdr: HdrKind::Sdr,
        };
        if params.gamma.is_none() && params.primaries.is_none() {
            return None;
        }
        params.hdr = HdrKind::from_params(&params, crate::parse::dolby_vision_profile(&tracks));
        Some(params)
    }
}

/// Where the sound goes. Each call waits for the sound server: never on the thread of the interface.
#[derive(Clone)]
pub struct Outputs(Arc<Mpv>);

impl Outputs {
    /// The first one is the choice of the desktop.
    pub fn list(&self) -> Result<Vec<AudioDevice>> {
        parse_devices(&self.0.get_property::<String>("audio-device-list")?)
    }

    /// Plays on the output mpv calls `name`, or on the one of the desktop when it is not there any more: mpv would play
    /// without sound otherwise.
    pub fn choose(&self, name: &str) -> Result<()> {
        let there = name == DESKTOP || self.list()?.iter().any(|d| d.name == name);
        let name = if there { name } else { DESKTOP };
        // Setting it again would cut the sound for a moment.
        if self.0.get_property::<String>("audio-device")? != name {
            self.0.set_property("audio-device", name)?;
        }
        Ok(())
    }
}

/// Name of the output the desktop chooses.
const DESKTOP: &str = "auto";

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

fn check_finite(v: f64, what: &str) -> Result<()> {
    if v.is_finite() { Ok(()) } else { Err(PlayerError::InvalidArgument(format!("{what} is not finite"))) }
}
