//! Watching together: the rooms over HTTP and their socket. What a room does is in `room.rs`.

use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use axum::routing::{get, patch, post, put};
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::Instant;

use super::{NO_CONTENT, Routes, Shared};
use crate::art::hash;
use crate::auth::{Account, Viewer, sign};
use crate::data::Node;
use crate::page::{Params, Payload};
use crate::problem::Problem;
use crate::room::{Chosen, Out, Report, Room, letters, stamp};
use crate::state::{App, RoomsMode, Ticket};

const PROTOCOL: &str = "silo.room.v2";
const TICKET_PROTOCOL: &str = "silo.ticket.";
const CONNECTION_LIFE: u64 = 300;

pub(super) fn routes() -> Routes {
    Routes::new()
        .route("/watch-together/capabilities", get(capabilities))
        .route("/watch-together/rooms", post(create))
        .route("/watch-together/join", post(join))
        .route("/watch-together/rooms/{room}", get(read).delete(close))
        .route("/watch-together/rooms/{room}/staged-selection", put(stage))
        .route("/watch-together/rooms/{room}/selection", put(select))
        .route("/watch-together/rooms/{room}/playback/start", post(start))
        .route("/watch-together/rooms/{room}/playback/stop", post(stop))
        .route("/watch-together/rooms/{room}/policy", patch(policy))
        .route("/watch-together/rooms/{room}/source-fallback", post(source_fallback))
        .route("/watch-together/rooms/{room}/ws-ticket", post(ticket))
        .route("/watch-together/rooms/{room}/ws", get(socket))
}

async fn capabilities(State(app): Shared, _viewer: Viewer) -> Json<Value> {
    let mode = app.switches().rooms;
    let host = mode == RoomsMode::Full;
    Json(json!({
        "state": if mode == RoomsMode::Off { "not_configured" } else { "available" },
        "allowed": mode != RoomsMode::Off,
        "revision": "1",
        "party_upgrades": true,
        "staged_selection": host,
        "lobby_ready": true,
        "connection_replaced": true,
        "selection_mode_switch": host,
        "member_state": false,
        "picker": false,
        "vote_host_override": host,
        "stop_playback": host,
        "max_member_state_ids": 200,
        "socket_protocol": PROTOCOL,
    }))
}

fn proof(room: &str, profile: &str) -> String {
    sign(&format!("mrp.{room}.{profile}"))
}

fn gone() -> Problem {
    Problem::not_found("No such room.")
}

fn read_output(room: &Room, profile: &str, now: f64) -> Json<Value> {
    Json(json!({ "room": room.snapshot(profile, false, now), "room_access_token": proof(&room.id, profile) }))
}

