//! Playing, downloading, requesting, and hearing about it on the events socket.

#![allow(clippy::unwrap_used, reason = "a failed unwrap is a failed test")]

mod common;

use std::time::{Duration, Instant};

use common::{Client, INSTALLATION, MEDIA_LENGTH, media_bytes, start, start_body};
use futures_util::{SinkExt, StreamExt};
use mock_silo::PlaybackMode;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

fn file_of(client: &Client, item: &str) -> String {
    client.get(&format!("/watch/{item}")).json()["versions"][0]["file_id"].as_str().unwrap().to_owned()
}

#[test]
fn play_report_and_stop() {
    let (mock, _media) = start(|_| {});
    let mut client = Client::signed_in(&mock);
    let file = file_of(&client, "tears-of-steel");
    let started = client.post("/playback/start", &start_body(&file, "attempt-1"));
    assert_eq!(started.status, 201);
    let started = started.json();
    assert_eq!(started["outcome"], "playable", "{started}");
    // The same attempt answers the same plan.
    assert_eq!(client.post("/playback/start", &start_body(&file, "attempt-1")).json(), started);
    let session = started["session_id"].as_str().unwrap();
    let url = started["playback_plan"]["stream"]["url"].as_str().unwrap().to_owned();
    assert!(url.starts_with("/api/v2/stream/"), "{url}");

    client.set("range", "bytes=1000-1999");
    let part = client.get(&url);
    assert_eq!(part.status, 206);
    assert_eq!(part.header("content-range"), format!("bytes 1000-1999/{MEDIA_LENGTH}"));
    assert_eq!(part.bytes, media_bytes()[1000..2000]);
    client.headers.retain(|(name, _)| *name != "range");

    let sample = json!({ "installation_id": INSTALLATION, "sequence": 1, "position": 61.5, "is_paused": false });
    let applied = client.post(&format!("/playback/{session}/progress"), &sample);
    assert_eq!(applied.json()["outcome"], "applied", "{}", applied.json());
    let stop = json!({
        "installation_id": INSTALLATION,
        "stop_id": "0b9c1f3e-1111-4222-8333-444455556666",
        "sequence": 2,
        "position": 90.0,
    });
    let stopped = client.send("DELETE", &format!("/playback/{session}"), Some(&stop)).unwrap();
    assert_eq!(stopped.json()["outcome"], "stopped", "{}", stopped.json());
    let replayed = client.send("DELETE", &format!("/playback/{session}"), Some(&stop)).unwrap();
    assert_eq!(replayed.json()["outcome"], "replayed");

    let progress = client.get("/progress").json();
    let saved = progress["items"].as_array().unwrap().iter().find(|p| p["media_item_id"] == "tears-of-steel");
    assert_eq!(saved.unwrap()["position_seconds"], 90.0, "{progress}");
}

#[test]
fn refusal_and_repair() {
    let (mock, _media) = start(|_| {});
    let client = Client::signed_in(&mock);
    let file = file_of(&client, "sintel");

    mock.set_playback(PlaybackMode::Refuse);
    let refused = client.post("/playback/start", &start_body(&file, "refused"));
    assert_eq!(refused.status, 201);
    assert_eq!(refused.json()["outcome"], "adaptation_unavailable");

    mock.set_playback(PlaybackMode::FailThenRepair);
    let started = client.post("/playback/start", &start_body(&file, "broken")).json();
    let session = started["session_id"].as_str().unwrap();
    let plan = &started["playback_plan"];
    assert_eq!(client.get(plan["stream"]["url"].as_str().unwrap()).status, 500);
    let replan = json!({
        "protocol_version": 3,
        "installation_id": INSTALLATION,
        "playback_attempt_id": "broken",
        "replan_request_id": "replan-1",
        "failed_plan_id": plan["plan_id"],
        "plan_attempt_id": "try-1",
        "plan_attempt_key": plan["plan_attempt_key"].as_str().unwrap_or_default(),
        "attempted_plan_keys": [],
        "attempt_count": 1,
        "position_seconds": 0.0,
        "quality_preference": "auto",
        "selected_tracks": {},
        "client_capabilities": { "video_evidence": "declared", "audio_evidence": "declared" },
        "client_playback_context": {},
        "failure": { "classification": "network" },
    });
    let repaired = client.post(&format!("/playback/{session}/replan"), &replan);
    assert_eq!(repaired.status, 200, "{}", repaired.json());
    let url = repaired.json()["playback_plan"]["stream"]["url"].as_str().unwrap().to_owned();
    assert_eq!(client.get(&url).status, 200);
}

