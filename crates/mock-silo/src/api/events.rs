//! The events socket: a one-use ticket passed as a subprotocol, channels, and close codes that
//! tell the client what to do next.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, State};
use axum::http::{HeaderMap, header};
use axum::response::Response;
use axum::routing::{get, post};
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{Instant, sleep, timeout};

use super::{Routes, Shared, requests};
use crate::auth::{Account, MaybeViewer};
use crate::data::Kind;
use crate::page::Params;
use crate::problem::Problem;
use crate::state::{App, Signal, Ticket, stamp};

const PROTOCOL: &str = "silo.events.v2";
const TICKET_PROTOCOL: &str = "silo.ticket.";
const TICKET_LIFE: i64 = 30;
const CONNECTION_LIFE: u64 = 300;
const SUBSCRIBE_GRACE: Duration = Duration::from_secs(5);
/// What a household member may subscribe to; the rest is for administrators.
const AVAILABLE: [&str; 6] = ["catalog", "history_import", "user_state", "user_settings", "notifications", "tv"];
const ADMIN_ONLY: [&str; 8] =
    ["jobs", "sessions", "tasks", "scans", "settings", "download_preparations", "downloads", "tv_admin"];

pub(super) fn routes() -> Routes {
    Routes::new().route("/events/ws-ticket", post(ticket)).route("/events/ws", get(socket))
}

async fn ticket(State(app): Shared, account: Account, viewer: MaybeViewer) -> Json<Value> {
    let now = Timestamp::now();
    let mut store = app.store();
    let serial = store.next_serial();
    let ticket = format!("wst_{serial}_{:016x}", crate::art::hash(&format!("{serial}:{}", now.as_microsecond())));
    store.tickets.retain(|_, t| t.expires > now);
    let expires = now.checked_add(SignedDuration::from_secs(TICKET_LIFE)).unwrap_or(now);
    store.tickets.insert(ticket.clone(), Ticket { account, profile: viewer.profile, room: None, expires });
    Json(json!({
        "ticket": ticket,
        "expires_in": TICKET_LIFE,
        "max_connection_seconds": CONNECTION_LIFE,
        "protocol": PROTOCOL,
    }))
}

async fn socket(
    State(app): Shared,
    headers: HeaderMap,
    params: Params,
    request: axum::extract::Request,
) -> Result<Response, Problem> {
    let offered: Vec<String> = headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|p| p.trim().to_owned())
        .collect();
    // A malformed upgrade is refused before the ticket is spent.
    let mut parts = request.into_parts().0;
    let upgrade = WebSocketUpgrade::from_request_parts(&mut parts, &app).await.map_err(|_| Problem::malformed())?;
    let offered_ticket = match offered.as_slice() {
        [protocol, ticket] if protocol == PROTOCOL => ticket.strip_prefix(TICKET_PROTOCOL),
        _ => None,
    };
    let ticket = offered_ticket
        .and_then(|t| app.store().tickets.remove(t))
        .filter(|t| t.expires > Timestamp::now() && t.room.is_none())
        .ok_or_else(Problem::invalid_token)?;
    let declared: Option<Vec<String>> = params
        .get("channels")
        .map(|list| list.split(',').map(str::trim).filter(|c| !c.is_empty()).map(str::to_owned).collect());
    Ok(upgrade.protocols([PROTOCOL]).on_upgrade(move |ws| serve(app, ws, ticket, declared)))
}

/// Accepts what it can of `wanted`, and reports the rest rather than closing.
fn select(wanted: &[String], profile: Option<&str>) -> (HashSet<&'static str>, Vec<&'static str>, Vec<Value>) {
    let mut chosen = HashSet::new();
    let mut accepted = Vec::new();
    let mut rejected = Vec::new();
    let mut refuse = |channel: &str, code: &str, message: &str| {
        rejected.push(json!({ "channel": channel, "code": code, "message": message }));
    };
    for name in wanted {
        match AVAILABLE.iter().find(|c| *c == name) {
            Some(&channel) if profile.is_none() && (channel == "notifications" || channel == "tv") => {
                refuse(name, "profile_required", "A profile-bound websocket ticket is required");
            }
            Some(&channel) => {
                if chosen.insert(channel) {
                    accepted.push(channel);
                }
            }
            None if ADMIN_ONLY.contains(&name.as_str()) => {
                refuse(name, "forbidden", "This channel is not available to this connection");
            }
            None => refuse(name, "unknown_channel", "Unknown channel"),
        }
    }
    (chosen, accepted, rejected)
}

