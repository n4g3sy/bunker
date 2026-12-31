//! Downloads: the registry of a device, the file itself and what playing it offline needs.
//! A row with a bitrate preset is "prepared" for a while, though the same file is served.

use axum::Json;
use axum::extract::{FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{NO_CONTENT, Routes, Shared, subtitles};
use crate::art::ArtKind;
use crate::auth::Viewer;
use crate::card::{self, compact};
use crate::data::{Kind, Node, episode_id};
use crate::media::serve_file;
use crate::page::{Limits, Params, Payload, paginate};
use crate::problem::Problem;
use crate::state::{App, Download, stamp};

const PRESETS: [(&str, u32, u32); 6] = [
    ("original", 0, 0),
    ("20mbps", 20_000, 2160),
    ("10mbps", 10_000, 1080),
    ("5mbps", 5_000, 1080),
    ("2mbps", 2_000, 720),
    ("1mbps", 1_000, 480),
];
const LIST: Limits = Limits { default: 50, max: 100 };
const MANIFESTS: Limits = Limits { default: 3, max: 10 };
const DEVICE_HEADER: &str = "x-silo-device-id";

pub(super) fn routes() -> Routes {
    Routes::new()
        .route("/capabilities/downloads", get(capability))
        .route("/downloads", get(list).post(create))
        .route("/downloads/{id}", delete(remove).patch(report))
        .route("/downloads/{id}/file", get(file))
        .route("/downloads/{id}/manifest", get(manifest))
        .route("/downloads/{id}/subtitles/{reference}", get(subtitle))
        .route("/downloads/{id}/artwork/{kind}", get(artwork))
        .route("/downloads/batches/{batch_id}/manifests", get(batch))
}

/// The acting profile and, for a managed operation, the device.
pub(super) struct Owner {
    pub(super) viewer: Viewer,
    device: Option<String>,
}

impl FromRequestParts<std::sync::Arc<App>> for Owner {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, app: &std::sync::Arc<App>) -> Result<Self, Problem> {
        let viewer = Viewer::from_request_parts(parts, app).await?;
        let mut values = parts.headers.get_all(DEVICE_HEADER).iter();
        let device = match (values.next(), values.next()) {
            (None, _) => None,
            (Some(value), None) => {
                let text = value.to_str().unwrap_or_default().trim();
                let valid = !text.is_empty()
                    && text.len() <= 128
                    && text.chars().all(|c| c.is_ascii_alphanumeric() || "._:-".contains(c));
                if !valid {
                    return Err(bad_device("Not a device identifier."));
                }
                Some(text.to_owned())
            }
            _ => return Err(bad_device("Send the header once.")),
        };
        Ok(Self { viewer, device })
    }
}

fn bad_device(detail: &str) -> Problem {
    Problem::validation("header.x-silo-device-id", "invalid", detail)
}

impl Owner {
    /// A device sees its own entries; without one, the account's one-off rows.
    fn sees(&self, row: &Download) -> bool {
        match &self.device {
            Some(device) => row.device.as_ref() == Some(device) && row.profile == self.viewer.profile,
            None => row.device.is_none(),
        }
    }

    pub(super) fn require_device(&self) -> Result<(), Problem> {
        if self.device.is_none() {
            return Err(bad_device("This operation needs a device."));
        }
        Ok(())
    }

    fn rows(&self, app: &App) -> Vec<Download> {
        app.store().downloads.iter().rev().filter(|r| self.sees(r)).cloned().collect()
    }

    fn row(&self, app: &App, id: &str) -> Result<Download, Problem> {
        app.store()
            .downloads
            .iter()
            .find(|r| r.id == id && self.sees(r))
            .cloned()
            .ok_or_else(|| Problem::not_found("No such download."))
    }
}

fn node<'a>(app: &'a App, row: &Download) -> Result<Node<'a>, Problem> {
    app.catalog.find_file(&row.file_id).ok_or_else(|| Problem::not_found("No such file."))
}

fn preparing(row: &Download) -> bool {
    row.quality != "original" && row.ready_at > Timestamp::now()
}

