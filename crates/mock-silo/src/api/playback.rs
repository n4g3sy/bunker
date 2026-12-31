//! Playback protocol v3: the client states what it can do, the server decides. The mock converts
//! nothing: a lower quality is the file as it is, or a smaller one put next to it.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Routes, Shared, subtitles};
use crate::art::hash;
use crate::auth::{Account, Viewer, sign};
use crate::card::compact;
use crate::data::{Node, is_small};
use crate::media::serve_file;
use crate::page::{Params, Payload};
use crate::problem::Problem;
use crate::state::{App, PlaySession, PlaybackMode, Sample};

pub(super) const INSTALLATION_ID: &str = "7d6c1f0e-mock-4a51-9c3e-000000000001";

/// Below this share of the runtime the server keeps no resume position.
const MIN_RESUME: f64 = 0.05;

const FEATURES: [&str; 10] = [
    "playback_plan_v3",
    "neutral_playback_v3_contract_v1",
    "header_authenticated_media_v1",
    "subrip_sidecar_v1",
    "plan_source_duration_v1",
    "seek_reanchor_v1",
    "sequenced_progress_v1",
    "marker_segments_v1",
    "trickplay_v1",
    "plan_active_quality_v1",
];

pub(super) fn routes() -> Routes {
    Routes::new()
        .route("/playback/capabilities", get(capabilities))
        .route("/playback/start", post(start))
        .route("/playback/route-events", post(route_event))
        .route("/playback/{session}/progress", post(progress))
        .route("/playback/{session}/replan", post(replan))
        .route("/playback/{session}", axum::routing::delete(stop))
        .route("/stream/{session}", get(stream))
        .route("/stream/{session}/subtitles/{track}", get(subtitle))
}

async fn capabilities(_viewer: Viewer) -> Json<Value> {
    Json(json!({
        "installation_id": INSTALLATION_ID,
        "revision": "1",
        "state": "available",
        "allowed": true,
        "protocol_versions": [3],
        "features": FEATURES,
        "deliveries": [
            "original_http",
            "server_remux_progressive",
            "server_remux_hls",
            "server_transcode_hls",
        ],
    }))
}

fn check_installation(installation_id: &str) -> Result<(), Problem> {
    if installation_id == INSTALLATION_ID {
        Ok(())
    } else {
        Err(Problem::new(
            StatusCode::CONFLICT,
            "installation_changed",
            "Playback installation changed",
            "installation_id is not this server's.",
        ))
    }
}

