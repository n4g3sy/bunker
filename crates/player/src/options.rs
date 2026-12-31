//! The mpv options and properties that settings, the options sheet and `mpv.conf` lines may change.
//!
//! Nothing outside this table reaches mpv (spec 018, FR-006): numbers are clamped into their range,
//! enumerations and colours are validated, free text is refused.

use crate::error::{PlayerError, Result};

/// What an option accepts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// Number clamped into `min..=max`; `ints` rounds to a whole number.
    Number {
        min: f64,
        max: f64,
        ints: bool,
    },
    Bool,
    /// One of these words.
    Word(&'static [&'static str]),
    /// Letters, digits and spaces: the name of a font.
    Name,
    /// `#RRGGBB` or `#AARRGGBB`.
    Color,
    /// `-1` (stream aspect), `W:H` or a ratio between 0.2 and 5.
    Aspect,
    /// A byte size such as `150MiB`.
    Bytes,
    /// A comma list of these words (may be empty).
    List(&'static [&'static str]),
}

const fn num(min: f64, max: f64) -> Kind {
    Kind::Number { min, max, ints: false }
}

const fn int(min: f64, max: f64) -> Kind {
    Kind::Number { min, max, ints: true }
}

/// The allowlist: `(mpv name, accepted values)`.
pub const ALLOWED: &[(&str, Kind)] = &[
    ("sub-delay", num(-60.0, 60.0)),
    ("audio-delay", num(-60.0, 60.0)),
    ("sub-scale", num(0.3, 3.0)),
    ("sub-pos", num(0.0, 150.0)),
    ("sub-font", Kind::Name),
    ("sub-font-size", num(8.0, 400.0)),
    ("sub-border-size", num(0.0, 30.0)),
    ("sub-shadow-offset", num(0.0, 60.0)),
    ("sub-margin-y", int(0.0, 600.0)),
    ("sub-color", Kind::Color),
    ("sub-border-color", Kind::Color),
    ("sub-back-color", Kind::Color),
    ("sub-bold", Kind::Bool),
    ("sub-italic", Kind::Bool),
    ("sub-visibility", Kind::Bool),
    ("sub-ass-override", Kind::Word(&["no", "yes", "scale", "force", "strip"])),
    ("sub-border-style", Kind::Word(&["outline-and-shadow", "opaque-box", "background-box"])),
    ("sub-use-margins", Kind::Bool),
    ("sub-ass-force-margins", Kind::Bool),
    ("video-aspect-override", Kind::Aspect),
    ("video-zoom", num(-1.0, 1.0)),
    ("panscan", num(0.0, 1.0)),
    ("video-pan-x", num(-1.0, 1.0)),
    ("video-pan-y", num(-1.0, 1.0)),
    ("deinterlace", Kind::Word(&["no", "yes", "auto"])),
    ("keepaspect", Kind::Bool),
    ("brightness", int(-100.0, 100.0)),
    ("contrast", int(-100.0, 100.0)),
    ("saturation", int(-100.0, 100.0)),
    ("tone-mapping", Kind::Word(&["auto", "clip", "mobius", "reinhard", "hable", "bt.2390", "bt.2446a", "spline"])),
    ("speed", num(0.25, 8.0)),
    ("volume", num(0.0, 100.0)),
    ("volume-max", int(100.0, 200.0)),
    ("audio-normalize-downmix", Kind::Bool),
    ("audio-channels", Kind::Word(&["auto-safe", "stereo", "5.1"])),
    ("audio-spdif", Kind::List(&["ac3", "eac3", "dts", "dts-hd", "truehd"])),
    ("audio-exclusive", Kind::Bool),
    ("cache", Kind::Word(&["yes", "no", "auto"])),
    ("cache-secs", int(1.0, 3600.0)),
    ("demuxer-max-bytes", Kind::Bytes),
    ("demuxer-max-back-bytes", Kind::Bytes),
];