/// `DownloadEntry`.
fn entry(app: &App, row: &Download) -> Value {
    let size = app.catalog.find_file(&row.file_id).map_or(0, |n| app.media.size(n.media_name()));
    let bitrate = PRESETS.iter().find(|p| p.0 == row.quality).map_or(0, |p| p.1);
    let now = Timestamp::now();
    let preparation = preparing(row).then(|| {
        let total = row.ready_at.duration_since(row.created).as_secs_f64().max(0.001);
        let progress = (now.duration_since(row.created).as_secs_f64() / total).clamp(0.0, 1.0);
        json!({
            "state": "running",
            "progress": progress,
            "remaining_seconds": row.ready_at.duration_since(now).as_secs().max(0),
        })
    });
    compact(json!({
        "id": row.id,
        "content_id": row.content_id,
        "episode_id": row.episode_id,
        "media_file_id": row.file_id,
        "device_id": row.device,
        "batch_id": row.batch_id,
        "file_size": size,
        "bytes_sent": if row.status == "completed" { size } else { 0 },
        "kind": "queued",
        "status": if preparing(row) { "preparing" } else { row.status },
        "quality": row.quality,
        "effective_quality": row.quality,
        "delivery_format": if row.quality == "original" { "original" } else { "transcode" },
        "target_bitrate_kbps": bitrate,
        "revision": row.revision,
        "created_at": stamp(row.created),
        "status_event_at": row.status_event_at.map(stamp),
        "completed_at": row.completed_at.map(stamp),
        "preparation": preparation,
    }))
}

async fn capability(_viewer: Viewer) -> Json<Value> {
    let presets: Vec<&str> = PRESETS.iter().map(|p| p.0).collect();
    let options: Vec<Value> = PRESETS
        .iter()
        .map(|&(preset, bitrate, height)| {
            compact(json!({
                "preset": preset,
                "bitrate_kbps": (bitrate > 0).then_some(bitrate),
                "max_height": (height > 0).then_some(height),
            }))
        })
        .collect();
    Json(json!({
        "revision": "mock-1",
        "state": "available",
        "allowed": true,
        "enabled": true,
        "download_allowed": true,
        "quality_presets": presets,
        "quality_options": options,
        "transcode_enabled": true,
        "transcode_user_allowed": true,
        "season_download": true,
        "series_monitoring": false,
        "monitoring_modes": [],
        "proxy_delivery": false,
        "ordered_status": true,
        "file_delivery": true,
        "bounded_creation": true,
        "bounded_manifests": true,
        "subscription_reads": false,
        "subscription_mutations": false,
        "bounded_subscription_sync": false,
        "bulk_quality": true,
        "monitor_quality": false,
        "batch_version": false,
        "preparation_progress": true,
        "direct_download_links": false,
        "prepare_again": false,
        "revoked_removes_local": true,
    }))
}