fn check_version(version: i64) -> Result<(), Problem> {
    if version == 3 {
        Ok(())
    } else {
        Err(Problem::validation("body.protocol_version", "invalid", "protocol_version must be 3."))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StartInput {
    allow_alternate_versions: Option<bool>,
    audio_track_id: Option<String>,
    audio_track_index: Option<i64>,
    bandwidth_cap_kbps: Option<i64>,
    bandwidth_estimate_kbps: Option<i64>,
    bandwidth_estimate_source: Option<String>,
    client_capabilities: Value,
    client_features: Vec<String>,
    client_playback_context: Value,
    file_id: String,
    installation_id: String,
    learned_limit: Option<String>,
    media_transport: Option<String>,
    metered: Option<bool>,
    observed_throughput_kbps: Option<i64>,
    origin: Option<String>,
    playback_attempt_id: String,
    profile_id: String,
    progress_persistence: Option<String>,
    protocol_version: i64,
    quality_preference: String,
    start_position: Option<f64>,
    subtitle_fidelity_preference: String,
    subtitle_track_id: Option<String>,
    subtitle_track_index: Option<i64>,
    watch_party_preparation: Option<Value>,
}

/// What a plan is built from.
struct Request<'a> {
    session: &'a str,
    node: Node<'a>,
    number: u32,
    position: f64,
    audio: Option<i64>,
    subtitle: Option<usize>,
    features: &'a [String],
    mode: PlaybackMode,
    /// One of the versions of the film.
    file: &'a str,
    /// What the client asked for: auto, or a label of the menu.
    quality: &'a str,
}

/// The menu of the server: label, name, lines and kilobits per second.
const RUNGS: [(&str, &str, u32, u64); 12] = [
    ("2160p-high", "4K High", 2160, 40_000),
    ("2160p-medium", "4K Medium", 2160, 20_000),
    ("2160p-low", "4K Low", 2160, 10_000),
    ("1080p-high", "1080p High", 1080, 10_000),
    ("1080p-medium", "1080p Medium", 1080, 6000),
    ("1080p-low", "1080p Low", 1080, 3000),
    ("720p-high", "720p High", 720, 4000),
    ("720p-medium", "720p Medium", 720, 2000),
    ("720p-low", "720p Low", 720, 1500),
    ("480p", "480p", 480, 1500),
    ("480p-low", "480p Low", 480, 800),
    ("360p", "360p", 360, 300),
];

/// The conversion a wish leads to. None for the source: it was asked for, or it is no larger.
fn rung(quality: &str, height: u32, bitrate: u64) -> Option<(&'static str, u32, u64)> {
    // A stored preference only names a height.
    let label = match quality {
        "1080p" => "1080p-medium",
        "720p" => "720p-medium",
        other => other,
    };
    let useful = |rung: &&(&str, &str, u32, u64)| rung.2 < height || rung.2 == height && rung.3 < bitrate;
    RUNGS
        .iter()
        .filter(useful)
        .find(|rung| rung.0 == label)
        .map(|&(label, _, height, bitrate)| (label, height, bitrate))
}

/// The lines of the picture that is sent, when they are not those of the file.
fn sent_height(plan: &Value) -> Option<u32> {
    let height = |of: &str| plan[of]["height"].as_u64();
    let sent = height("effective_recipe").filter(|h| *h != 2160)?;
    u32::try_from(sent).ok()
}

fn plan(app: &App, request: &Request<'_>) -> Value {
    let Request { session, node, number, position, .. } = *request;
    let file_id = request.file;
    let small = is_small(file_id);
    let name = node.media_name();
    let duration = app.duration_of(node);
    let hevc = name.contains("hevc") && !small;
    let (width, height) = if small { (1920, 1080) } else { (3840, 2160) };
    let codec = if hevc { "hevc" } else { "h264" };
    let header_auth = request.features.iter().any(|f| f == "header_authenticated_media_v1");
    // Without header authentication the server signs the credential into the URL.
    let url = if header_auth {
        format!("/api/v2/stream/{session}")
    } else {
        format!("/api/v2/stream/{session}?st={}", sign(&format!("mst.{session}")))
    };
    let inventory = subtitles::inventory(app, file_id, session, request.features);
    let selected = request.subtitle.and_then(|index| inventory.get(index).map(|item| (index, item)));
    let subtitle = match selected {
        Some((_, item)) => {
            let srt = request.features.iter().any(|f| f == "subrip_sidecar_v1");
            json!({
                "mode": "render",
                "track_id": item["track_id"],
                "artifact": {
                    "url": item["url"],
                    "format": if srt { "srt" } else { "webvtt" },
                    "mime_type": if srt { "application/x-subrip" } else { "text/vtt" },
                    "timing_origin_seconds": 0.0,
                },
                "inventory": inventory,
            })
        }
        None => json!({ "mode": "off", "inventory": inventory }),
    };
    let mut selected_tracks = json!({});
    if let Some(index) = request.audio {
        selected_tracks["audio"] = json!({ "id": format!("audio:{index}"), "index": index });
    }
    if let Some((index, item)) = selected {
        selected_tracks["subtitle"] = json!({ "id": item["track_id"], "index": index });
    }
    let bitrate = (app.media.size(name) as f64 * 8.0 / duration.max(1.0) / 1000.0) as u64 / if small { 4 } else { 1 };
    let lower = rung(request.quality, height, bitrate);
    let (delivery, reason, transformations) = if lower.is_some() {
        (
            "server_transcode_hls",
            "quality_fixed_rung",
            json!([{
                "name": "video_to_h264",
                "executor": "server",
                "recipe_version": "2",
                "validated_claims": ["h264_decode"],
            }]),
        )
    } else if request.mode == PlaybackMode::Transcode {
        (
            "server_remux_progressive",
            "container_remux_required",
            json!([{
                "name": "audio_to_aac",
                "executor": "server",
                "recipe_version": "4",
                "validated_claims": ["audio_decode"],
            }]),
        )
    } else {
        ("original_http", "validated_original_playback", json!([]))
    };
    let sent = lower.map_or((width, height, bitrate), |(_, h, kbps)| (h * 16 / 9, h, kbps));
    let useful = |r: &&(&str, &str, u32, u64)| rung(r.0, height, bitrate).is_some();
    let menu: Vec<Value> = RUNGS
        .iter()
        .filter(useful)
        .map(|&(label, name, height, kbps)| {
            json!({
                "label": label,
                "display_name": name,
                "height": height,
                "bitrate_kbps": kbps,
                "preserves_source": false,
            })
        })
        .collect();
    let id = hash(&format!("{session}/{number}/{delivery}/{}", sent.1));
    compact(json!({
        "protocol_version": 3,
        "plan_id": format!("plan:{id:016x}{id:016x}"),
        "plan_attempt_key": format!("v3:{:016x}", hash(&format!("key{id}"))),
        "session_id": session,
        "delivery": delivery,
        "media_transport": "regular",
        "stream": {
            "url": url,
            "protocol": "http_progressive",
            "container": "mkv",
            "mime_type": "video/x-matroska",
            "headers": {},
            "header_refresh": "none",
        },
        "timeline": {
            "source_start_seconds": position,
            "stream_origin_seconds": 0.0,
            "player_start_seconds": position,
            "timeline_offset_seconds": 0.0,
            "can_seek_anywhere": true,
            "seek_restoration": "player_position",
        },
        "selected_tracks": selected_tracks,
        "effective_recipe": {
            "video_codec": if lower.is_some() { "h264" } else { codec },
            "width": sent.0,
            "height": sent.1,
            "frame_rate": 24.0,
            "bitrate_kbps": sent.2,
            "dynamic_range": "sdr",
        },
        "claims": {
            "video": { "hdr10": false, "hdr10_plus": false, "hlg": false, "dolby_vision": false },
            "audio": { "passthrough": false, "atmos_preserved": false },
            "subtitles": {
                "ass_styling_preserved": false,
                "bitmap_overlay": false,
                "bitmap_sidecar": false,
            },
        },
        "subtitle": subtitle,
        "transformations": transformations,
        "applied_quirks": [],
        "runtime_corrections": [],
        "available_qualities": menu,
        "active_quality": lower.map(|r| r.0),
        "degradation_warnings": [],
        "decision_reason": reason,
        "requested_media_file_id": file_id,
        "effective_media_file_id": file_id,
        "source": {
            "media_file_id": file_id,
            "duration_seconds": duration,
            "container": "mkv",
            "video_codec": codec,
            "video_profile": if hevc { "main 10" } else { "high" },
            "bit_depth": if hevc { 10 } else { 8 },
            "width": width,
            "height": height,
            "frame_rate": 24.0,
            "bitrate_kbps": bitrate,
            "dynamic_range": "sdr",
            "hdr10_plus": false,
            "dv_enhancement_layer": "none",
        },
        "subtitle_fidelity_policy": "allow_simplified_rendering",
    }))
}

fn playable(session: &str, plan: Value) -> Value {
    json!({
        "protocol_version": 3,
        "server_features": FEATURES,
        "outcome": "playable",
        "session_id": session,
        "playback_plan": plan,
    })
}

fn refusal() -> Value {
    refused("transcoding_disabled", "This file needs a conversion the server has turned off.", false)
}

fn refused(reason: &str, message: &str, retryable: bool) -> Value {
    json!({
        "protocol_version": 3,
        "server_features": FEATURES,
        "outcome": "adaptation_unavailable",
        "terminal": {
            "reason": reason,
            "message": message,
            "retryable": retryable,
        },
    })
}

/// The subtitle track a request selects, by identifier or position.
fn subtitle_choice(id: Option<&str>, index: Option<i64>) -> Option<usize> {
    id.and_then(|id| id.rsplit(':').next()?.parse().ok()).or_else(|| usize::try_from(index?).ok())
}

async fn start(
    State(app): Shared,
    viewer: Viewer,
    Payload(input): Payload<StartInput>,
) -> Result<(StatusCode, Json<Value>), Problem> {
    check_version(input.protocol_version)?;
    check_installation(&input.installation_id)?;
    if input.profile_id != viewer.profile {
        return Err(Problem::validation("body.profile_id", "invalid", "profile_id disagrees with X-Profile-Id."));
    }
    for evidence in ["video_evidence", "audio_evidence"] {
        if !input.client_capabilities[evidence].is_string() {
            return Err(Problem::validation(
                &format!("body.client_capabilities.{evidence}"),
                "required",
                "The capability evidence marker is required.",
            ));
        }
    }
    let node = app
        .catalog
        .find_file(&input.file_id)
        .filter(|n| super::browse::visible(n.title(), viewer.child))
        .ok_or_else(|| Problem::not_found("No such file."))?;
    let request = hash(&serde_json::to_string(&input).unwrap_or_default());
    let mode = app.switches().playback;
    let saved = app
        .store()
        .profile(&viewer.profile)
        .progress
        .get(&node.id())
        .filter(|p| !p.completed)
        .map_or(0.0, |p| p.position);
    let mut store = app.store();
    if let Some(known) =
        store.playback.values().find(|s| s.attempt_id == input.playback_attempt_id && s.profile == viewer.profile)
    {
        if known.request == request {
            return Ok((StatusCode::CREATED, Json(known.decision.clone())));
        }
        return Err(Problem::new(
            StatusCode::CONFLICT,
            "idempotency_conflict",
            "Idempotency conflict",
            "This playback_attempt_id was used for a different request.",
        ));
    }
    if mode == PlaybackMode::Busy {
        let busy = refused("stream_limit_reached", "Too many streams are open.", true);
        return Ok((StatusCode::CREATED, Json(busy)));
    }
    if mode == PlaybackMode::Refuse {
        // A refusal is a decision, not an HTTP error.
        return Ok((StatusCode::CREATED, Json(refusal())));
    }
    let serial = store.next_serial();
    let session = format!("{:08x}-0000-4000-8000-{serial:012x}", hash(&input.playback_attempt_id) as u32);
    drop(store);
    let started_at = input.start_position.unwrap_or(saved);
    let decision = playable(
        &session,
        plan(
            &app,
            &Request {
                session: &session,
                node,
                number: 1,
                position: started_at,
                audio: input.audio_track_index,
                subtitle: subtitle_choice(input.subtitle_track_id.as_deref(), input.subtitle_track_index),
                features: &input.client_features,
                mode,
                file: &input.file_id,
                quality: &input.quality_preference,
            },
        ),
    );
    app.store().playback.insert(
        session,
        PlaySession {
            profile: viewer.profile,
            attempt_id: input.playback_attempt_id,
            request,
            content_id: node.id(),
            file_id: input.file_id,
            client_features: input.client_features,
            persist: input.progress_persistence.as_deref() != Some("client"),
            started_at,
            plan_number: 1,
            decision: decision.clone(),
            replans: HashMap::new(),
            sample: None,
            stopped: None,
            broken: mode == PlaybackMode::FailThenRepair,
            height: sent_height(&decision["playback_plan"]),
        },
    );
    Ok((StatusCode::CREATED, Json(decision)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code, reason = "accepted as the server does, not all of it matters")]
struct ReplanInput {
    attempt_count: i64,
    attempted_plan_keys: Vec<String>,
    bandwidth_cap_kbps: Option<i64>,
    bandwidth_estimate_kbps: Option<i64>,
    bandwidth_estimate_source: Option<String>,
    client_capabilities: Value,
    client_features: Option<Vec<String>>,
    client_playback_context: Value,
    failed_plan_id: String,
    failure: Option<Value>,
    installation_id: String,
    learned_limit: Option<String>,
    local_mutations: Option<Vec<String>>,
    media_transport: Option<String>,
    metered: Option<bool>,
    observed_throughput_kbps: Option<i64>,
    operation: Option<String>,
    plan_attempt_id: String,
    plan_attempt_key: String,
    playback_attempt_id: String,
    position_seconds: f64,
    protocol_version: i64,
    quality_preference: String,
    replan_request_id: String,
    selected_tracks: Value,
}

/// The session of this profile that has not ended.
fn open_session<'a>(
    sessions: &'a mut HashMap<String, PlaySession>,
    id: &str,
    profile: &str,
) -> Result<&'a mut PlaySession, Problem> {
    let session = sessions.get_mut(id).ok_or_else(|| Problem::not_found("No such playback session."))?;
    if session.profile != profile {
        return Err(Problem::permission_denied("The session belongs to another profile."));
    }
    if session.stopped.is_some() {
        return Err(Problem::not_found("The playback session has ended."));
    }
    Ok(session)
}