/// Check `value` against the table and return the text to give to mpv.
pub fn sanitize(name: &str, value: &str) -> Result<String> {
    let bad = |why: &str| PlayerError::InvalidArgument(format!("{name}: {why}"));
    let kind = ALLOWED.iter().find(|(n, _)| *n == name).map(|(_, k)| *k).ok_or_else(|| bad("option not allowed"))?;
    let value = value.trim();
    match kind {
        Kind::Number { min, max, ints } => {
            let v: f64 = value.parse().map_err(|_| bad("not a number"))?;
            if !v.is_finite() {
                return Err(bad("not finite"));
            }
            let v = v.clamp(min, max);
            Ok(if ints {
                format!("{}", v.round() as i64)
            } else {
                // Trim float noise (0.30000000000000004) without losing the 0.05 steps.
                let s = format!("{v:.3}");
                s.trim_end_matches('0').trim_end_matches('.').to_owned()
            })
        }
        Kind::Bool => match value {
            "yes" | "true" | "1" => Ok("yes".into()),
            "no" | "false" | "0" => Ok("no".into()),
            _ => Err(bad("expected yes or no")),
        },
        Kind::Word(words) => words.contains(&value).then(|| value.to_owned()).ok_or_else(|| bad("unknown value")),
        Kind::Name => {
            let plain = |c: char| c.is_ascii_alphanumeric() || c == ' ';
            let named = !value.is_empty() && value.len() < 64 && value.chars().all(plain);
            named.then(|| value.to_owned()).ok_or_else(|| bad("expected a name"))
        }
        Kind::Color => {
            let hex = value.strip_prefix('#').ok_or_else(|| bad("expected #RRGGBB"))?;
            if (hex.len() == 6 || hex.len() == 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                Ok(format!("#{}", hex.to_ascii_uppercase()))
            } else {
                Err(bad("expected #RRGGBB or #AARRGGBB"))
            }
        }
        Kind::Aspect => {
            if value == "-1" {
                return Ok(value.to_owned());
            }
            if let Some((w, h)) = value.split_once(':') {
                let (w, h): (f64, f64) =
                    (w.parse().map_err(|_| bad("bad ratio"))?, h.parse().map_err(|_| bad("bad ratio"))?);
                return if h > 0.0 && (0.2..=5.0).contains(&(w / h)) {
                    Ok(value.to_owned())
                } else {
                    Err(bad("ratio out of range"))
                };
            }
            let r: f64 = value.parse().map_err(|_| bad("bad ratio"))?;
            if (0.2..=5.0).contains(&r) { Ok(format!("{r:.4}")) } else { Err(bad("ratio out of range")) }
        }
        Kind::Bytes => {
            let digits = value.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            let unit = &value[digits.len()..];
            let n: u64 = digits.parse().map_err(|_| bad("expected a size like 150MiB"))?;
            let ok_unit = matches!(unit, "" | "KiB" | "MiB" | "GiB" | "k" | "m" | "g");
            (ok_unit && n > 0 && n <= 4096).then(|| value.to_owned()).ok_or_else(|| bad("expected a size like 150MiB"))
        }
        Kind::List(words) => {
            let items: Vec<&str> = value.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
            if items.iter().all(|i| words.contains(i)) {
                Ok(items.join(","))
            } else {
                Err(bad("unknown value in list"))
            }
        }
    }
}

/// Parse one `mpv.conf` line (`name=value`, `#` comments, `--name=value` accepted) into a checked pair.
/// `Ok(None)` for blank and comment lines.
pub fn parse_conf_line(line: &str) -> Result<Option<(String, String)>> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Ok(None);
    }
    let line = line.strip_prefix("--").unwrap_or(line);
    let (name, value) = line.split_once('=').map_or((line, "yes"), |(n, v)| (n.trim(), v.trim().trim_matches('"')));
    sanitize(name, value).map(|v| Some((name.to_owned(), v)))
}