async fn send(ws: &mut WebSocket, frame: &Value) -> bool {
    ws.send(Message::Text(frame.to_string().into())).await.is_ok()
}

/// The `subscribed` frame, then one snapshot per accepted channel.
async fn subscribe(
    ws: &mut WebSocket,
    wanted: &[String],
    profile: Option<&str>,
    request_id: Option<&str>,
) -> Option<HashSet<&'static str>> {
    let (chosen, accepted, rejected) = select(wanted, profile);
    let mut frame = json!({ "type": "subscribed", "channels": accepted });
    if let Some(id) = request_id {
        frame["request_id"] = json!(id);
    }
    if !rejected.is_empty() {
        frame["rejected"] = json!(rejected);
    }
    if !send(ws, &frame).await {
        return None;
    }
    for channel in accepted {
        let data = if channel == "notifications" { json!([]) } else { Value::Null };
        let snapshot = json!({
            "type": "snapshot",
            "channel": channel,
            "timestamp": stamp(Timestamp::now()),
            "data": data,
        });
        if !send(ws, &snapshot).await {
            return None;
        }
    }
    Some(chosen)
}

async fn close(mut ws: WebSocket, code: u16, reason: &'static str) {
    if ws.send(Message::Close(Some(CloseFrame { code, reason: reason.into() }))).await.is_ok() {
        // Wait briefly for the reply, so that the code is not lost with the connection.
        let _ = timeout(Duration::from_secs(1), async { while let Some(Ok(_)) = ws.recv().await {} }).await;
    }
}

fn reason_of(code: u16) -> &'static str {
    match code {
        4001 => "access_changed",
        4002 => "credential_invalid",
        4003 => "lifetime_ended",
        4004 => "authority_unavailable",
        _ => "closed",
    }
}

/// The close code the session calls for now, if the connection may not go on.
fn ended(app: &App, account: &Account, deadline: Instant) -> Option<u16> {
    let store = app.store();
    if store.sessions.get(&account.session).is_some_and(|s| s.revoked) {
        return Some(4002);
    }
    let now = Timestamp::now().as_microsecond();
    let lapsed = account.expires <= now || account.issued <= store.revoked_before_us;
    (lapsed || Instant::now() >= deadline).then_some(4003)
}

#[derive(Deserialize)]
struct Subscribe {
    #[serde(rename = "type")]
    kind: String,
    request_id: Option<String>,
    channels: Vec<String>,
}