async fn replan(
    State(app): Shared,
    viewer: Viewer,
    Path(id): Path<String>,
    Payload(input): Payload<ReplanInput>,
) -> Result<Json<Value>, Problem> {
    check_version(input.protocol_version)?;
    check_installation(&input.installation_id)?;
    let operation = input.operation.as_deref().unwrap_or("failure_recovery");
    if matches!(operation, "failure_recovery" | "seek_failure_recovery")
        && input.failure.as_ref().is_none_or(|f| !f["classification"].is_string())
    {
        return Err(Problem::validation(
            "body.failure.classification",
            "required",
            "A failure recovery says what failed.",
        ));
    }
    if operation == "quality_change" && input.quality_preference.is_empty() {
        return Err(Problem::validation("body.quality_preference", "required", "A quality change names the quality."));
    }
    let mode = app.switches().playback;
    if mode == PlaybackMode::RefuseQuality && input.quality_preference != "auto" {
        // The session goes on with the plan it has.
        return Ok(Json(refusal()));
    }
    let (file_id, number, features) = {
        let mut store = app.store();
        let session = open_session(&mut store.playback, &id, &viewer.profile)?;
        if let Some(replayed) = session.replans.get(&input.replan_request_id) {
            return Ok(Json(replayed.clone()));
        }
        if session.attempt_id != input.playback_attempt_id
            || session.decision["playback_plan"]["plan_id"] != input.failed_plan_id.as_str()
        {
            return Err(Problem::conflict("failed_plan_id is not the session's current plan."));
        }
        let features = input.client_features.clone().unwrap_or_else(|| session.client_features.clone());
        (session.file_id.clone(), session.plan_number + 1, features)
    };
    let node = app.catalog.find_file(&file_id).ok_or_else(|| Problem::not_found("No such file."))?;
    let subtitle = &input.selected_tracks["subtitle"];
    let decision = playable(
        &id,
        plan(
            &app,
            &Request {
                session: &id,
                node,
                number,
                position: input.position_seconds,
                audio: input.selected_tracks["audio"]["index"].as_i64(),
                subtitle: subtitle_choice(subtitle["id"].as_str(), subtitle["index"].as_i64()),
                features: &features,
                mode,
                file: &file_id,
                quality: &input.quality_preference,
            },
        ),
    );
    let mut store = app.store();
    let session = open_session(&mut store.playback, &id, &viewer.profile)?;
    session.plan_number = number;
    session.client_features = features;
    session.decision = decision.clone();
    session.broken = false;
    session.height = sent_height(&decision["playback_plan"]);
    session.replans.insert(input.replan_request_id, decision.clone());
    Ok(Json(decision))
}