fn name_of(app: &App, profile: &str) -> String {
    app.catalog.profile(profile).map_or_else(|| profile.to_owned(), |p| p.name.clone())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateInput {
    room_id: String,
    selection_mode: String,
}

async fn create(
    State(app): Shared,
    viewer: Viewer,
    Payload(input): Payload<CreateInput>,
) -> Result<(StatusCode, Json<Value>), Problem> {
    if input.selection_mode != "host_pick" {
        return Err(Problem::validation("body.selection_mode", "invalid", "The mock only knows host_pick."));
    }
    if app.switches().rooms != RoomsMode::Full {
        return Err(Problem::permission_denied("This session may not host a room."));
    }
    let now = app.room_time();
    let mut store = app.store();
    if let Some(known) = store.rooms.get(&input.room_id) {
        return match known.host == viewer.profile {
            true => Ok((StatusCode::CREATED, read_output(known, &viewer.profile, now))),
            false => Err(Problem::conflict("This room_id is taken.")),
        };
    }
    let id = input.room_id;
    let (code, token) = (letters(&id, 8), letters(&format!("{id}+"), 24));
    let host = name_of(&app, &viewer.profile);
    let room = Room::new(id.clone(), code, token, viewer.profile.clone(), host, now);
    let answer = read_output(&room, &viewer.profile, now);
    store.rooms.insert(id, room);
    Ok((StatusCode::CREATED, answer))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JoinInput {
    code: Option<String>,
    join_token: Option<String>,
}

async fn join(State(app): Shared, viewer: Viewer, Payload(input): Payload<JoinInput>) -> Result<Json<Value>, Problem> {
    if input.code.is_none() && input.join_token.is_none() {
        return Err(Problem::validation("body.code", "required", "Send a code or a join_token."));
    }
    let (name, now) = (name_of(&app, &viewer.profile), app.room_time());
    let mut store = app.store();
    let room = store.rooms.values_mut().find(|room| match &input.join_token {
        Some(token) => room.token == *token,
        None => input.code.as_ref() == Some(&room.code),
    });
    let room = room.ok_or_else(gone)?;
    room.let_in(&viewer.profile, &name);
    Ok(read_output(room, &viewer.profile, now))
}

/// Runs `act` on a room this profile has proven it is in.
fn inside<T>(
    app: &App,
    headers: &HeaderMap,
    viewer: &Viewer,
    id: &str,
    act: impl FnOnce(&mut Room) -> Result<T, Problem>,
) -> Result<T, Problem> {
    let given = headers.get("x-room-token").and_then(|v| v.to_str().ok());
    let mut store = app.store();
    let room = store.rooms.get_mut(id).ok_or_else(gone)?;
    if given != Some(proof(id, &viewer.profile).as_str()) || !room.has(&viewer.profile) {
        return Err(Problem::permission_denied("The room token is not valid."));
    }
    act(room)
}

/// Runs `act` for the host, who needs no other proof than who they are.
fn hosting(
    app: &App,
    viewer: &Viewer,
    id: &str,
    act: impl FnOnce(&mut Room) -> Result<(), &'static str>,
) -> Result<Json<Value>, Problem> {
    let now = app.room_time();
    let mut store = app.store();
    let room = store.rooms.get_mut(id).ok_or_else(gone)?;
    if room.host != viewer.profile {
        return Err(Problem::permission_denied("Only the host may do this."));
    }
    act(room).map_err(Problem::conflict)?;
    Ok(read_output(room, &viewer.profile, now))
}

async fn read(
    State(app): Shared,
    viewer: Viewer,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, Problem> {
    let now = app.room_time();
    inside(&app, &headers, &viewer, &id, |room| Ok(read_output(room, &viewer.profile, now)))
}

async fn close(State(app): Shared, viewer: Viewer, Path(id): Path<String>) -> Result<StatusCode, Problem> {
    let _ = hosting(&app, &viewer, &id, |room| {
        room.close("ended");
        Ok(())
    })?;
    app.store().rooms.remove(&id);
    Ok(NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectionInput {
    content_id: String,
    file_id: Option<String>,
    #[allow(dead_code, reason = "accepted, and says nothing more than the file")]
    library_id: Option<String>,
}

/// The place Silo would remember is the one of this party, not of its host: a new room has none.
fn chosen(app: &App, node: Node<'_>, file: Option<String>) -> Chosen {
    let file = file.or_else(|| node.file_id());
    Chosen { content: node.id(), file, duration: app.duration_of(node), resume: 0. }
}

fn choice(app: &App, input: SelectionInput) -> Result<Chosen, Problem> {
    let node = app.catalog.find(&input.content_id).filter(|node| node.file_id().is_some());
    let node = node.ok_or_else(|| Problem::not_found("No such film or episode."))?;
    let file = input.file_id;
    if file.as_ref().is_some_and(|f| app.catalog.find_file(f).is_none_or(|n| n.id() != input.content_id)) {
        return Err(Problem::validation("body.file_id", "invalid", "This file is not one of the title."));
    }
    Ok(chosen(app, node, file))
}

async fn stage(
    State(app): Shared,
    viewer: Viewer,
    Path(id): Path<String>,
    Payload(input): Payload<SelectionInput>,
) -> Result<Json<Value>, Problem> {
    let (chosen, now) = (choice(&app, input)?, app.room_time());
    hosting(&app, &viewer, &id, |room| room.stage(chosen, now))
}

async fn select(
    State(app): Shared,
    viewer: Viewer,
    Path(id): Path<String>,
    Payload(input): Payload<SelectionInput>,
) -> Result<Json<Value>, Problem> {
    let (chosen, now) = (choice(&app, input)?, app.room_time());
    hosting(&app, &viewer, &id, |room| {
        room.select(chosen, now);
        Ok(())
    })
}

async fn start(State(app): Shared, viewer: Viewer, Path(id): Path<String>) -> Result<Json<Value>, Problem> {
    let now = app.room_time();
    hosting(&app, &viewer, &id, |room| room.start(false, now))
}

async fn stop(State(app): Shared, viewer: Viewer, Path(id): Path<String>) -> Result<Json<Value>, Problem> {
    let now = app.room_time();
    hosting(&app, &viewer, &id, |room| {
        room.stop(None, false, now);
        Ok(())
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyInput {
    guest_control_policy: String,
    #[serde(default)]
    guests_can_seek: bool,
}

async fn policy(
    State(app): Shared,
    viewer: Viewer,
    Path(id): Path<String>,
    Payload(input): Payload<PolicyInput>,
) -> Result<Json<Value>, Problem> {
    let pause = match input.guest_control_policy.as_str() {
        "host_only" => false,
        "guest_play_pause" => true,
        _ => return Err(Problem::validation("body.guest_control_policy", "invalid", "Unknown policy.")),
    };
    let now = app.room_time();
    hosting(&app, &viewer, &id, |room| {
        room.let_guests(pause, input.guests_can_seek, now);
        Ok(())
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FallbackInput {
    selection_revision: i64,
    failed_file_id: String,
    reason: String,
}

/// Gives everyone the other version of the film, when there is one.
async fn source_fallback(
    State(app): Shared,
    viewer: Viewer,
    headers: HeaderMap,
    Path(id): Path<String>,
    Payload(input): Payload<FallbackInput>,
) -> Result<Json<Value>, Problem> {
    let known = ["no_alternate_version", "hdr_transcode_unsupported", "subtitle_conversion_unsupported"];
    if !known.contains(&input.reason.as_str()) && input.reason != "transcoding_disabled" {
        return Err(Problem::validation("body.reason", "invalid", "Unknown reason."));
    }
    let node = app.catalog.find_file(&input.failed_file_id).ok_or_else(|| Problem::not_found("No such file."))?;
    let other = [node.file_id(), node.small_file_id()].into_iter().flatten().find(|f| *f != input.failed_file_id);
    let other = other.map(|file| chosen(&app, node, Some(file)));
    let now = app.room_time();
    inside(&app, &headers, &viewer, &id, |room| {
        if room.revision() != input.selection_revision {
            return Err(Problem::conflict("The room plays something else."));
        }
        room.select(other.ok_or_else(|| Problem::conflict("There is no other version."))?, now);
        Ok(read_output(room, &viewer.profile, now))
    })
}

async fn ticket(
    State(app): Shared,
    account: Account,
    viewer: Viewer,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, Problem> {
    inside(&app, &headers, &viewer, &id, |_| Ok(()))?;
    let now = Timestamp::now();
    let mut store = app.store();
    let serial = store.next_serial();
    let ticket = format!("wrt_{serial}_{:016x}", hash(&format!("{id}{serial}:{}", now.as_microsecond())));
    let expires = now.checked_add(SignedDuration::from_secs(30)).unwrap_or(now);
    store.tickets.insert(ticket.clone(), Ticket { account, profile: Some(viewer.profile), room: Some(id), expires });
    Ok(Json(json!({
        "ticket": ticket,
        "expires_in": 30,
        "max_connection_seconds": CONNECTION_LIFE,
        "protocol": PROTOCOL,
    })))
}

async fn socket(
    State(app): Shared,
    Path(id): Path<String>,
    headers: HeaderMap,
    request: axum::extract::Request,
) -> Result<Response, Problem> {
    if request.uri().query().is_some() {
        return Err(Problem::validation("query", "invalid", "The room socket takes no query."));
    }
    let offered: Vec<String> = headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(|p| p.trim().to_owned())
        .collect();
    let mut parts = request.into_parts().0;
    let upgrade = WebSocketUpgrade::from_request_parts(&mut parts, &app).await.map_err(|_| Problem::malformed())?;
    let ticket = match offered.as_slice() {
        [protocol, ticket] if protocol == PROTOCOL => ticket.strip_prefix(TICKET_PROTOCOL),
        _ => None,
    };
    let ticket = ticket
        .and_then(|t| app.store().tickets.remove(t))
        .filter(|t| t.expires > Timestamp::now() && t.room.as_ref() == Some(&id))
        .ok_or_else(Problem::invalid_token)?;
    let profile = ticket.profile.unwrap_or_default();
    Ok(upgrade.protocols([PROTOCOL]).on_upgrade(move |ws| serve(app, ws, id, profile)))
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Said {
    PartyFeatures {},
    AttachSession {
        session_id: String,
    },
    TransportRequest {
        action: String,
        position_seconds: Option<f64>,
        #[serde(default)]
        is_paused: bool,
    },
    StateReport(Told),
    Ready(Told),
    Buffering(Told),
    LobbyReady {
        ready: bool,
    },
    PartyStart {
        resume: bool,
        request_id: String,
    },
    Ping {
        client_sent_at: String,
    },
}

#[derive(Deserialize)]
struct Told {
    session_id: String,
    position_seconds: f64,
    is_paused: bool,
    command_id: Option<String>,
    #[serde(default)]
    is_ready: bool,
}

impl Told {
    fn report(self) -> (String, Report) {
        let ready = self.is_ready;
        (
            self.session_id,
            Report { position: self.position_seconds, paused: self.is_paused, command: self.command_id, ready },
        )
    }
}

async fn serve(app: Arc<App>, mut ws: WebSocket, id: String, profile: String) {
    let (tell, mut out) = unbounded_channel();
    let connected = {
        let now = app.room_time();
        app.store().rooms.get_mut(&id).and_then(|room| room.connect(&profile, tell, now))
    };
    let Some(socket) = connected else {
        let closed = json!({ "type": "room_closed", "reason": "not_found" });
        let _ = ws.send(Message::Text(closed.to_string().into())).await;
        return;
    };
    talk(&app, &mut ws, &mut out, &id, &profile).await;
    let now = app.room_time();
    if let Some(room) = app.store().rooms.get_mut(&id) {
        room.disconnect(&profile, socket, now);
    }
}

async fn talk(app: &App, ws: &mut WebSocket, out: &mut UnboundedReceiver<Out>, id: &str, profile: &str) {
    let mut offline = app.offline.subscribe();
    let deadline = Instant::now() + Duration::from_secs(CONNECTION_LIFE);
    loop {
        let answer = tokio::select! {
            sent = out.recv() => match sent {
                Some(Out::Frame(frame)) => frame,
                Some(Out::Close(code)) => {
                    let frame = CloseFrame { code, reason: "closed".into() };
                    let _ = ws.send(Message::Close(Some(frame))).await;
                    return;
                }
                // The room is over, or the network is cut.
                None => return,
            },
            message = ws.recv() => match message {
                Some(Ok(Message::Text(text))) => match hear(app, id, profile, &text) {
                    Some(answer) => answer,
                    None => continue,
                },
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => continue,
            },
            () = tokio::time::sleep_until(deadline) => {
                let frame = CloseFrame { code: 4003, reason: "lifetime_ended".into() };
                let _ = ws.send(Message::Close(Some(frame))).await;
                return;
            }
            changed = offline.changed() => {
                if changed.is_err() || *offline.borrow_and_update() {
                    return;
                }
                continue;
            }
        };
        if ws.send(Message::Text(answer.to_string().into())).await.is_err() {
            return;
        }
    }
}

/// Does what a member said. Returns what only they are told.
fn hear(app: &App, id: &str, profile: &str, text: &str) -> Option<Value> {
    let now = app.room_time();
    let error = |message: &str| Some(json!({ "type": "error", "code": "bad_request", "message": message }));
    let said = match serde_json::from_str(text) {
        Ok(said) => said,
        Err(_) => return error("unsupported room websocket message"),
    };
    let mut store = app.store();
    if let Said::AttachSession { session_id } = &said {
        let file = store.rooms.get(id)?.chosen.as_ref().and_then(|c| c.file.clone());
        let session = store.playback.get(session_id).filter(|s| s.profile == profile && s.stopped.is_none());
        if session.is_none_or(|s| file.is_some_and(|file| file != s.file_id)) {
            return error("session does not match the room");
        }
    }
    let room = store.rooms.get_mut(id)?;
    let done = match said {
        Said::PartyFeatures {} => Ok(()),
        Said::AttachSession { session_id } => room.attach(profile, &session_id, now),
        Said::TransportRequest { action, position_seconds, is_paused } => {
            room.transport(profile, &action, position_seconds, is_paused, now)
        }
        Said::StateReport(told) => {
            let (session, report) = told.report();
            room.state_report(profile, &session, &report, now)
        }
        Said::Ready(told) => {
            let (session, report) = told.report();
            room.ready(profile, &session, &report, now)
        }
        Said::Buffering(told) => {
            let (session, report) = told.report();
            room.buffers(profile, &session, &report, now)
        }
        Said::LobbyReady { ready } => {
            room.lobby_ready(profile, ready, now);
            Ok(())
        }
        Said::PartyStart { resume, request_id } => {
            let ok = resume && room.host == profile && room.start(true, now).is_ok();
            let result = json!({ "type": "party_result", "action": "party_start", "request_id": request_id, "ok": ok });
            return Some(result);
        }
        Said::Ping { client_sent_at } => {
            return Some(json!({
                "type": "pong",
                "client_sent_at": client_sent_at,
                "server_received_at": stamp(now),
                "server_sent_at": stamp(now),
            }));
        }
    };
    done.err().and_then(error)
}

/// What happens in rooms by itself.
pub(crate) async fn watch_rooms(app: Arc<App>) {
    let mut tick = tokio::time::interval(Duration::from_millis(50));
    loop {
        tick.tick().await;
        let now = app.room_time();
        let finished: Vec<(String, String)> = {
            let mut store = app.store();
            store.rooms.retain(|_, room| room.tick(now));
            let over = store.rooms.values().filter(|room| room.finished(now));
            over.filter_map(|r| Some((r.id.clone(), r.chosen.as_ref()?.content.clone()))).collect()
        };
        for (id, content) in finished {
            // The next episode is put forward, and waits for the host.
            let next = app.catalog.find(&content).and_then(|node| match node {
                Node::Episode(title, season, number) => {
                    let after = Node::Episode(title, season, number + 1);
                    app.catalog.find(&after.id()).map(|node| chosen(&app, node, None))
                }
                _ => None,
            });
            if let Some(room) = app.store().rooms.get_mut(&id) {
                room.stop(next, true, now);
            }
        }
    }
}

/// `/mock/room?do=…`: what somebody else does in the only room, or what happens to it. `do=foreign&id=…` opens one of
/// theirs.
pub(super) async fn pull(State(app): Shared, params: Params) -> Result<Json<Value>, Problem> {
    let act = params.get("do").unwrap_or("state");
    let at = match params.get("at") {
        Some(at) => Some(at.parse::<f64>().map_err(|_| Problem::validation("query.at", "invalid", "at is seconds."))?),
        None => None,
    };
    if act == "foreign" {
        let code = params.get("id").and_then(|id| app.foreign_room(id));
        return code.map(|code| Json(json!({ "code": code }))).ok_or_else(|| Problem::not_found("No such title."));
    }
    app.act_in_room(act, at).map(Json).ok_or_else(|| Problem::not_found("No room, or no such act."))
}
