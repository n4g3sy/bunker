//! Subtitles: the two files every video has, a search, and what was downloaded from it.

use std::fmt::Write as _;

use axum::Json;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Routes, Shared};
use crate::auth::MaybeViewer;
use crate::card::SUBTITLE_LANGUAGES;
use crate::page::Payload;
use crate::problem::Problem;
use crate::state::{App, Downloaded, stamp};

pub(super) fn routes() -> Routes {
    Routes::new()
        .route("/subtitles/search", post(search))
        .route("/subtitles/download", post(download))
        .route("/subtitles/{media_file_id}", get(stored))
}

/// Every track of a file: the two beside it, then the downloaded ones.
pub(super) fn tracks(app: &App, file_id: &str) -> Vec<(String, String, &'static str)> {
    let mut tracks: Vec<_> = SUBTITLE_LANGUAGES
        .iter()
        .map(|&(language, label)| (language.to_owned(), label.to_owned(), "external"))
        .collect();
    tracks.extend(
        app.store()
            .subtitles
            .iter()
            .filter(|s| s.file_id == file_id)
            .map(|s| (s.language.clone(), s.release_name.clone(), "downloaded")),
    );
    tracks
}

/// The subtitle inventory of a playback plan.
pub(super) fn inventory(app: &App, file_id: &str, session: &str, features: &[String]) -> Vec<Value> {
    let extension = if features.iter().any(|f| f == "subrip_sidecar_v1") { "srt" } else { "vtt" };
    (0_usize..)
        .zip(tracks(app, file_id))
        .map(|(index, (language, label, source))| {
            json!({
                "track_id": format!("file:{file_id}:subtitle:{index}"),
                "combined_index": index,
                "source": source,
                "codec": "srt",
                "language": language,
                "label": label,
                "forced": false,
                "default": false,
                "hearing_impaired": false,
                "delivery": "sidecar",
                "url": format!(
                    "/api/v2/stream/{session}/subtitles/{index}.{extension}?file_id={file_id}"
                ),
            })
        })
        .collect()
}

pub(super) fn language_of(app: &App, file_id: &str, index: usize) -> Option<String> {
    tracks(app, file_id).into_iter().nth(index).map(|t| t.0)
}

fn cues(language: &str, duration: f64) -> impl Iterator<Item = (u64, String)> {
    let lines: [&str; 4] = if language.starts_with("fr") {
        [
            "La lumière tourne encore.",
            "— Tu comptais partir sans le dire ?\n— Je comptais revenir.",
            "Écoute. Il y a quelqu'un en bas.",
            "Ça, c'était avant l'hiver.",
        ]
    } else {
        [
            "The light is still turning.",
            "- Were you leaving without a word?\n- I meant to come back.",
            "Listen. Someone is downstairs.",
            "That was before winter.",
        ]
    };
    (0..)
        .step_by(5)
        .take_while(move |&at| (at as f64) + 3.0 <= duration.max(3.0))
        .zip(lines.into_iter().cycle())
        .map(|(at, line)| (at, line.to_owned()))
}

fn timestamp(seconds: u64, separator: char) -> String {
    format!("{:02}:{:02}:{:02}{separator}000", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

pub(super) fn srt(language: &str, duration: f64) -> String {
    let mut out = String::new();
    for (number, (at, line)) in (1..).zip(cues(language, duration)) {
        let _ = writeln!(out, "{number}\n{} --> {}\n{line}\n", timestamp(at, ','), timestamp(at + 3, ','));
    }
    out
}

pub(super) fn vtt(language: &str, duration: f64) -> String {
    let mut out = "WEBVTT\n\n".to_owned();
    for (at, line) in cues(language, duration) {
        let _ = writeln!(out, "{} --> {}\n{line}\n", timestamp(at, '.'), timestamp(at + 3, '.'));
    }
    out
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    languages: Vec<String>,
    media_file_id: String,
}

async fn search(
    State(app): Shared,
    _viewer: MaybeViewer,
    Payload(input): Payload<Search>,
) -> Result<Json<Value>, Problem> {
    app.catalog.find_file(&input.media_file_id).ok_or_else(|| Problem::not_found("No such file."))?;
    let results: Vec<Value> = input
        .languages
        .iter()
        .flat_map(|language| {
            [("WEB", 0.93, 1840, false), ("BluRay.SDH", 0.78, 412, true)].map(|(kind, score, downloads, impaired)| {
                json!({
                    "id": format!("{}-{language}-{kind}", input.media_file_id),
                    "provider": "opensubtitles",
                    "language": language,
                    "release_name": format!("Mock.{kind}.{language}"),
                    "format": "srt",
                    "score": score,
                    "downloads": downloads,
                    "hearing_impaired": impaired,
                    "upload_date": "2026-03-02T10:00:00.000Z",
                })
            })
        })
        .collect();
    Ok(Json(json!({ "results": results, "warnings": [] })))
}

fn view(s: &Downloaded) -> Value {
    json!({
        "id": s.id,
        "media_file_id": s.file_id,
        "language": s.language,
        "format": "srt",
        "provider": s.provider,
        "release_name": s.release_name,
        "hearing_impaired": s.hearing_impaired,
        "score": s.score,
        "created_at": stamp(s.created),
        "timing": { "offset_ms": 0, "scale": 1.0 },
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Download {
    hearing_impaired: bool,
    language: String,
    media_file_id: String,
    provider: String,
    release_name: String,
    score: f64,
    subtitle_id: String,
}

async fn download(
    State(app): Shared,
    _viewer: MaybeViewer,
    Payload(input): Payload<Download>,
) -> Result<Json<Value>, Problem> {
    app.catalog.find_file(&input.media_file_id).ok_or_else(|| Problem::not_found("No such file."))?;
    let mut store = app.store();
    let id = input.subtitle_id;
    if !store.subtitles.iter().any(|s| s.id == id) {
        store.subtitles.push(Downloaded {
            id: id.clone(),
            file_id: input.media_file_id,
            language: input.language,
            provider: input.provider,
            release_name: input.release_name,
            hearing_impaired: input.hearing_impaired,
            score: input.score,
            created: Timestamp::now(),
        });
    }
    let subtitle = store.subtitles.iter().find(|s| s.id == id).map(view).ok_or_else(Problem::internal)?;
    Ok(Json(json!({ "subtitle": subtitle })))
}

async fn stored(State(app): Shared, _viewer: MaybeViewer, Path(file_id): Path<String>) -> Result<Json<Value>, Problem> {
    app.catalog.find_file(&file_id).ok_or_else(|| Problem::not_found("No such file."))?;
    let subtitles: Vec<Value> = app.store().subtitles.iter().filter(|s| s.file_id == file_id).map(view).collect();
    Ok(Json(json!({ "subtitles": subtitles })))
}