/// Keeps a sample, saving the resume position unless the client does that itself.
fn apply(app: &App, id: &str, profile: &str, sample: Sample) -> Result<&'static str, Problem> {
    let mut store = app.store();
    let session = open_session(&mut store.playback, id, profile)?;
    if let Some(last) = session.sample {
        if sample.sequence < last.sequence {
            return Ok("stale_sample");
        }
        if sample.sequence == last.sequence {
            return if sample == last {
                Ok("replayed")
            } else {
                Err(Problem::new(
                    StatusCode::CONFLICT,
                    "progress_conflict",
                    "Playback progress conflict",
                    "This sequence already carried another sample.",
                ))
            };
        }
    }
    session.sample = Some(sample);
    // Nobody goes back to the start: it says nothing, and leaves what is known.
    if session.persist && sample.position > 0.0 {
        let content_id = session.content_id.clone();
        if let Some(node) = app.catalog.find(&content_id) {
            let duration = app.duration_of(node);
            store.profile(profile).record(&content_id, sample.position, duration, jiff::Timestamp::now());
            app.user_changed(profile, &content_id, "progress", json!({}));
        }
    }
    Ok("applied")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProgressInput {
    installation_id: String,
    is_paused: bool,
    position: f64,
    sequence: i64,
}

async fn progress(
    State(app): Shared,
    viewer: Viewer,
    Path(id): Path<String>,
    Payload(input): Payload<ProgressInput>,
) -> Result<Json<Value>, Problem> {
    check_installation(&input.installation_id)?;
    if input.sequence < 1 {
        return Err(Problem::validation("body.sequence", "invalid", "sequence is a positive number."));
    }
    let sample = Sample { sequence: input.sequence, position: input.position, is_paused: input.is_paused };
    let outcome = apply(&app, &id, &viewer.profile, sample)?;
    let accepted = app.store().playback.get(&id).and_then(|s| s.sample);
    Ok(Json(json!({ "outcome": outcome, "accepted": accepted })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StopInput {
    installation_id: String,
    is_paused: Option<bool>,
    position: Option<f64>,
    sequence: Option<i64>,
    stop_id: String,
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) }
        })
}

