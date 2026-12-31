//! `/mock/*`: the switches, for scripts. Not part of Silo.

use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use serde_json::{Value, json};

use super::{NO_CONTENT, Routes, Shared};
use crate::page::Params;
use crate::problem::Problem;
use crate::state::PlaybackMode;

pub(super) fn routes() -> Routes {
    Routes::new()
        .route("/mock/offline", post(offline))
        .route("/mock/slow", post(slow))
        .route("/mock/fail", post(fail))
        .route("/mock/approve", post(approve))
        .route("/mock/expire-tokens", post(expire_tokens))
        .route("/mock/playback", post(playback))
        .route("/mock/events/close", post(close_events))
        .route("/mock/library/changed", post(library_changed))
        .route("/mock/room", post(super::together::pull))
        .route("/mock/request", post(settle))
        .route("/mock/log", get(log))
        .route("/mock/state", get(state))
}

async fn offline(State(app): Shared, params: Params) -> StatusCode {
    app.set_offline(params.get("on") != Some("false"));
    NO_CONTENT
}

async fn slow(State(app): Shared, params: Params) -> Result<StatusCode, Problem> {
    let delay = params.number("ms")?.filter(|&ms| ms > 0);
    app.switches().slow = delay.map(Duration::from_millis);
    Ok(NO_CONTENT)
}

async fn fail(State(app): Shared, params: Params) -> Result<StatusCode, Problem> {
    let path =
        params.get("path").ok_or_else(|| Problem::validation("query.path", "required", "Say which path fails."))?;
    let status = params.number("status")?.unwrap_or(500);
    let status = u16::try_from(status)
        .ok()
        .filter(|s| (400..600).contains(s))
        .ok_or_else(|| Problem::validation("query.status", "out_of_range", "status is 400 to 599."))?;
    let times = params.number("times")?.unwrap_or(1);
    app.add_failure(path, status, u32::try_from(times).unwrap_or(u32::MAX));
    Ok(NO_CONTENT)
}

async fn approve(State(app): Shared) -> Result<StatusCode, Problem> {
    if app.approve_pending() { Ok(NO_CONTENT) } else { Err(Problem::not_found("No device sign-in is waiting.")) }
}

async fn expire_tokens(State(app): Shared) -> StatusCode {
    app.expire_tokens();
    NO_CONTENT
}

async fn playback(State(app): Shared, params: Params) -> Result<StatusCode, Problem> {
    let mode = match params.get("mode").unwrap_or("direct") {
        "direct" => PlaybackMode::Direct,
        "refuse" => PlaybackMode::Refuse,
        "transcode" => PlaybackMode::Transcode,
        "fail_then_repair" => PlaybackMode::FailThenRepair,
        "refuse_quality" => PlaybackMode::RefuseQuality,
        "busy" => PlaybackMode::Busy,
        _ => {
            return Err(Problem::validation(
                "query.mode",
                "invalid",
                "mode is direct, refuse, transcode, fail_then_repair, refuse_quality or busy.",
            ));
        }
    };
    app.switches().playback = mode;
    Ok(NO_CONTENT)
}

async fn close_events(State(app): Shared, params: Params) -> Result<StatusCode, Problem> {
    let code = params.number("code")?.unwrap_or(4003);
    let code = u16::try_from(code)
        .ok()
        .filter(|c| (4001..=4004).contains(c))
        .ok_or_else(|| Problem::validation("query.code", "out_of_range", "code is 4001 to 4004."))?;
    app.close_events(code);
    Ok(NO_CONTENT)
}

async fn library_changed(State(app): Shared, params: Params) -> Result<StatusCode, Problem> {
    let id = params.get("content_id").unwrap_or_default();
    if app.item_changed(id) { Ok(NO_CONTENT) } else { Err(Problem::not_found("No such title.")) }
}

async fn settle(State(app): Shared, params: Params) -> Result<StatusCode, Problem> {
    let outcome = match params.get("outcome") {
        Some("failed") => "failed",
        Some("declined") => "declined",
        _ => return Err(Problem::validation("query.outcome", "invalid", "outcome is failed or declined.")),
    };
    let found = app.settle(params.get("title").unwrap_or_default(), outcome);
    if found { Ok(NO_CONTENT) } else { Err(Problem::not_found("No such request.")) }
}

async fn log(State(app): Shared) -> Json<Value> {
    Json(json!(app.store().log))
}

async fn state(State(app): Shared) -> Json<Value> {
    Json(app.snapshot())
}
