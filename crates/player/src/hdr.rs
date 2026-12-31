//! What dynamic range a file has. Only told to the user: mpv tone-maps to SDR.

use crate::types::VideoParams;

/// Dynamic range of the video being played.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HdrKind {
    /// Standard dynamic range.
    #[default]
    Sdr,
    /// SMPTE ST 2084 (PQ), HDR10 / HDR10+.
    Hdr10,
    /// Hybrid log-gamma.
    Hlg,
    /// Dolby Vision (any profile).
    DolbyVision,
}

impl HdrKind {
    /// Classify from mpv `video-params` strings and the Dolby Vision profile of the video track.
    ///
    /// mpv names: gamma `pq` / `hlg`, colormatrix `dolbyvision`. A BT.2020 gamut alone is
    /// *not* HDR (it is common for SDR UHD content).
    pub fn detect(gamma: Option<&str>, colormatrix: Option<&str>, dolby_vision_profile: Option<i64>) -> Self {
        if dolby_vision_profile.is_some() || colormatrix == Some("dolbyvision") {
            return Self::DolbyVision;
        }
        match gamma {
            Some("pq") => Self::Hdr10,
            Some("hlg") => Self::Hlg,
            _ => Self::Sdr,
        }
    }

    /// Classify from already-extracted [`VideoParams`].
    pub fn from_params(params: &VideoParams, dolby_vision_profile: Option<i64>) -> Self {
        Self::detect(params.gamma.as_deref(), params.colormatrix.as_deref(), dolby_vision_profile)
    }

    /// Anything but SDR.
    pub fn is_hdr(self) -> bool {
        self != Self::Sdr
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_kinds() {
        assert_eq!(HdrKind::detect(Some("bt.1886"), Some("bt.709"), None), HdrKind::Sdr);
        assert_eq!(HdrKind::detect(None, None, None), HdrKind::Sdr);
        assert_eq!(HdrKind::detect(Some("pq"), Some("bt.2020-ncl"), None), HdrKind::Hdr10);
        assert_eq!(HdrKind::detect(Some("hlg"), None, None), HdrKind::Hlg);
        assert_eq!(HdrKind::detect(Some("pq"), None, Some(8)), HdrKind::DolbyVision);
        assert_eq!(HdrKind::detect(None, Some("dolbyvision"), None), HdrKind::DolbyVision);
        assert_eq!(HdrKind::detect(Some("srgb"), Some("bt.2020-ncl"), None), HdrKind::Sdr);
    }
}