async fn stop(
    State(app): Shared,
    viewer: Viewer,
    Path(id): Path<String>,
    Payload(input): Payload<StopInput>,
) -> Result<Json<Value>, Problem> {
    check_installation(&input.installation_id)?;
    if !is_uuid(&input.stop_id) {
        return Err(Problem::validation("body.stop_id", "invalid", "stop_id is a canonical UUID."));
    }
    if input.sequence.is_some() != input.position.is_some() {
        return Err(Problem::validation("body.position", "invalid", "sequence and position go together."));
    }
    // Every stop after the first one gets the same receipt.
    if let Some(mut receipt) =
        app.store().playback.get(&id).filter(|s| s.profile == viewer.profile).and_then(|s| s.stopped.clone())
    {
        receipt["outcome"] = json!("replayed");
        return Ok(Json(receipt));
    }
    if let Some((sequence, position)) = input.sequence.zip(input.position) {
        let sample = Sample { sequence, position, is_paused: input.is_paused.unwrap_or(false) };
        apply(&app, &id, &viewer.profile, sample)?;
    }
    let mut store = app.store();
    let history = store.next_serial();
    let session = open_session(&mut store.playback, &id, &viewer.profile)?;
    let receipt = compact(json!({
        "outcome": "stopped",
        "stop_id": input.stop_id,
        "accepted": session.sample,
        "history_id": session.sample.map(|_| format!("history-{history}")),
    }));
    session.stopped = Some(receipt.clone());
    if session.persist {
        let content_id = session.content_id.clone();
        let (reported, started_at) = (session.sample, session.started_at);
        // The real server keeps where a session started even when nothing was ever
        // reported, as long as that is far enough in to be resumed.
        let duration = app.catalog.find(&content_id).map_or(0.0, |node| app.duration_of(node));
        let kept_start = reported.is_none() && duration > 0.0 && started_at >= duration * MIN_RESUME;
        if kept_start {
            store.profile(&viewer.profile).record(&content_id, started_at, duration, jiff::Timestamp::now());
        }
        // A session that ends at its start leaves no trace.
        if reported.is_some_and(|s| s.position > 0.0) || kept_start {
            store.profile(&viewer.profile).watched(&content_id, "playback");
            app.user_changed(&viewer.profile, &content_id, "progress", json!({ "playback_stopped": true }));
        }
    }
    Ok(Json(receipt))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code, reason = "diagnostics are accepted and dropped")]
