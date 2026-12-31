//! What the player reads before and during a film: watch detail, trickplay and markers.

use axum::Json;
use axum::extract::{Path, State};
use axum::routing::get;
use jiff::{SignedDuration, Timestamp};
use serde_json::{Map, Value, json};

use super::titles::find_for;
use super::{Routes, Shared};
use crate::art;
use crate::auth::MaybeViewer;
use crate::card::{self, Sizes, compact};
use crate::data::Node;
use crate::page::Params;
use crate::problem::Problem;
use crate::state::{App, stamp};

/// One picture every ten seconds, 300 px wide, as the server does by default.
const INTERVAL_SECONDS: f64 = 10.0;
pub(super) const TILE_WIDTH: u32 = 300;
pub(super) const TILE_HEIGHT: u32 = 169;
pub(super) const GRID: u32 = 5;

pub(super) fn routes() -> Routes {
    Routes::new()
        .route("/watch/{id}", get(watch))
        .route("/watch/{id}/trickplay", get(trickplay))
        .route("/markers/files/{file_id}", get(markers))
}

/// Previews exist for most files; a client must cope with the others.
fn has_trickplay(node: Node<'_>) -> bool {
    node.title().index % 5 != 4
}

/// Pictures needed to cover a file.
pub(super) fn thumbnail_count(app: &App, node: Node<'_>) -> u32 {
    (app.duration_of(node) / INTERVAL_SECONDS).ceil().max(1.0) as u32
}

/// The catalog calls them `start`/`end`, the player's operations `start_seconds`/`end_seconds`.
fn marker(of: &Value) -> Option<Value> {
    of.is_object().then(|| {
        json!({
            "start_seconds": of["start"],
            "end_seconds": of["end"],
            "source": "scanner",
        })
    })
}

fn occurrences(version: &Value) -> Vec<Value> {
    ["intro", "credits"]
        .into_iter()
        .filter(|kind| version[*kind].is_object())
        .map(|kind| {
            json!({
                "kind": kind,
                "start_seconds": version[kind]["start"],
                "end_seconds": version[kind]["end"],
            })
        })
        .collect()
}

/// `WatchFileVersion`: the catalog's version with other names for length and markers.
fn watch_version(app: &App, node: Node<'_>) -> Option<Value> {
    let mut version = card::version(app, node)?;
    let segments = occurrences(&version);
    let intro = marker(&version["intro"]);
    let credits = marker(&version["credits"]);
    let fields: &mut Map<String, Value> = version.as_object_mut()?;
    let duration = fields.remove("duration").unwrap_or_default();
    fields.remove("intro");
    fields.remove("credits");
    version["duration_seconds"] = duration;
    version["marker_segments"] = Value::Array(segments);
    version["intro"] = intro.unwrap_or_default();
    version["credits"] = credits.unwrap_or_default();
    version["trickplay_available"] = json!(has_trickplay(node));
    // The catalog counts in kilobits, the player in bits.
    version["bitrate"] = json!(version["bitrate"].as_u64().unwrap_or(0) * 1000);
    Some(compact(version))
}

/// The smaller file of the same film.
fn small_version(node: Node<'_>, first: &Value) -> Option<Value> {
    let mut version = first.clone();
    version["file_id"] = json!(node.small_file_id()?);
    version["resolution"] = json!("1080p");
    version["codec_video"] = json!("h264");
    version["bitrate"] = json!(first["bitrate"].as_u64().unwrap_or(0) / 4);
    version["file_size"] = json!(first["file_size"].as_u64().unwrap_or(0) / 4);
    version["trickplay_available"] = json!(false);
    for (field, value) in [("width", 1920), ("height", 1080)] {
        version["video_tracks"][0][field] = json!(value);
    }
    Some(version)
}

async fn watch(
    State(app): Shared,
    viewer: MaybeViewer,
    params: Params,
    Path(id): Path<String>,
) -> Result<Json<Value>, Problem> {
    let sizes = Sizes::from_params(&params)?;
    let node = find_for(&app, viewer.child, &id)?;
    let data = viewer.profile.as_deref().map(|p| app.store().profile(p).clone()).unwrap_or_default();
    let mut detail = card::detail(&app, &data, node, sizes);
    let mut versions: Vec<Value> = watch_version(&app, node).into_iter().collect();
    versions.extend(versions.first().and_then(|first| small_version(node, first)));
    let mut out = Map::new();
    for key in [
        "content_id",
        "type",
        "title",
        "year",
        "overview",
        "series_id",
        "series_title",
        "season_number",
        "episode_number",
        "poster_url",
        "poster_thumbhash",
        "backdrop_url",
        "backdrop_thumbhash",
        "user_data",
        "subtitles",
    ] {
        if let Some(value) = detail.get_mut(key) {
            out.insert(key.to_owned(), value.take());
        }
    }
    for key in ["intro", "credits"] {
        if let Some(value) = versions.first().and_then(|v| v.get(key)) {
            out.insert(key.to_owned(), value.clone());
        }
    }
    out.insert("versions".to_owned(), Value::Array(versions));
    Ok(Json(Value::Object(out)))
}

async fn trickplay(
    State(app): Shared,
    viewer: MaybeViewer,
    params: Params,
    Path(id): Path<String>,
) -> Result<Json<Value>, Problem> {
    // Required by the server: the images belong to a file.
    let Some(wanted) = params.get("file_id") else {
        return Err(Problem::validation("query.file_id", "required", "file_id must name a file."));
    };
    let node = find_for(&app, viewer.child, &id)?;
    let file_id = node
        .file_id()
        .filter(|own| wanted == own)
        .filter(|_| has_trickplay(node))
        .ok_or_else(|| Problem::not_found("No previews for this file."))?;
    let count = thumbnail_count(&app, node);
    let sheets: Vec<Value> = (0..count.div_ceil(GRID * GRID))
        .map(|index| {
            let path = format!("/api/v2/artwork/trickplay/{file_id}/{index}.jpg");
            json!({ "index": index, "url": art::signed_path(&path) })
        })
        .collect();
    let expires = Timestamp::now().checked_add(SignedDuration::from_hours(4)).unwrap_or(Timestamp::MAX);
    Ok(Json(json!({
        "file_id": file_id,
        "interval_ms": (INTERVAL_SECONDS * 1000.0) as u64,
        "thumbnail_width": TILE_WIDTH,
        "thumbnail_height": TILE_HEIGHT,
        "tile_columns": GRID,
        "tile_rows": GRID,
        "thumbnail_count": count,
        "sheets": sheets,
        "expires_at": stamp(expires),
    })))
}

async fn markers(
    State(app): Shared,
    _viewer: MaybeViewer,
    Path(file_id): Path<String>,
) -> Result<Json<Value>, Problem> {
    let node = app.catalog.find_file(&file_id).ok_or_else(|| Problem::not_found("No such file."))?;
    let version = card::version(&app, node).ok_or_else(Problem::internal)?;
    Ok(Json(json!({
        "file_id": file_id,
        "intro": marker(&version["intro"]).unwrap_or_else(|| json!({})),
        "credits": marker(&version["credits"]).unwrap_or_else(|| json!({})),
        "recap": {},
        "preview": {},
        "marker_segments": occurrences(&version),
    })))
}
