use axum::Json;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Routes, Shared};
use crate::auth::{Account, MaybeViewer, profile_token};
use crate::data::{self, Profile};
use crate::page::Payload;
use crate::problem::Problem;
use crate::state::stamp;

/// The server allows five wrong PINs, then locks the profile for five minutes.
const PIN_ATTEMPTS: u32 = 5;
const PIN_LOCK_SECONDS: i64 = 300;

pub(super) fn routes() -> Routes {
    Routes::new().route("/profiles", get(list)).route("/profiles/{id}/verify-pin", post(verify_pin))
}

fn profile(p: &Profile) -> Value {
    json!({
        "id": p.id,
        "name": p.name,
        "is_primary": p.primary,
        "is_child": p.child,
        "has_pin": p.pin.is_some(),
        "avatar": "",
        "avatar_source": "none",
        "language": "fr",
        "preferred_metadata_language": "fr",
        "subtitle_language": "fre",
        "subtitle_mode": "auto",
        "show_forced_subtitles": true,
        "quality_preference": "auto",
        "max_playback_quality": "",
        "max_content_rating": if p.child { "TP" } else { "" },
        "max_advisory_age": null,
        "require_advisory_age": false,
        "requests_allowed": !p.child,
        "library_restrictions_enabled": false,
        "allowed_library_ids": [data::FILM_LIBRARY, data::SERIES_LIBRARY],
        "excluded_tags": [],
        "auto_skip_intro": false,
        "auto_skip_credits": false,
        "auto_skip_recap": false,
        "auto_play_next_preview": true,
        "sync_id": null,
        "created_at": "2025-09-01T08:00:00.000Z",
        "updated_at": "2025-09-01T08:00:00.000Z",
    })
}

/// The profile is optional but checked when given, as the real server does: a client that still names a locked profile is
/// refused here too.
async fn list(State(app): Shared, _viewer: MaybeViewer) -> Json<Value> {
    let items: Vec<Value> = app.catalog.profiles.iter().map(profile).collect();
    Json(json!({
        "items": items,
        "page": { "has_more": false },
        "avatar_upload_enabled": false,
        "excluded_tags_supported": true,
        "farm_avatars_supported": false,
        "max_advisory_age_supported": true,
        "require_advisory_age_supported": true,
        "requests_allowed_supported": true,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinCheck {
    pin: String,
}

async fn verify_pin(
    State(app): Shared,
    account: Account,
    _viewer: MaybeViewer,
    Path(id): Path<String>,
    Payload(input): Payload<PinCheck>,
) -> Result<Json<Value>, Problem> {
    let profile = app.catalog.profile(&id).ok_or_else(|| Problem::not_found("No such profile."))?;
    let now = Timestamp::now();
    {
        let mut store = app.store();
        let attempts = store.pins.entry(id.clone()).or_default();
        if attempts.window_ends.is_some_and(|end| end <= now) {
            *attempts = Default::default();
        }
        if attempts.wrong >= PIN_ATTEMPTS {
            let left = attempts.window_ends.map_or(0, |end| end.duration_since(now).as_secs());
            return Err(Problem::rate_limited(left.max(1).unsigned_abs()));
        }
        let right = profile.pin.as_deref().is_none_or(|pin| pin == input.pin);
        if !right {
            attempts.wrong += 1;
            if attempts.wrong == 1 || attempts.wrong == PIN_ATTEMPTS {
                attempts.window_ends = now.checked_add(SignedDuration::from_secs(PIN_LOCK_SECONDS)).ok();
            }
            return Ok(Json(json!({ "valid": false, "expires_at": null })));
        }
        store.pins.remove(&id);
    }
    let (token, expires) = profile_token(&account.session, &profile.id);
    Ok(Json(json!({
        "valid": true,
        "profile_token": token,
        "expires_at": stamp(expires),
    })))
}