async fn serve(app: Arc<App>, mut ws: WebSocket, ticket: Ticket, declared: Option<Vec<String>>) {
    // Listening starts before the hello, so that nothing said after it is missed.
    let mut signals = app.events.subscribe();
    let mut offline = app.offline.subscribe();
    let profile = ticket.profile.as_deref();
    let serial = app.store().next_serial();
    let has_declared = declared.as_ref().is_some_and(|d| !select(d, profile).0.is_empty());
    let hello = json!({
        "type": "hello",
        "schema_version": 1,
        "connection_id": format!("conn-{serial}"),
        "available_channels": AVAILABLE,
        "required_action": if has_declared { "none" } else { "subscribe" },
    });
    if !send(&mut ws, &hello).await {
        return;
    }
    let mut channels = HashSet::new();
    if let Some(wanted) = &declared {
        match subscribe(&mut ws, wanted, profile, None).await {
            Some(chosen) => channels = chosen,
            None => return,
        }
    }
    let deadline = Instant::now() + Duration::from_secs(CONNECTION_LIFE);
    let grace = sleep(SUBSCRIBE_GRACE);
    tokio::pin!(grace);
    let mut check = tokio::time::interval(Duration::from_millis(200));
    loop {
        tokio::select! {
            message = ws.recv() => match message {
                Some(Ok(Message::Text(text))) => {
                    let Some(wanted) = serde_json::from_str::<Subscribe>(&text).ok().filter(|s| s.kind == "subscribe")
                    else {
                        let error = json!({ "type": "error", "code": "bad_request", "message": "Invalid subscribe payload" });
                        if send(&mut ws, &error).await {
                            close(ws, 1008, "invalid subscribe payload").await;
                        }
                        return;
                    };
                    match subscribe(&mut ws, &wanted.channels, profile, wanted.request_id.as_deref()).await {
                        Some(chosen) => channels = chosen,
                        None => return,
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
            signal = signals.recv() => match signal {
                Ok(Signal::Event { channel, name, profile: only, data }) => {
                    if !channels.contains(channel) || only.as_deref().is_some_and(|p| Some(p) != profile) {
                        continue;
                    }
                    let event_id = app.store().next_serial();
                    let frame = json!({
                        "type": "event",
                        "channel": channel,
                        "event": name,
                        "event_id": format!("evt-{event_id}"),
                        "timestamp": stamp(Timestamp::now()),
                        "data": data,
                    });
                    if !send(&mut ws, &frame).await {
                        return;
                    }
                }
                Ok(Signal::Close(code)) => {
                    // Only an access change is announced in a frame before the close.
                    if code == 4001 && !send(&mut ws, &json!({ "type": "access_changed" })).await {
                        return;
                    }
                    return close(ws, code, reason_of(code)).await;
                }
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return,
            },
            () = &mut grace, if channels.is_empty() => {
                let error = json!({ "type": "error", "code": "bad_request", "message": "subscribe is required within 5s" });
                if send(&mut ws, &error).await {
                    close(ws, 1008, "subscribe required").await;
                }
                return;
            }
            _ = check.tick() => {
                if let Some(code) = ended(&app, &ticket.account, deadline) {
                    return close(ws, code, reason_of(code)).await;
                }
            }
            // A dead network says nothing: the socket is dropped, without a close frame.
            changed = offline.changed() => {
                if changed.is_err() || *offline.borrow_and_update() {
                    return;
                }
            }
        }
    }
}

/// Announces the requests that move on by themselves: approval, then arrival in the library.
pub(crate) async fn watch_requests(app: Arc<App>) {
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    loop {
        tick.tick().await;
        let requests = app.store().requests.clone();
        for request in requests.iter().filter(|r| r.outcome == "active") {
            let stage = requests::stage(&app, request);
            let kind = match stage.status {
                "downloading" => "request.approved",
                "completed" => "request.fulfilled",
                _ => continue,
            };
            // Announced once, and not for what happened before this start.
            let at = if kind == "request.approved" { request.downloads_from } else { stage.completed_at };
            if at.is_none_or(|at| at < app.started) || !app.store().announced.insert((request.id.clone(), kind)) {
                continue;
            }
            let series = app.catalog.titles.iter().find(|t| t.kind == Kind::Series && t.tmdb_id == request.tmdb_id);
            app.publish(
                "notifications",
                "notification.created",
                Some(&request.profile),
                json!({
                    "id": format!("ntf-{}-{kind}", request.id),
                    "type": kind,
                    "profile_id": request.profile,
                    "series_id": series.map(|t| &t.id),
                    "series_title": series.map(|t| &t.title),
                    "poster_url": super::artwork::request_poster(&app, request.tmdb_id),
                    "reason_flags": { "title": request.title, "tmdb_id": request.tmdb_id },
                    "created_at": stamp(Timestamp::now()),
                    "read_at": null,
                }),
            );
            if let Some(title) = series.filter(|_| kind == "request.fulfilled") {
                app.item_changed(&title.id);
            }
        }
    }
}
