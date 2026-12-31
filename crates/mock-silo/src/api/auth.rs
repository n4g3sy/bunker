//! Device flow, password sign-in, refresh with rotation, logout.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::post;
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{NO_CONTENT, Routes, Shared};
use crate::art::hash;
use crate::auth::{Account, access_token, new_session, read_refresh, refresh_token, sign};
use crate::page::Payload;
use crate::problem::Problem;
use crate::state::{App, DeviceLogin, DeviceStatus, Session, stamp};
use crate::{PASSWORD, USERNAME};

/// A sign-in request lives this long, as on the server.
const DEVICE_SECONDS: i64 = 900;

pub(super) fn routes() -> Routes {
    Routes::new()
        .route("/auth/device/start", post(start))
        .route("/auth/device/poll", post(poll))
        .route("/auth/device/cancel", post(cancel))
        .route("/auth/login", post(login))
        .route("/auth/refresh", post(refresh))
        .route("/auth/logout", post(logout))
}

fn account() -> Value {
    json!({
        "id": "1",
        "username": USERNAME,
        "email": "demo@example.invalid",
        "role": "user",
        "permissions": [],
        "download_allowed": true,
        "password_change_required": false,
    })
}

/// A new login session and its `TokenPair`.
fn token_pair(app: &App) -> Value {
    let ttl = app.options.access_ttl.as_secs();
    let mut store = app.store();
    let session = new_session(&mut store);
    json!({
        "access_token": access_token(&mut store, &session, ttl),
        "refresh_token": refresh_token(&session, 0),
        "expires_in": ttl,
        "user": account(),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code, reason = "accepted as the server does, not all of it matters")]
struct StartInput {
    binding: Option<String>,
    client_purpose: Option<String>,
    device_name: Option<String>,
    device_platform: Option<String>,
    temporary: Option<bool>,
}

async fn start(
    State(app): Shared,
    headers: HeaderMap,
    Payload(input): Payload<StartInput>,
) -> (StatusCode, Json<Value>) {
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("127.0.0.1");
    let now = Timestamp::now();
    let expires = now.checked_add(SignedDuration::from_secs(DEVICE_SECONDS)).unwrap_or(now);
    let mut store = app.store();
    let serial = store.next_serial();
    let device_code = sign(&format!("mdc.{}.{serial}", now.as_microsecond()));
    let digits = format!("{:08}", hash(&device_code) % 100_000_000);
    store.devices.push(DeviceLogin {
        device_code: device_code.clone(),
        status: DeviceStatus::Pending,
        started: now,
        expires,
    });
    (
        StatusCode::CREATED,
        Json(json!({
            "client_purpose": input.client_purpose.as_deref().unwrap_or("device_login"),
            "device_code": device_code,
            "device_name": input.device_name.unwrap_or_default(),
            "device_platform": input.device_platform.unwrap_or_default(),
            "match_code": "quiet harbor",
            "user_code": format!("{}-{}", &digits[..4], &digits[4..]),
            "verification_uri": format!("http://{host}/activate"),
            "verification_uri_complete": format!("http://{host}/activate?code={digits}"),
            "expires_at": stamp(expires),
            "expires_in": DEVICE_SECONDS,
            "interval": app.options.poll_interval.as_secs(),
            "temporary": input.temporary.unwrap_or(false),
        })),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code, reason = "no request is ever bound here")]
struct PollInput {
    device_code: String,
    binding_secret: Option<String>,
}

fn status_name(status: DeviceStatus) -> Value {
    serde_json::to_value(status).unwrap_or_default()
}

/// Moves a request past its deadline, and approves it when the option says so.
fn advance(app: &App, device: &mut DeviceLogin) {
    let now = Timestamp::now();
    if matches!(device.status, DeviceStatus::Pending | DeviceStatus::Approved) && device.expires <= now {
        device.status = DeviceStatus::Expired;
    }
    let waited = now.duration_since(device.started);
    if device.status == DeviceStatus::Pending
        && app.options.auto_approve_after.is_some_and(|after| waited.unsigned_abs() >= after)
    {
        device.status = DeviceStatus::Approved;
    }
}

async fn poll(State(app): Shared, Payload(input): Payload<PollInput>) -> Result<Json<Value>, Problem> {
    let (status, expires) = {
        let mut store = app.store();
        let device = store
            .devices
            .iter_mut()
            .find(|d| d.device_code == input.device_code)
            .ok_or_else(|| Problem::not_found("No such sign-in request."))?;
        advance(&app, device);
        let status = device.status;
        // Tokens are handed out exactly once.
        if status == DeviceStatus::Approved {
            device.status = DeviceStatus::Consumed;
        }
        (status, device.expires)
    };
    let mut body = json!({
        "status": status_name(status),
        "poll_after": app.options.poll_interval.as_secs(),
        "opened": false,
        "temporary": false,
        "profile_id": "",
        "profile_token": "",
    });
    if status == DeviceStatus::Pending {
        body["expires_at"] = json!(stamp(expires));
    }
    if status == DeviceStatus::Approved {
        body["tokens"] = token_pair(&app);
    }
    Ok(Json(body))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelInput {
    device_code: String,
}

async fn cancel(State(app): Shared, Payload(input): Payload<CancelInput>) -> Result<Json<Value>, Problem> {
    let mut store = app.store();
    let device = store
        .devices
        .iter_mut()
        .find(|d| d.device_code == input.device_code)
        .ok_or_else(|| Problem::not_found("No such sign-in request."))?;
    advance(&app, device);
    if matches!(device.status, DeviceStatus::Pending | DeviceStatus::Approved) {
        device.status = DeviceStatus::Canceled;
    }
    Ok(Json(json!({ "status": status_name(device.status) })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code, reason = "the mock has no external sign-in provider")]
struct LoginInput {
    username: String,
    password: String,
    provider: Option<String>,
}

async fn login(State(app): Shared, Payload(input): Payload<LoginInput>) -> Result<Json<Value>, Problem> {
    if input.username != USERNAME || input.password != PASSWORD {
        return Err(Problem::invalid_token());
    }
    Ok(Json(token_pair(&app)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RefreshInput {
    refresh_token: String,
}

async fn refresh(State(app): Shared, Payload(input): Payload<RefreshInput>) -> Result<Json<Value>, Problem> {
    let (id, generation) = read_refresh(&input.refresh_token).ok_or_else(Problem::invalid_token)?;
    let ttl = app.options.access_ttl.as_secs();
    let mut store = app.store();
    // A session unknown here was opened before the mock restarted.
    let session =
        store.sessions.entry(id.clone()).or_insert(Session { refresh_generation: generation, revoked: false });
    if session.revoked {
        return Err(Problem::session_expired());
    }
    // Rotation: a refresh token works once.
    if session.refresh_generation != generation {
        return Err(Problem::invalid_token());
    }
    session.refresh_generation += 1;
    let next = session.refresh_generation;
    Ok(Json(json!({
        "access_token": access_token(&mut store, &id, ttl),
        "refresh_token": refresh_token(&id, next),
        "expires_in": ttl,
    })))
}

async fn logout(State(app): Shared, account: Account) -> StatusCode {
    if let Some(session) = app.store().sessions.get_mut(&account.session) {
        session.revoked = true;
    }
    NO_CONTENT
}