async fn list(State(app): Shared, owner: Owner, params: Params) -> Result<Json<Value>, Problem> {
    let filter = params.filter_key(&format!("downloads:{}:{:?}", owner.viewer.profile, owner.device));
    let window = paginate(owner.rows(&app), &params, &LIST, &filter)?;
    Ok(Json(window.collection(|row| entry(&app, &row))))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateInput {
    content_id: String,
    episode_id: Option<String>,
    media_file_id: Option<String>,
    quality: Option<String>,
    #[serde(default)]
    series: bool,
    season_number: Option<u32>,
    batch_id: Option<String>,
    expected_revision: Option<u32>,
    expected_download_id: Option<String>,
    // Accepted because the contract has them; the mock serves the same file whatever they say.
    #[serde(rename = "caps")]
    _caps: Option<Value>,
    #[serde(rename = "expected_entries")]
    _expected_entries: Option<Value>,
}

fn new_row(app: &App, owner: &Owner, quality: &str, content_id: &str) -> Download {
    let now = Timestamp::now();
    let wait = SignedDuration::try_from(app.options.download_time / 6).unwrap_or_default();
    Download {
        id: format!("dl-{}", app.store().next_serial()),
        device: owner.device.clone(),
        profile: owner.viewer.profile.clone(),
        content_id: content_id.to_owned(),
        episode_id: None,
        file_id: String::new(),
        quality: quality.to_owned(),
        batch_id: None,
        revision: 1,
        created: now,
        ready_at: now.checked_add(wait).unwrap_or(now),
        status: if owner.device.is_some() { "ready" } else { "queued" },
        status_event_at: None,
        completed_at: None,
    }
}

fn created(items: &[Value], batch_id: Option<&str>, page: &Value) -> (StatusCode, Json<Value>) {
    let body = json!({ "items": items, "skipped": [], "page": page, "batch_id": batch_id });
    (StatusCode::ACCEPTED, Json(compact(body)))
}

async fn create(
    State(app): Shared,
    owner: Owner,
    params: Params,
    Payload(input): Payload<CreateInput>,
) -> Result<(StatusCode, Json<Value>), Problem> {
    let quality = input.quality.as_deref().unwrap_or("original");
    if !PRESETS.iter().any(|p| p.0 == quality) {
        return Err(Problem::validation("body.quality", "invalid", "Not a quality preset."));
    }
    let title = app
        .catalog
        .title(&input.content_id)
        .filter(|t| super::browse::visible(t, owner.viewer.child))
        .ok_or_else(|| Problem::not_found("No such title."))?;
    if input.series {
        if title.kind != Kind::Series {
            return Err(Problem::validation("body.content_id", "invalid", "Not a series."));
        }
        let batch_id = input.batch_id.as_deref().ok_or_else(Problem::malformed)?;
        if input.episode_id.is_some() || input.expected_revision.is_some() {
            return Err(Problem::malformed());
        }
        let episodes: Vec<(String, String)> = title
            .episodes()
            .filter(|(s, _)| input.season_number.is_none_or(|n| n == s.number))
            .filter_map(|(s, n)| {
                let id = episode_id(title, s.number, n);
                app.catalog.find(&id).and_then(Node::file_id).map(|file| (id, file))
            })
            .collect();
        if episodes.is_empty() {
            return Err(Problem::not_found("No downloadable episode."));
        }
        let filter = format!("batch:{batch_id}:{}:{:?}", input.content_id, input.season_number);
        let window = paginate(episodes, &params, &LIST, &filter)?;
        let page = window.info();
        let items: Vec<Value> = window
            .items
            .into_iter()
            .map(|(episode, file_id)| {
                // An entry the device already has keeps its bytes and its status.
                let kept = owner.rows(&app).into_iter().find(|r| r.episode_id.as_ref() == Some(&episode));
                let row = kept.unwrap_or_else(|| {
                    let mut row = new_row(&app, &owner, quality, &input.content_id);
                    row.episode_id = Some(episode);
                    row.file_id = file_id;
                    row.batch_id = Some(batch_id.to_owned());
                    app.store().downloads.push(row.clone());
                    row
                });
                entry(&app, &row)
            })
            .collect();
        return Ok(created(&items, Some(batch_id), &page));
    }

    let node = match (&input.episode_id, title.kind) {
        (Some(id), Kind::Series) => app.catalog.find(id).filter(|n| n.title().id == title.id),
        (None, Kind::Movie) => app.catalog.find(&title.id),
        (None, Kind::Series) => {
            return Err(Problem::validation("body.episode_id", "required", "Name an episode, or ask for the series."));
        }
        (Some(_), Kind::Movie) => None,
    };
    let node = node.ok_or_else(|| Problem::not_found("No such episode."))?;
    let file_id = node.file_id().ok_or_else(|| Problem::not_found("No file to download."))?;
    if input.media_file_id.as_ref().is_some_and(|wanted| *wanted != file_id) {
        return Err(Problem::not_found("That file is not a version of this title."));
    }
    let existing =
        owner.rows(&app).into_iter().find(|r| r.content_id == input.content_id && r.episode_id == input.episode_id);
    let replaced = match (&owner.device, input.expected_revision) {
        (None, None) => None,
        (None, Some(_)) | (Some(_), None) => return Err(Problem::malformed()),
        (Some(_), Some(0)) if existing.is_none() => None,
        (Some(_), Some(revision)) => {
            let row = existing.filter(|r| {
                revision > 0 && r.revision == revision && input.expected_download_id.as_ref() == Some(&r.id)
            });
            Some(row.ok_or_else(|| Problem::conflict("The entry is not the one expected."))?)
        }
    };
    let mut row = new_row(&app, &owner, quality, &input.content_id);
    row.episode_id = input.episode_id;
    row.file_id = file_id;
    if let Some(old) = replaced {
        row.id = old.id;
        row.revision = old.revision + 1;
        app.store().downloads.retain(|r| r.id != row.id);
    }
    app.store().downloads.push(row.clone());
    Ok(created(&[entry(&app, &row)], None, &json!({ "has_more": false })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    status: String,
    updated_at: Timestamp,
    revision: u32,
}

/// The device says where its copy stands. Older events change nothing.
async fn report(
    State(app): Shared,
    owner: Owner,
    Path(id): Path<String>,
    Payload(input): Payload<Report>,
) -> Result<Json<Value>, Problem> {
    owner.require_device()?;
    let status = match input.status.as_str() {
        "downloading" => "downloading",
        "completed" => "completed",
        _ => return Err(Problem::validation("body.status", "invalid", "downloading or completed.")),
    };
    if input.updated_at.duration_since(Timestamp::now()) > SignedDuration::from_mins(2) {
        return Err(Problem::malformed());
    }
    let mut row = owner.row(&app, &id)?;
    if row.revision != input.revision {
        return Err(Problem::conflict("The entry was replaced."));
    }
    if preparing(&row) && status == "downloading" {
        return Err(Problem::not_found("The download is not ready."));
    }
    if row.status_event_at.is_none_or(|at| input.updated_at > at) {
        row.status = status;
        row.status_event_at = Some(input.updated_at);
        row.completed_at = (status == "completed").then_some(input.updated_at);
        if let Some(kept) = app.store().downloads.iter_mut().find(|r| r.id == id) {
            *kept = row.clone();
        }
    }
    Ok(Json(entry(&app, &row)))
}

async fn remove(State(app): Shared, owner: Owner, Path(id): Path<String>) -> Result<StatusCode, Problem> {
    owner.row(&app, &id)?;
    app.store().downloads.retain(|r| r.id != id);
    Ok(NO_CONTENT)
}

/// GET and HEAD, with ranges for a transfer that resumes.
async fn file(
    State(app): Shared,
    owner: Owner,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, Problem> {
    let row = owner.row(&app, &id)?;
    if preparing(&row) {
        return Err(Problem::conflict("The download is still being prepared."));
    }
    let node = node(&app, &row)?;
    let mut response = serve_file(&app.media.path(node.media_name()), "video/x-matroska", &headers).await?;
    let name = format!("attachment; filename=\"{}.mkv\"", node.id().replace(':', "-"));
    if let Ok(value) = HeaderValue::from_str(&name) {
        response.headers_mut().insert(header::CONTENT_DISPOSITION, value);
    }
    Ok(response)
}

fn artwork_link(row: &Download, kind: &str) -> String {
    format!("/api/v2/downloads/{}/artwork/{kind}", row.id)
}

/// `DownloadManifest`: everything the player needs without the server, and no expiring link.
fn manifest_of(app: &App, row: &Download) -> Result<Value, Problem> {
    let node = node(app, row)?;
    let title = node.title();
    let version = card::version(app, node).ok_or_else(|| Problem::not_found("No such file."))?;
    let size = app.media.size(node.media_name());
    let marker = |name: &str| version.get(name).cloned().unwrap_or(Value::Null);
    let segments: Vec<Value> = ["intro", "credits"]
        .iter()
        .filter_map(|&kind| {
            let range = version.get(kind)?;
            Some(json!({ "kind": kind, "start_seconds": range["start"], "end_seconds": range["end"] }))
        })
        .collect();
    let chapters: Vec<Value> = version["chapters"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            json!({
                "index": c["index"],
                "title": c["title"],
                "start_seconds": c["start_seconds"],
                "end_seconds": c["end_seconds"],
            })
        })
        .collect();
    let subtitle_list: Vec<Value> = subtitles::tracks(app, &row.file_id)
        .into_iter()
        .enumerate()
        .map(|(index, (language, label, source))| {
            let size = subtitles::srt(&language, app.duration_of(node)).len();
            json!({
                "fetch_url": format!("/api/v2/downloads/{}/subtitles/{source}:{index}", row.id),
                "language": language,
                "title": label,
                "format": "srt",
                "external": source == "external",
                "forced": false,
                "hearing_impaired": false,
                "file_size": size,
            })
        })
        .collect();
    let (episode, season_number, episode_number, name) = match node {
        Node::Episode(_, season, number) => {
            let name = usize::try_from(number).ok().and_then(|n| season.episodes.get(n.saturating_sub(1)));
            (true, Some(season.number), Some(number), name.cloned().unwrap_or_default())
        }
        _ => (false, None, None, title.title.clone()),
    };
    let picture = |kind: ArtKind| title.art.then(|| app.art.thumbhash(kind, &title.id));
    let hevc = node.media_name().contains("hevc");
    let mut out = json!({
        "manifest_version": 1,
        "download_id": row.id,
        "revision": row.revision,
        "generated_at": stamp(Timestamp::now()),
        "content_id": row.content_id,
        "episode_id": row.episode_id,
        "media_file_id": row.file_id,
        "type": if episode { "episode" } else { "movie" },
        "title": name,
        "year": title.year,
        "overview": (!title.overview.is_empty()).then_some(&title.overview),
        "runtime": node.minutes(),
        "content_rating": title.age,
        "genres": title.genres,
        "series_id": episode.then_some(&title.id),
        "series_title": episode.then_some(&title.title),
        "season_number": season_number,
        "episode_number": episode_number,
        "poster_thumbhash": picture(ArtKind::Poster),
        "backdrop_thumbhash": picture(ArtKind::Backdrop),
        "series_poster_thumbhash": episode.then(|| picture(ArtKind::Poster)),
    });
    // In two halves: one `json!` this long overruns the macro recursion limit.
    let media = json!({
        "container": "mkv",
        "codec_video": if hevc { "hevc" } else { "h264" },
        "codec_audio": "",
        "resolution": "2160p",
        "hdr": false,
        "duration_seconds": app.duration_of(node).round() as u64,
        "file_size": size,
        "quality": row.quality,
        "effective_quality": row.quality,
        "delivery_format": if row.quality == "original" { "original" } else { "transcode" },
        "target_bitrate_kbps": PRESETS.iter().find(|p| p.0 == row.quality).map_or(0, |p| p.1),
        "audio_tracks": [],
        "subtitles": subtitle_list,
        "chapters": chapters,
        "intro": marker("intro"),
        "credits": marker("credits"),
        "marker_segments": segments,
        "integrity": { "expected_bytes": size, "metadata_etag": format!("{:016x}", crate::art::hash(&row.file_id)) },
        "stable_identity": compact(json!({
            "stable_type": if episode { "episode" } else { "movie" },
            "season": season_number,
            "episode": episode_number,
            "provider_ids": (!episode).then(|| json!({ "tmdb": title.tmdb_id.to_string() })),
            "series_provider_ids": episode.then(|| json!({ "tmdb": title.tmdb_id.to_string() })),
        })),
    });
    if let (Some(all), Value::Object(more)) = (out.as_object_mut(), media) {
        all.extend(more);
    }
    out["artwork_urls"] = json!({
        "poster": title.art.then(|| artwork_link(row, "poster")),
        "backdrop": title.art.then(|| artwork_link(row, "backdrop")),
        "logo": title.art.then(|| artwork_link(row, "logo")),
        "series_poster": (episode && title.art).then(|| artwork_link(row, "series_poster")),
    });
    Ok(compact(out))
}

async fn manifest(State(app): Shared, owner: Owner, Path(id): Path<String>) -> Result<Json<Value>, Problem> {
    owner.require_device()?;
    let row = owner.row(&app, &id)?;
    if preparing(&row) {
        return Err(Problem::conflict("The download is still being prepared."));
    }
    manifest_of(&app, &row).map(Json)
}

async fn batch(
    State(app): Shared,
    owner: Owner,
    params: Params,
    Path(batch_id): Path<String>,
) -> Result<Json<Value>, Problem> {
    owner.require_device()?;
    let rows: Vec<Download> =
        owner.rows(&app).into_iter().filter(|r| r.batch_id.as_ref() == Some(&batch_id) && !preparing(r)).collect();
    let filter = format!("manifests:{batch_id}:{:?}", owner.device);
    let window = paginate(rows, &params, &MANIFESTS, &filter)?;
    let page = window.info();
    let items = window.items.iter().map(|row| manifest_of(&app, row)).collect::<Result<Vec<_>, _>>()?;
    Ok(Json(json!({ "items": items, "skipped": [], "page": page })))
}

async fn subtitle(
    State(app): Shared,
    owner: Owner,
    Path((id, reference)): Path<(String, String)>,
) -> Result<Response, Problem> {
    owner.require_device()?;
    let row = owner.row(&app, &id)?;
    let index: usize = reference
        .split_once(':')
        .and_then(|(source, index)| ["external", "downloaded"].contains(&source).then(|| index.parse().ok())?)
        .ok_or_else(Problem::malformed)?;
    let language = subtitles::language_of(&app, &row.file_id, index);
    let language = language.ok_or_else(|| Problem::not_found("No such subtitle."))?;
    let text = subtitles::srt(&language, app.duration_of(node(&app, &row)?));
    Ok(([(header::CONTENT_TYPE, "application/x-subrip; charset=utf-8")], text).into_response())
}

/// The bytes themselves, behind the same credentials: what offline artwork is cached from.
async fn artwork(
    State(app): Shared,
    owner: Owner,
    Path((id, kind)): Path<(String, String)>,
) -> Result<Response, Problem> {
    owner.require_device()?;
    let row = owner.row(&app, &id)?;
    let title = node(&app, &row)?.title();
    let missing = || Problem::not_found("No such picture.");
    let (art, width) = match kind.as_str() {
        "poster" => (ArtKind::Poster, 500),
        "series_poster" if title.kind == Kind::Series => (ArtKind::Poster, 500),
        "backdrop" => (ArtKind::Backdrop, 1280),
        "logo" => (ArtKind::Logo, 500),
        _ => return Err(missing()),
    };
    if !title.art {
        return Err(missing());
    }
    let bytes = app.art.get(art, &title.id, width).await.ok_or_else(Problem::internal)?;
    let content_type = if art.extension() == "png" { "image/png" } else { "image/jpeg" };
    Ok(([(header::CONTENT_TYPE, content_type)], bytes).into_response())
}
