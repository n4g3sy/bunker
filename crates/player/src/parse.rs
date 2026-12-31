//! Parsing of mpv's JSON-serialised node properties.

use serde::Deserialize;

use crate::error::Result;
use crate::types::{AudioDevice, Chapter, Track, TrackKind};

#[derive(Deserialize)]
struct RawTrack {
    id: i64,
    #[serde(rename = "ff-index")]
    stream: Option<i64>,
    #[serde(rename = "type")]
    kind: String,
    title: Option<String>,
    lang: Option<String>,
    codec: Option<String>,
    #[serde(rename = "demux-channel-count")]
    channels: Option<i64>,
    #[serde(default)]
    default: bool,
    #[serde(default)]
    forced: bool,
    #[serde(default)]
    external: bool,
    #[serde(default)]
    selected: bool,
    #[serde(rename = "dolby-vision-profile")]
    dolby_vision_profile: Option<i64>,
}

#[derive(Deserialize)]
struct RawChapter {
    #[serde(default)]
    title: String,
    time: f64,
}

/// Parse `track-list`. Unknown track kinds (e.g. `image`) are skipped.
pub fn parse_tracks(json: &str) -> Result<Vec<Track>> {
    let raw: Vec<RawTrack> = serde_json::from_str(json)?;
    Ok(raw
        .into_iter()
        .filter_map(|t| {
            let kind = match t.kind.as_str() {
                "video" => TrackKind::Video,
                "audio" => TrackKind::Audio,
                "sub" => TrackKind::Subtitle,
                _ => return None,
            };
            Some(Track {
                id: t.id,
                stream: t.stream,
                kind,
                title: t.title,
                lang: t.lang,
                codec: t.codec,
                channels: t.channels,
                default: t.default,
                forced: t.forced,
                external: t.external,
                selected: t.selected,
                dolby_vision_profile: t.dolby_vision_profile,
            })
        })
        .collect())
}

/// Parse `chapter-list`.
pub fn parse_chapters(json: &str) -> Result<Vec<Chapter>> {
    let raw: Vec<RawChapter> = serde_json::from_str(json)?;
    Ok(raw.into_iter().map(|c| Chapter { title: c.title, time: c.time }).collect())
}

/// Parse `audio-device-list`.
pub fn parse_devices(json: &str) -> Result<Vec<AudioDevice>> {
    Ok(serde_json::from_str(json)?)
}

/// Dolby Vision profile of the selected video track, if any.
pub fn dolby_vision_profile(tracks: &[Track]) -> Option<i64> {
    tracks.iter().find(|t| t.kind == TrackKind::Video && t.selected).and_then(|t| t.dolby_vision_profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tracks() {
        let json = r#"[
          {"id":1,"type":"video","selected":true,"codec":"hevc","dolby-vision-profile":8,"default":true},
          {"id":1,"type":"audio","selected":true,"lang":"fre","title":"VF","demux-channel-count":6,"codec":"eac3"},
          {"id":2,"type":"sub","external":true,"forced":true,"lang":"eng"},
          {"id":3,"type":"image"}
        ]"#;
        let tracks = parse_tracks(json).unwrap();
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[1].lang.as_deref(), Some("fre"));
        assert_eq!(tracks[1].channels, Some(6));
        assert!(tracks[2].external && tracks[2].forced && !tracks[2].selected);
        assert_eq!(dolby_vision_profile(&tracks), Some(8));
    }

    #[test]
    fn parses_chapters() {
        let c = parse_chapters(r#"[{"title":"Intro","time":0.0},{"time":61.5}]"#).unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].title, "Intro");
        assert_eq!(c[1].title, "");
        assert!((c[1].time - 61.5).abs() < f64::EPSILON);
    }

    #[test]
    fn parses_outputs() {
        let json = r#"[{"name":"auto","description":"Autoselect device"},{"name":"pulse/a.b","description":"Casque"}]"#;
        let found = parse_devices(json).unwrap();
        assert_eq!((found.len(), found[1].name.as_str(), found[1].description.as_str()), (2, "pulse/a.b", "Casque"));
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_tracks("nope").is_err());
        assert!(parse_chapters("{}").is_err());
    }
}
