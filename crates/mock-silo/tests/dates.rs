//! What was watched and what comes out: the two answers whose days depend on where the profile is.

#![allow(clippy::unwrap_used, reason = "a failed unwrap is a failed test")]

mod common;

use std::collections::HashSet;

use common::{Client, start};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde_json::{Value, json};

fn items(page: &Value) -> &Vec<Value> {
    page["items"].as_array().unwrap()
}

#[test]
fn history_has_each_title_once() {
    let (mock, _media) = start(|_| {});
    let client = Client::signed_in(&mock);
    let page = client.get("/history?limit=200").json();
    assert_eq!(page["page"]["has_more"], false);
    let ids: Vec<_> = items(&page).iter().map(|i| i["content_id"].as_str().unwrap()).collect();
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
    // An episode is behind the card of its series.
    let first = &items(&page)[0];
    assert_eq!((&first["type"], &first["content_id"]), (&json!("series"), &json!("station-halley")));
    assert_eq!(first["watch"]["media_item_id"], "station-halley:1:4");
    let times: Vec<_> = items(&page).iter().map(|i| i["watch"]["watched_at"].as_str().unwrap()).collect();
    assert!(times.is_sorted_by(|a, b| a >= b));

    // Unwatched, a title is still one that was watched.
    assert_eq!(client.post("/watched/sintel", &json!({})).status, 204);
    assert_eq!(client.send("DELETE", "/watched/sintel", None).unwrap().status, 204);
    let page = client.get("/history?limit=200").json();
    assert_eq!(items(&page)[0]["watch"]["source"], "manual");
    assert_eq!(items(&page)[0]["content_id"], "sintel");
}

#[test]
fn a_page_of_history_may_be_empty() {
    let (mock, _media) = start(|_| {});
    let client = Client::signed_in(&mock);
    let whole = items(&client.get("/history?limit=200").json()).len();
    let (mut found, mut empty) = (0, 0);
    let mut path = "/history?limit=2".to_owned();
    loop {
        let page = client.get(&path).json();
        found += items(&page).len();
        empty += usize::from(items(&page).is_empty());
        let Some(cursor) = page["page"]["next_cursor"].as_str() else { break };
        path = format!("/history?limit=2&cursor={cursor}");
    }
    assert_eq!(found, whole);
    assert!(empty > 0, "a series watched at once fills whole pages");
    assert_eq!(client.get("/history?limit=201").status, 422);
}

#[test]
fn days_of_the_calendar_are_those_of_the_viewer() {
    let (mock, _media) = start(|_| {});
    let client = Client::signed_in(&mock);
    let events = |name: &str| -> Vec<Value> {
        let zone = TimeZone::get(name).unwrap();
        let start = Timestamp::now().to_zoned(zone).date();
        let end = start.saturating_add(jiff::Span::new().days(30));
        let days = client.get(&format!("/calendar?start={start}&end={end}&timezone={name}")).json();
        let days = days["events"].as_array().unwrap();
        for day in days {
            assert!(items(day).iter().all(|i| i["local_air_date"] == day["date"]));
        }
        days.iter().flat_map(|day| items(day).clone()).collect()
    };
    let halley = |all: &[Value]| -> Value { all.iter().find(|e| e["series_id"] == "station-halley").unwrap().clone() };
    let paris = halley(&events("Europe/Paris"));
    assert_ne!(paris["air_date"], paris["local_air_date"], "nine in the evening in New York is the night in Paris");
    assert!(paris["air_at"].is_string());
    let home = halley(&events("America/New_York"));
    assert_eq!(home["air_date"], home["local_air_date"]);

    let status = |query: &str| client.get(&format!("/calendar?{query}")).status;
    assert_eq!(status("start=2026-01-01&end=2026-01-31"), 200);
    assert_eq!(status("start=2026-01-01&end=2026-02-01"), 422);
    assert_eq!(status("start=2026-01-01&end=2026-01-31&timezone=Nowhere"), 422);
}