/// `loudnorm` / pan filter chain for the audio options, as one `af` value (empty = no filter).
pub fn audio_filter(normalize: bool, centre_boost_percent: u8) -> String {
    let mut chain: Vec<String> = Vec::new();
    if centre_boost_percent > 0 {
        // Down-mix 5.1 to stereo with the dialogue (front centre) raised by up to 6 dB, then the band that makes
        // words clear: that is all there is to raise when the film is in stereo.
        let boost = f64::from(centre_boost_percent.min(100)) / 100.0;
        let c = 0.707 + boost * 0.5;
        chain.push(format!("lavfi=[pan=stereo|FL=FL+{c:.3}*FC+0.5*BL+0.5*SL|FR=FR+{c:.3}*FC+0.5*BR+0.5*SR,equalizer=f=2200:t=q:w=0.8:g={:.1},alimiter=level=0]", boost * 8.));
    }
    if normalize {
        // It works at 192 kHz, which many outputs refuse.
        chain.push("lavfi=[loudnorm=I=-16:TP=-1.5:LRA=11,aresample=48000]".to_owned());
    }
    chain.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_clamped_and_cleaned() {
        assert_eq!(sanitize("sub-delay", "0.35").unwrap(), "0.35");
        assert_eq!(sanitize("sub-delay", "999").unwrap(), "60");
        assert_eq!(sanitize("sub-delay", "-0.30000000000000004").unwrap(), "-0.3");
        assert_eq!(sanitize("sub-scale", "0.1").unwrap(), "0.3");
        assert_eq!(sanitize("sub-pos", "93.25").unwrap(), "93.25");
        assert_eq!(sanitize("sub-margin-y", "34.6").unwrap(), "35");
        assert_eq!(sanitize("volume-max", "250").unwrap(), "200");
        assert_eq!(sanitize("speed", "0.05").unwrap(), "0.25");
        assert_eq!(sanitize("speed", "8.5").unwrap(), "8");
        assert!(sanitize("speed", "fast").is_err());
        assert!(sanitize("speed", "NaN").is_err());
    }

    #[test]
    fn unknown_or_dangerous_options_are_refused() {
        for name in ["script", "input-ipc-server", "config", "vo", "hwdec", "log-file", "load-scripts", "af", "vf"] {
            assert!(sanitize(name, "x").is_err(), "{name}");
        }
        assert!(parse_conf_line("input-ipc-server=/tmp/x").is_err());
        assert!(parse_conf_line("--script=/tmp/x.lua").is_err());
    }

    #[test]
    fn words_colors_aspects_bytes_lists() {
        assert_eq!(sanitize("sub-ass-override", "force").unwrap(), "force");
        assert!(sanitize("sub-ass-override", "evil").is_err());
        assert_eq!(sanitize("sub-color", "#ffee00").unwrap(), "#FFEE00");
        assert_eq!(sanitize("sub-back-color", "#80000000").unwrap(), "#80000000");
        assert!(sanitize("sub-color", "red").is_err());
        assert_eq!(sanitize("sub-font", "Noto Serif Medium").unwrap(), "Noto Serif Medium");
        assert!(sanitize("sub-font", "a:b,c").is_err());
        assert!(sanitize("tone-mapping", "magic").is_err());
        assert!(sanitize("sub-color", "#12345").is_err());
        assert_eq!(sanitize("video-aspect-override", "-1").unwrap(), "-1");
        assert_eq!(sanitize("video-aspect-override", "2.35:1").unwrap(), "2.35:1");
        assert_eq!(sanitize("video-aspect-override", "1.7778").unwrap(), "1.7778");
        assert!(sanitize("video-aspect-override", "9:1").is_err());
        assert!(sanitize("video-aspect-override", "0:0").is_err());
        assert_eq!(sanitize("demuxer-max-bytes", "400MiB").unwrap(), "400MiB");
        assert!(sanitize("demuxer-max-bytes", "400 MB; quit").is_err());
        assert!(sanitize("demuxer-max-bytes", "99999GiB").is_err());
        assert_eq!(sanitize("audio-spdif", "ac3, dts-hd").unwrap(), "ac3,dts-hd");
        assert_eq!(sanitize("audio-spdif", "").unwrap(), "");
        assert!(sanitize("audio-spdif", "ac3,mp3").is_err());
        assert_eq!(sanitize("sub-bold", "true").unwrap(), "yes");
    }

    #[test]
    fn conf_lines() {
        assert_eq!(parse_conf_line("  # comment").unwrap(), None);
        assert_eq!(parse_conf_line("").unwrap(), None);
        assert_eq!(parse_conf_line("--sub-delay=1.5").unwrap(), Some(("sub-delay".into(), "1.5".into())));
        assert_eq!(parse_conf_line("sub-bold").unwrap(), Some(("sub-bold".into(), "yes".into())));
        assert!(parse_conf_line("nonsense=1").is_err());
    }

    #[test]
    fn audio_filter_chains() {
        assert_eq!(audio_filter(false, 0), "");
        assert!(audio_filter(true, 0).contains("loudnorm"));
        let both = audio_filter(true, 50);
        assert!(both.starts_with("lavfi=[pan=stereo|FL=FL+0.957*FC"));
        assert!(both.ends_with("loudnorm=I=-16:TP=-1.5:LRA=11,aresample=48000]"));
    }
}
