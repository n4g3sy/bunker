//! Plain data types exchanged with the app.

use crate::hdr::HdrKind;

/// An output of the sound.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct AudioDevice {
    /// As mpv names it: `pipewire/alsa_output.pci-0000_00_1f.3.analog-stereo`.
    pub name: String,
    /// As the user knows it.
    #[serde(default)]
    pub description: String,
}

/// Kind of a media track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    /// Video stream.
    Video,
    /// Audio stream.
    Audio,
    /// Subtitle stream.
    Subtitle,
}

/// One entry of mpv's `track-list`.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// mpv track id (per kind), usable with `select_audio` / `select_subtitle`.
    pub id: i64,
    /// Number of the stream in the file, as FFmpeg counts them.
    pub stream: Option<i64>,
    /// Track kind.
    pub kind: TrackKind,
    /// Title, if any.
    pub title: Option<String>,
    /// ISO language code, if any.
    pub lang: Option<String>,
    /// Codec name, if known.
    pub codec: Option<String>,
    /// Audio channel count.
    pub channels: Option<i64>,
    /// Flagged default by the container.
    pub default: bool,
    /// Flagged forced.
    pub forced: bool,
    /// Loaded from an external file.
    pub external: bool,
    /// Currently selected.
    pub selected: bool,
    /// Dolby Vision profile (video tracks only).
    pub dolby_vision_profile: Option<i64>,
}

/// A chapter marker.
#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    /// Chapter title (may be empty).
    pub title: String,
    /// Start time in seconds.
    pub time: f64,
}

/// Colour description of the decoded video (`video-params`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VideoParams {
    /// Colour primaries (`bt.709`, `bt.2020`, ...).
    pub primaries: Option<String>,
    /// Transfer function (`bt.1886`, `pq`, `hlg`, ...).
    pub gamma: Option<String>,
    /// Matrix coefficients (`bt.709`, `bt.2020-ncl`, `dolbyvision`, ...).
    pub colormatrix: Option<String>,
    /// Derived dynamic range classification.
    pub hdr: HdrKind,
}

/// Why playback of a file ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndReason {
    /// Reached the end of the media.
    Eof,
    /// `stop` was requested or another file replaced this one.
    Stop,
    /// The player is quitting.
    Quit,
    /// Redirected to another URL (playlist).
    Redirect,
    /// Unknown reason code.
    Other,
}

/// Events emitted by the event thread.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    /// File opened and demuxed; playback is about to start.
    Loaded,
    /// Playback position in seconds (throttled to ~5 Hz, seeks always reported).
    Position(f64),
    /// Media duration in seconds.
    Duration(f64),
    /// Pause state changed.
    Paused(bool),
    /// Volume changed (0-200).
    Volume(f64),
    /// Speed changed.
    Speed(f64),
    /// Track list changed.
    Tracks(Vec<Track>),
    /// Chapter list changed.
    Chapters(Vec<Chapter>),
    /// Video colour parameters changed.
    VideoParams(VideoParams),
    /// Size at which the video is meant to be shown, pixels made square.
    VideoSize(u32, u32),
    /// A seek finished and playback resumed.
    Restarted,
    /// Playback of the current file ended.
    Ended(EndReason),
    /// The file could not be opened, or playback stopped on an error. Nothing plays any more.
    Failed(String),
    /// mpv reported an error that does not stop playback.
    Error(String),
    /// The mpv core shut down; no more events follow.
    Shutdown,
}

/// Target of a seek.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SeekTo {
    /// Absolute position in seconds.
    Absolute(f64),
    /// Offset from the current position in seconds.
    Relative(f64),
    /// Close to a position in seconds, where the picture comes at once: for a hand that drags.
    Near(f64),
}

/// Which subtitle files next to a local film come with it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Beside {
    #[default]
    Nothing,
    /// Those that have its name, with or without a language: `Alien.fr.srt`, and not `Alien 2.srt`.
    Named,
    /// All those whose name holds its own, in a folder where nothing else is.
    Folder,
}

/// Request to load a URL.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoadRequest {
    /// Media URL or path.
    pub url: String,
    /// The sound, when it is somewhere else.
    pub sound: Option<String>,
    /// Start offset in seconds.
    pub start: Option<f64>,
    /// Extra HTTP headers (name, value) sent with every request.
    pub headers: Vec<(String, String)>,
    /// Start paused.
    pub paused: bool,
    /// Audio track to start with, counted from 1. mpv chooses when there is none.
    pub audio: Option<i64>,
    /// Without sound: the sound card is not even opened. Little is read ahead: it may be left at any time.
    pub silent: bool,
    /// It has no end and nobody goes back in it: little is kept of what was shown.
    pub live: bool,
    /// No subtitles until some are selected, whatever the file says.
    pub without_subtitles: bool,
    pub beside: Beside,
}

impl LoadRequest {
    /// Request for `url` with defaults.
    pub fn new(url: impl Into<String>) -> Self {
        Self { url: url.into(), ..Self::default() }
    }
}

/// A snapshot of what mpv reports about decoding and output, for the stats overlay.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayerStats {
    pub video_codec: Option<String>,
    pub pixel_format: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    /// Frames per second of the container.
    pub container_fps: Option<f64>,
    /// Frames per second actually presented.
    pub display_fps: Option<f64>,
    /// bits per second
    pub video_bitrate: Option<f64>,
    pub audio_bitrate: Option<f64>,
    pub audio_codec: Option<String>,
    /// `5.1(side)`, `stereo`…
    pub audio_layout: Option<String>,
    pub audio_samplerate: Option<i64>,
    /// `vaapi`, `nvdec`, `no`…
    pub hwdec: Option<String>,
    pub vo: Option<String>,
    pub primaries: Option<String>,
    pub gamma: Option<String>,
    /// Frames dropped by the output.
    pub dropped_output: Option<i64>,
    pub dropped_decoder: Option<i64>,
    pub delayed: Option<i64>,
    /// Audio/video sync error, seconds.
    pub av_sync: Option<f64>,
    /// Seconds of media buffered ahead.
    pub cache_secs: Option<f64>,
    /// Bytes per second read from the network.
    pub cache_speed: Option<f64>,
}