#[test]
fn request_a_missing_season() {
    let (mock, _media) = start(|options| options.download_time = Duration::from_millis(1500));
    let client = Client::signed_in(&mock);
    let detail = client.get("/requests/detail/series/920002").json();
    assert_eq!(detail["seasons"][1]["availability"], "missing");
    assert_eq!(detail["request"]["requestable"], true);

    let body = json!({ "media_type": "series", "tmdb_id": 920_002, "title": detail["title"], "seasons": [2] });
    let created = client.post("/requests", &body);
    assert_eq!(created.status, 201, "{}", created.json());
    assert_eq!(created.json()["status"], "pending");
    assert_eq!(client.post("/requests", &body).status, 409);
    let id = created.json()["id"].as_str().unwrap().to_owned();

    let mut percents = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    let done = loop {
        let request = client.get(&format!("/requests/{id}")).json();
        if let Some(percent) = request["download"]["percent"].as_u64() {
            percents.push(percent);
        }
        if request["status"] == "completed" {
            break request;
        }
        assert!(Instant::now() < deadline, "{request}");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(percents.is_sorted() && percents.first() < percents.last(), "{percents:?}");
    assert_eq!(done["state"], "available");
    assert_eq!(done["seasons"], json!([2]));
    let after = client.get("/requests/detail/series/920002").json();
    assert_eq!(after["seasons"][1]["availability"], "available");
    assert_eq!(after["seasons"][0]["availability"], "missing");
}

#[test]
fn download_and_read_offline_manifest() {
    let (mock, _media) = start(|_| {});
    let mut client = Client::signed_in(&mock);
    client.set("x-silo-device-id", "test-device");
    let body = json!({ "content_id": "sintel", "expected_revision": 0 });
    let created = client.post("/downloads", &body);
    assert_eq!(created.status, 202, "{}", created.json());
    let id = created.json()["items"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(client.post("/downloads", &body).status, 409);

    client.set("range", "bytes=4000-");
    let tail = client.get(&format!("/downloads/{id}/file"));
    assert_eq!(tail.status, 206);
    assert_eq!(tail.bytes, media_bytes()[4000..]);
    client.headers.retain(|(name, _)| *name != "range");

    let manifest = client.get(&format!("/downloads/{id}/manifest")).json();
    assert_eq!(manifest["integrity"]["expected_bytes"], MEDIA_LENGTH);
    for link in [&manifest["subtitles"][0]["fetch_url"], &manifest["artwork_urls"]["poster"]] {
        assert_eq!(client.get(link.as_str().unwrap()).status, 200, "{link}");
    }
    assert_eq!(client.send("DELETE", &format!("/downloads/{id}"), None).unwrap().status, 204);
    assert_eq!(client.get("/downloads").json()["items"], json!([]));
}

#[test]
fn artwork_needs_no_credentials() {
    let (mock, _media) = start(|_| {});
    let client = Client::signed_in(&mock);
    let item = client.get("/catalog/items/sintel").json();
    let anonymous = Client::anonymous(&mock);
    for field in ["poster_url", "backdrop_url"] {
        let picture = anonymous.get(item[field].as_str().unwrap());
        assert_eq!(picture.status, 200, "{field}");
        assert_eq!(picture.header("content-type"), "image/jpeg");
    }
    let tampered = item["poster_url"].as_str().unwrap().replace("sig=", "sig=0");
    assert_eq!(anonymous.get(&tampered).status, 404);
}

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn open(client: &Client, ticket: &str) -> Result<Socket, tokio_tungstenite::tungstenite::Error> {
    let url = format!("{}/api/v2/events/ws", client.base.replace("http://", "ws://"));
    let mut request = url.into_client_request()?;
    let offered = format!("silo.events.v2, silo.ticket.{ticket}");
    request.headers_mut().insert("sec-websocket-protocol", offered.parse().unwrap());
    let (socket, response) = tokio_tungstenite::connect_async(request).await?;
    assert_eq!(response.headers()["sec-websocket-protocol"], "silo.events.v2");
    Ok(socket)
}

async fn next(socket: &mut Socket) -> Message {
    tokio::time::timeout(Duration::from_secs(5), socket.next()).await.unwrap().unwrap().unwrap()
}

async fn frame(socket: &mut Socket) -> Value {
    serde_json::from_str(next(socket).await.to_text().unwrap()).unwrap()
}

#[tokio::test]
async fn ticket_socket_and_events() {
    let (mock, _media) = start(|_| {});
    let client = Client::signed_in(&mock);
    let ticket = client.post("/events/ws-ticket", &json!({})).json();
    assert_eq!(ticket["expires_in"], 30);
    let ticket = ticket["ticket"].as_str().unwrap();

    let mut socket = open(&client, ticket).await.unwrap();
    assert!(open(&client, ticket).await.is_err(), "a ticket worked twice");
    let hello = frame(&mut socket).await;
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["required_action"], "subscribe");

    let subscribe = json!({ "type": "subscribe", "request_id": "1", "channels": ["user_state", "jobs"] });
    socket.send(Message::text(subscribe.to_string())).await.unwrap();
    let subscribed = frame(&mut socket).await;
    assert_eq!(subscribed["channels"], json!(["user_state"]));
    assert_eq!(subscribed["rejected"][0]["code"], "forbidden");
    assert_eq!(frame(&mut socket).await["type"], "snapshot");

    assert_eq!(client.send("POST", "/watched/sintel", None).unwrap().status, 204);
    let event = frame(&mut socket).await;
    assert_eq!(event["event"], "user_state.changed", "{event}");
    assert_eq!(event["data"]["content_id"], "sintel");
    assert_eq!(event["data"]["change"], "watched");

    mock.close_events(4001);
    assert_eq!(frame(&mut socket).await["type"], "access_changed");
    let Message::Close(Some(close)) = next(&mut socket).await else {
        panic!("expected a close frame");
    };
    assert_eq!(u16::from(close.code), 4001);
}