struct RouteEvent {
    applied_quirk_ids: Option<Vec<String>>,
    diagnostics: HashMap<String, String>,
    event: String,
    event_id: String,
    failure_classification: Option<String>,
    fallback_reason: Option<String>,
    installation_id: String,
    output_context_id: Option<String>,
    plan_attempt_id: Option<String>,
    plan_attempt_key: Option<String>,
    plan_id: Option<String>,
    playback_attempt_id: String,
    protocol_version: i64,
    quirk_registry_revision: Option<String>,
    session_id: Option<String>,
}

async fn route_event(
    State(app): Shared,
    viewer: Viewer,
    Payload(input): Payload<RouteEvent>,
) -> Result<(StatusCode, Json<Value>), Problem> {
    check_version(input.protocol_version)?;
    check_installation(&input.installation_id)?;
    if !is_uuid(&input.event_id) {
        return Err(Problem::validation("body.event_id", "invalid", "event_id is a canonical UUID."));
    }
    let unknown = input
        .session_id
        .as_deref()
        .is_some_and(|id| app.store().playback.get(id).is_none_or(|s| s.profile != viewer.profile));
    if unknown {
        return Err(Problem::permission_denied("Not your playback session."));
    }
    Ok((StatusCode::ACCEPTED, Json(json!({ "event_id": input.event_id, "outcome": "accepted" }))))
}

