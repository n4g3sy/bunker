//! Signing in, the household profiles, and the switches that break the connection.

#![allow(clippy::unwrap_used, reason = "a failed unwrap is a failed test")]

mod common;

use std::collections::HashSet;

use common::{Client, start};
use mock_silo::{PASSWORD, USERNAME};
use serde_json::{Value, json};

#[test]
fn device_flow_and_password() {
    let (mock, _media) = start(|_| {});
    let client = Client::anonymous(&mock);
    assert_eq!(client.get("/catalog").status, 401);
    let wrong = client.post("/auth/login", &json!({ "username": USERNAME, "password": "nope" }));
    assert_eq!(wrong.status, 401);
    assert_eq!(wrong.header("content-type"), "application/problem+json");

    let started = client.post("/auth/device/start", &json!({ "device_name": "Salon" }));
    assert_eq!(started.status, 201);
    let started = started.json();
    let user_code = started["user_code"].as_str().unwrap();
    assert_eq!(user_code.len(), 9);
    assert_eq!(user_code.chars().filter(char::is_ascii_digit).count(), 8);
    let poll = json!({ "device_code": started["device_code"] });
    assert_eq!(client.post("/auth/device/poll", &poll).json()["status"], "pending");
    assert!(mock.approve());
    let approved = client.post("/auth/device/poll", &poll).json();
    assert_eq!(approved["status"], "approved");
    assert!(approved["tokens"]["access_token"].is_string());
    // The tokens are handed out once.
    let again = client.post("/auth/device/poll", &poll).json();
    assert_eq!(again["status"], "consumed");
    assert!(again.get("tokens").is_none());
}

#[test]
fn refresh_rotates() {
    let (mock, _media) = start(|_| {});
    let mut client = Client::anonymous(&mock);
    let tokens = client.post("/auth/login", &json!({ "username": USERNAME, "password": PASSWORD })).json();
    client.authorize(tokens["access_token"].as_str().unwrap());
    client.set("x-profile-id", "pr-camille");
    assert_eq!(client.get("/progress").status, 200);

    mock.expire_tokens();
    let expired = client.get("/progress");
    assert_eq!(expired.status, 401);

    let refresh = json!({ "refresh_token": tokens["refresh_token"] });
    let renewed = client.post("/auth/refresh", &refresh);
    assert_eq!(renewed.status, 200);
    let renewed = renewed.json();
    assert_ne!(renewed["refresh_token"], tokens["refresh_token"]);
    client.authorize(renewed["access_token"].as_str().unwrap());
    assert_eq!(client.get("/progress").status, 200);
    // A refresh token works once.
    assert_eq!(client.post("/auth/refresh", &refresh).status, 401);
}

#[test]
fn profile_with_a_pin() {
    let (mock, _media) = start(|_| {});
    let mut client = Client::signed_in(&mock);
    let pin = json!({ "pin": "1234" });
    let right = client.post("/profiles/pr-salome/verify-pin", &pin).json();
    client.set("x-profile-id", "pr-salome");
    // Naming the locked profile is refused everywhere, even to unlock it.
    for locked in
        [client.get("/progress"), client.get("/profiles"), client.post("/profiles/pr-salome/verify-pin", &pin)]
    {
        assert_eq!(locked.status, 403);
        assert!(locked.json()["type"].as_str().unwrap().ends_with("/profile_verification_required"));
    }

    assert_eq!(right["valid"], true);
    client.set("x-profile-token", right["profile_token"].as_str().unwrap());
    let wrong = client.post("/profiles/pr-salome/verify-pin", &json!({ "pin": "0000" }));
    assert_eq!(wrong.json()["valid"], false);
    assert_eq!(client.get("/progress").status, 200);
}

#[test]
fn catalog_pages_reach_every_title() {
    let (mock, _media) = start(|options| options.extra_titles = 500);
    let client = Client::signed_in(&mock);
    let mut seen = HashSet::new();
    let mut path = "/catalog?limit=200&sort=title".to_owned();
    loop {
        let page = client.get(&path).json();
        for item in page["items"].as_array().unwrap() {
            assert!(seen.insert(item["content_id"].as_str().unwrap().to_owned()), "a title came twice");
        }
        if page["page"]["has_more"] == Value::Bool(false) {
            assert_eq!(page["total"].as_u64().unwrap(), seen.len() as u64);
            break;
        }
        let cursor = page["page"]["next_cursor"].as_str().unwrap();
        path = format!("/catalog?limit=200&sort=title&cursor={cursor}");
    }
    assert!(seen.len() > 570, "{} titles", seen.len());
    assert!(seen.contains("sintel"));
    // A cursor belongs to the filters that made it.
    let first = client.get("/catalog?limit=2").json();
    let cursor = first["page"]["next_cursor"].as_str().unwrap();
    assert_eq!(client.get(&format!("/catalog?limit=2&type=series&cursor={cursor}")).status, 400);
}

#[test]
fn offline_and_restart() {
    let (mut mock, _media) = start(|_| {});
    let client = Client::signed_in(&mock);
    assert_eq!(client.send("PUT", "/watchlist/sintel", None).unwrap().status, 204);

    mock.set_offline(true);
    assert!(client.send("GET", "/progress", None).is_err());
    // The switches stay reachable, so that a script can come back.
    assert_eq!(client.get("/mock/state").status, 200);
    assert_eq!(client.post("/mock/offline?on=false", &json!({})).status, 204);
    assert_eq!(client.get("/progress").status, 200);

    let url = mock.url();
    mock.stop();
    assert!(client.send("GET", "/progress", None).is_err());
    mock.resume().unwrap();
    assert_eq!(mock.url(), url);
    // Tokens and lists are still known.
    assert_eq!(client.get("/watchlist/sintel").status, 200);
}

#[test]
fn injected_failures_and_the_log() {
    let (mock, _media) = start(|_| {});
    let client = Client::signed_in(&mock);
    mock.fail("/catalog", 500, 1);
    assert_eq!(client.get("/catalog").status, 500);
    assert_eq!(client.get("/catalog").status, 200);
    let log = serde_json::to_string(&client.get("/mock/log").json()).unwrap();
    assert!(log.contains("/api/v2/catalog"));
    assert!(!log.contains("mta."), "a token reached the log");
}
