//! The settings contract, for the few keys a player needs.

use axum::Json;
use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use serde::Deserialize;
use serde_json::{Value, json};

use super::downloads::Owner;
use super::{NO_CONTENT, Routes, Shared};
use crate::auth::Viewer;
use crate::page::{Params, Payload};
use crate::problem::Problem;

/// Key and value before anyone chose one.
fn defaults() -> [(&'static str, Value); 3] {
    [
        ("playback.audio_language", Value::Null),
        ("playback.subtitle_language", json!("fr")),
        ("playback.subtitle_mode", json!("auto")),
    ]
}

/// What the contract accepts for a key.
fn accepts(key: &str, value: &Value) -> bool {
    match key {
        "playback.subtitle_mode" => value.as_str().is_some_and(|v| ["off", "auto", "always"].contains(&v)),
        _ => value.is_null() || value.as_str().is_some_and(|v| (2..=35).contains(&v.len())),
    }
}

pub(super) fn routes() -> Routes {
    Routes::new().route("/settings/values/effective", get(effective)).route("/settings/values/{key}", put(set))
}

async fn effective(State(app): Shared, owner: Owner, RawQuery(query): RawQuery) -> Result<Json<Value>, Problem> {
    owner.require_device()?;
    // One `keys` per key: a map would keep the last one only.
    let query = query.unwrap_or_default();
    let asked: Vec<&str> = query.split('&').filter_map(|pair| pair.strip_prefix("keys=")).collect();
    let kept = app.store().profile(&owner.viewer.profile).settings.clone();
    let items: Vec<Value> = defaults()
        .into_iter()
        .filter(|(key, _)| asked.is_empty() || asked.contains(key))
        .map(|(key, default)| match kept.get(key) {
            Some(value) => {
                json!({ "key": key, "value": value, "source": "profile", "scope": "profile", "definition_revision": 1 })
            }
            None => json!({ "key": key, "value": default, "source": "default", "definition_revision": 1 }),
        })
        .collect();
    Ok(Json(json!({ "items": items, "revision": "1" })))
}

#[derive(Deserialize)]
struct Input {
    value: Value,
}

async fn set(
    State(app): Shared,
    viewer: Viewer,
    params: Params,
    Path(key): Path<String>,
    Payload(input): Payload<Input>,
) -> Result<StatusCode, Problem> {
    if params.get("scope") != Some("profile") {
        return Err(Problem::validation("query.scope", "invalid", "The mock keeps values of the profile only."));
    }
    if !defaults().iter().any(|(known, _)| *known == key) {
        return Err(Problem::not_found("No such setting."));
    }
    if !accepts(&key, &input.value) {
        return Err(Problem::validation("body.value", "invalid", "The value does not fit the setting."));
    }
    app.store().profile(&viewer.profile).settings.insert(key, input.value);
    Ok(NO_CONTENT)
}