struct Media {
    file: String,
    broken: bool,
    /// Subtitles go out as SubRip.
    srt: bool,
    height: Option<u32>,
}

/// The file behind a media request: authorised by the signed `st` or by the bearer token.
fn media_of(app: &App, account: Result<Account, Problem>, params: &Params, id: &str) -> Result<Media, Problem> {
    if params.get("st") != Some(sign(&format!("mst.{id}")).as_str()) {
        account?;
    }
    let store = app.store();
    let session = store.playback.get(id).ok_or_else(|| Problem::not_found("No such playback session."))?;
    if session.stopped.is_some() {
        return Err(Problem::new(
            StatusCode::GONE,
            "playback_session_ended",
            "Playback session ended",
            "The playback session has ended.",
        ));
    }
    let srt = session.client_features.iter().any(|f| f == "subrip_sidecar_v1");
    Ok(Media { file: session.file_id.clone(), broken: session.broken, srt, height: session.height })
}

async fn stream(
    State(app): Shared,
    account: Result<Account, Problem>,
    params: Params,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, Problem> {
    let media = media_of(&app, account, &params, &id)?;
    if media.broken {
        return Err(Problem::internal());
    }
    let node = app.catalog.find_file(&media.file).ok_or_else(|| Problem::not_found("No such file."))?;
    let path = match media.height {
        Some(height) => app.media.at_height(node.media_name(), height),
        None => app.media.path(node.media_name()),
    };
    serve_file(&path, "video/x-matroska", &headers).await
}

async fn subtitle(
    State(app): Shared,
    account: Result<Account, Problem>,
    params: Params,
    Path((id, track)): Path<(String, String)>,
) -> Result<Response, Problem> {
    let Media { file: file_id, srt, .. } = media_of(&app, account, &params, &id)?;
    let index: usize =
        track.split('.').next().and_then(|n| n.parse().ok()).ok_or_else(|| Problem::not_found("No such track."))?;
    let language = subtitles::language_of(&app, &file_id, index).ok_or_else(|| Problem::not_found("No such track."))?;
    let node = app.catalog.find_file(&file_id).ok_or_else(|| Problem::not_found("No such file."))?;
    let duration = app.duration_of(node);
    let (content_type, text) = if srt {
        ("application/x-subrip", subtitles::srt(&language, duration))
    } else {
        ("text/vtt", subtitles::vtt(&language, duration))
    };
    Ok(([(header::CONTENT_TYPE, content_type)], text).into_response())
}
