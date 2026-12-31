//! Player configuration.

/// Hardware decoding preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hwdec {
    /// mpv `auto-safe`: best working API, safe codecs only (default).
    #[default]
    AutoSafe,
    /// VA-API.
    Vaapi,
    /// Vulkan video decode.
    Vulkan,
    /// Software decoding only.
    Off,
}

impl Hwdec {
    pub(crate) fn mpv_value(self) -> &'static str {
        match self {
            Self::AutoSafe => "auto-safe",
            Self::Vaapi => "vaapi",
            Self::Vulkan => "vulkan",
            Self::Off => "no",
        }
    }
}

/// Where and how mpv renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// `vo=libmpv`: the app gets frames from [`crate::dmabuf::FrameProducer`].
    Embedded,
    /// `vo=null`, `ao=null`: tests and tooling.
    Headless,
}

/// Options applied when the mpv core is created.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayerConfig {
    /// Hardware decoding preference.
    pub hwdec: Hwdec,
    /// Pass AC-3/E-AC-3/DTS/DTS-HD/TrueHD through to the sink (S/PDIF / HDMI).
    pub audio_passthrough: bool,
    /// Extra raw mpv options applied last (name, value).
    pub extra_options: Vec<(String, String)>,
    /// Accept `av://` (libavfilter generated sources). For tests and tools only; off by default
    /// because it is not a network or file location.
    pub allow_generated_sources: bool,
}
