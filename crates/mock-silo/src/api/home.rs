//! What the home screen reads, and the watch positions behind it.

use axum::Json;
use axum::extract::{Path, State};
use axum::routing::{delete, get, post};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};
use serde::Deserialize;
use serde_json::{Value, json};

use super::browse::{newest, visible};
use super::{NO_CONTENT, Routes, Shared};
use crate::art::{self, ArtKind};
use crate::auth::Viewer;
use crate::card::{self, Sizes, compact};
use crate::data::{Kind, Node, fold};
use crate::page::{LIMITS, Params, Payload, paginate};
use crate::problem::Problem;
use crate::state::{App, ProfileData, stamp};

pub(super) fn routes() -> Routes {
    Routes::new()
        .route("/home/sections", get(home))
        .route("/progress", get(progress))
        .route("/progress/{id}/position", delete(clear_position))
        .route("/sync/progress", post(sync))
        .route("/calendar", get(calendar))
        .route("/history", get(history))
}

/// What the profile watched, last first. An episode is shown as its series, each title only at its newest play, and
/// the pages are cut over the plays before the others are dropped: a page can be short, or empty.
async fn history(State(app): Shared, viewer: Viewer, params: Params) -> Result<Json<Value>, Problem> {
    let sizes = Sizes::from_params(&params)?;
    let data = app.store().profile(&viewer.profile).clone();
    let mut plays: Vec<_> = data.history.iter().enumerate().collect();
    // Within a second, the play that went to the end comes first.
    plays.sort_by_key(|(place, p)| std::cmp::Reverse((p.at.as_second(), p.completed, p.at, *place)));
    let mut seen = std::collections::HashSet::new();
    let mut shown = Vec::new();
    for (_, play) in plays {
        let title = app.catalog.find(&play.item).map(Node::title).filter(|t| visible(t, viewer.child));
        shown.push((title.filter(|t| seen.insert(t.id.clone())), play));
    }
    let filter = params.filter_key(&format!("history:{}", viewer.profile));
    let window = paginate(shown, &params, &LIMITS, &filter)?;
    let page = window.info();
    let items: Vec<Value> = window
        .items
        .into_iter()
        .filter_map(|(title, play)| {
            let mut card = card::item(&app, &data, Node::Title(title?), sizes);
            card["watch"] = json!({
                "media_item_id": play.item,
                "watched_at": stamp(play.at),
                "duration_seconds": play.duration,
                "completed": play.completed,
                "source": play.source,
            });
            Some(card)
        })
        .collect();
    Ok(Json(json!({ "items": items, "page": page })))
}

pub(super) struct Section<'a> {
    pub id: &'static str,
    kind: &'static str,
    title: &'static str,
    featured: bool,
    pub items: Vec<Node<'a>>,
}

/// Half-watched titles and next episodes, one card per series, latest activity first.
fn continue_watching<'a>(app: &'a App, data: &ProfileData) -> Vec<Node<'a>> {
    let mut started: Vec<(Timestamp, Node<'a>)> = data
        .progress
        .iter()
        .filter(|(_, p)| !p.completed && p.position > 0.0)
        .filter_map(|(id, p)| Some((p.updated_at, app.catalog.find(id)?)))
        .collect();
    for series in app.catalog.titles.iter().filter(|t| t.kind == Kind::Series) {
        // The episode after the last one finished.
        let mut finished = None;
        let mut next = None;
        for (season, number) in series.episodes() {
            let node = Node::Episode(series, season, number);
            match data.progress.get(&node.id()).filter(|p| p.completed) {
                Some(p) => {
                    finished = Some(p.updated_at.max(finished.unwrap_or(p.updated_at)));
                    next = None;
                }
                None if next.is_none() => next = Some(node),
                None => {}
            }
        }
        if let (Some(at), Some(node)) = (finished, next) {
            started.push((at, node));
        }
    }
    started.retain(|(at, node)| data.dismissed.get(&node.title().id).is_none_or(|dismissed| at > dismissed));
    started.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    let mut seen = std::collections::HashSet::new();
    started.into_iter().map(|(_, node)| node).filter(|node| seen.insert(node.title().id.as_str())).collect()
}

pub(super) fn sections<'a>(app: &'a App, data: &ProfileData, child: bool) -> Vec<Section<'a>> {
    let all = newest(app, child, None);
    let listed = |map: &std::collections::BTreeMap<String, Timestamp>| -> Vec<Node<'a>> {
        let mut ids: Vec<_> = map.iter().collect();
        ids.sort_by(|a, b| b.1.cmp(a.1));
        ids.into_iter().filter_map(|(id, _)| app.catalog.find(id)).filter(|n| visible(n.title(), child)).collect()
    };
    let genre = |name: &str| {
        let name = fold(name);
        all.iter().copied().filter(|n| n.title().genres.iter().any(|g| fold(g) == name)).collect()
    };
    let mut released = all.clone();
    released.sort_by_key(|n| std::cmp::Reverse(n.title().year));
    let section = |id, kind, title, items| Section { id, kind, title, featured: kind == "recently_added", items };
    let mut continuing = continue_watching(app, data);
    continuing.retain(|n| visible(n.title(), child));
    vec![
        section("system-continue-watching", "continue_watching", "Reprendre", continuing),
        section("system-recently-added", "recently_added", "Ajouts récents", all.clone()),
        section("system-recently-released", "recently_released", "Sorties récentes", released),
        section("system-watchlist", "watchlist", "Ma liste", listed(&data.watchlist)),
        section("system-favorites", "favorites", "Favoris", listed(&data.favorites)),
        section("genre-science-fiction", "genre", "Science-fiction", genre("Science-fiction")),
        section("genre-comedie", "genre", "Comédie", genre("Comédie")),
    ]
}

async fn home(State(app): Shared, viewer: Viewer, params: Params) -> Result<Json<Value>, Problem> {
    let sizes = Sizes::from_params(&params)?;
    let limit = params.number("item_limit")?.unwrap_or(20).clamp(1, 100) as usize;
    let data = app.store().profile(&viewer.profile).clone();
    let section = |id: &str, kind: &str, title: &str, featured: bool, total: usize| {
        json!({
            "id": id,
            "section_type": kind,
            "title": title,
            "featured": featured,
            "customized": false,
            "is_custom": false,
            "item_limit": limit,
            "total_count": total,
            "has_more": total > limit,
            "items": [],
        })
    };
    let mut out: Vec<Value> = sections(&app, &data, viewer.child)
        .into_iter()
        .filter(|s| !s.items.is_empty())
        .map(|s| {
            let mut out = section(s.id, s.kind, s.title, s.featured, s.items.len());
            out["items"] = s.items.into_iter().take(limit).map(|n| card::item(&app, &data, n, sizes)).collect();
            out
        })
        .collect();
    let collections: Vec<Value> = app
        .catalog
        .collections
        .iter()
        .filter_map(|c| {
            let first = app.catalog.find(c.items.first()?)?;
            Some(compact(json!({
                "id": c.id,
                "title": c.title,
                "source": "library",
                "library_id": first.title().library_id(),
                "item_count": c.items.len(),
                "poster_is_collage": false,
                "poster_url": art::url(ArtKind::Poster, &c.id, sizes.poster()),
                "poster_thumbhash": app.art.thumbhash(ArtKind::Poster, &c.id),
                "backdrop_url": art::url(ArtKind::Backdrop, &c.id, sizes.backdrop()),
                "backdrop_thumbhash": app.art.thumbhash(ArtKind::Backdrop, &c.id),
            })))
        })
        .collect();
    let mut row = section("collections", "collection_posters", "Collections", false, collections.len());
    row["collections"] = Value::Array(collections);
    out.push(row);
    Ok(Json(json!({ "sections": out })))
}

async fn progress(State(app): Shared, viewer: Viewer, params: Params) -> Result<Json<Value>, Problem> {
    let status = params.get("status");
    if status.is_some_and(|s| !matches!(s, "in_progress" | "completed")) {
        return Err(Problem::validation("query.status", "invalid", "status must be in_progress or completed."));
    }
    let library = params.get("library_id");
    let data = app.store().profile(&viewer.profile).clone();
    let mut entries: Vec<_> = data
        .progress
        .iter()
        .filter(|(id, p)| {
            let wanted = match status {
                Some("in_progress") => !p.completed && p.position > 0.0,
                Some(_) => p.completed,
                None => true,
            };
            wanted && library.is_none_or(|l| app.catalog.find(id).is_some_and(|n| n.title().library_id() == l))
        })
        .collect();
    entries.sort_by(|a, b| b.1.updated_at.cmp(&a.1.updated_at).then(a.0.cmp(b.0)));
    let filter = params.filter_key(&format!("progress:{}", viewer.profile));
    let window = paginate(entries, &params, &LIMITS, &filter)?;
    Ok(Json(window.collection(|(id, p)| {
        json!({
            "media_item_id": id,
            "position_seconds": p.position,
            "duration_seconds": p.duration,
            "completed": p.completed,
            "updated_at": stamp(p.updated_at),
        })
    })))
}

async fn clear_position(
    State(app): Shared,
    viewer: Viewer,
    Path(id): Path<String>,
) -> Result<axum::http::StatusCode, Problem> {
    app.catalog.find(&id).ok_or_else(|| Problem::not_found("No such title."))?;
    if let Some(progress) = app.store().profile(&viewer.profile).progress.get_mut(&id) {
        progress.position = 0.0;
        progress.updated_at = Timestamp::now();
    }
    app.user_changed(&viewer.profile, &id, "progress", json!({}));
    Ok(NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SyncItem {
    client_ref: Option<String>,
    media_item_id: String,
    position_ms: i64,
    duration_ms: i64,
    updated_at: Option<Timestamp>,
    #[serde(default)]
    force_overwrite: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SyncInput {
    items: Vec<SyncItem>,
}

/// Positions recorded while the client was away.
async fn sync(State(app): Shared, viewer: Viewer, Payload(input): Payload<SyncInput>) -> Json<Value> {
    let mut failed = 0_usize;
    let total = input.items.len();
    let results: Vec<Value> = (0_usize..)
        .zip(input.items)
        .map(|(index, item)| {
            let mut out = json!({ "index": index, "media_item_id": item.media_item_id });
            if let Some(client_ref) = &item.client_ref {
                out["client_ref"] = json!(client_ref);
            }
            if app.catalog.find(&item.media_item_id).is_none() {
                failed += 1;
                out["status"] = json!("failure");
                out["failure"] = json!({
                    "type": "https://siloserver.org/docs/api/v2/problems/not_found",
                    "title": "Not found",
                    "status": 404,
                    "detail": "No such title.",
                });
                return out;
            }
            let at =
                if item.force_overwrite { Timestamp::now() } else { item.updated_at.unwrap_or_else(Timestamp::now) };
            app.store().profile(&viewer.profile).record(
                &item.media_item_id,
                item.position_ms as f64 / 1000.0,
                item.duration_ms as f64 / 1000.0,
                at,
            );
            app.user_changed(&viewer.profile, &item.media_item_id, "progress", json!({}));
            out["status"] = json!("success");
            out
        })
        .collect();
    Json(json!({
        "items": results,
        "summary": { "total": total, "succeeded": total - failed, "failed": failed },
    }))
}

/// Episodes of the running series around today, and two films due on disc.
async fn calendar(State(app): Shared, viewer: Viewer, params: Params) -> Result<Json<Value>, Problem> {
    let day = |name: &str| -> Result<Date, Problem> {
        params
            .get(name)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| Problem::validation(&format!("query.{name}"), "invalid", "A day is written YYYY-MM-DD."))
    };
    let (start, end) = (day("start")?, day("end")?);
    let last = start.saturating_add(Span::new().days(30));
    if end < start || end > last {
        return Err(Problem::validation("query.end", "out_of_range", "end is at most 30 days after start."));
    }
    // The days are those of the viewer, and of UTC when they do not say where they are.
    let zone = TimeZone::get(params.get("timezone").unwrap_or("UTC"))
        .map_err(|_| Problem::validation("query.timezone", "invalid", "timezone must be an IANA name."))?;
    let data = app.store().profile(&viewer.profile).clone();
    let today = Timestamp::now().to_zoned(zone.clone()).date();
    let shifted = |days: i64| today.saturating_add(Span::new().days(days));
    let filter = params.get("filter").unwrap_or("all");
    let mut events: Vec<(Date, Value)> = Vec::new();
    for title in &app.catalog.titles {
        if !visible(title, viewer.child)
            || filter == "watchlist" && !data.watchlist.contains_key(&title.id)
            || filter == "favorites" && !data.favorites.contains_key(&title.id)
        {
            continue;
        }
        let mut event = |aired: Date, node: Node<'_>, mut extra: Value| {
            let mut date = aired;
            // An evening in New York is the night after in Paris.
            if let Some(at) = extra["air_timezone"].as_str().and_then(|from| aired.at(21, 0, 0, 0).in_tz(from).ok()) {
                date = at.with_time_zone(zone.clone()).date();
                extra["air_at"] = json!(stamp(at.timestamp()));
            }
            if date < start || date > end {
                return;
            }
            let watched = data.progress.get(&node.id()).is_some_and(|p| p.completed);
            let mut out = json!({
                "content_id": node.id(),
                "type": node.kind(),
                "title": title.title,
                "air_date": aired.to_string(),
                "local_air_date": date.to_string(),
                "badges": [],
                "watched": watched,
                "poster_url": title.art.then(|| art::url(ArtKind::Poster, &title.id, 500)),
                "poster_thumbhash": title.art.then(|| app.art.thumbhash(ArtKind::Poster, &title.id)),
            });
            if let (Value::Object(out), Value::Object(extra)) = (&mut out, extra) {
                out.extend(extra);
            }
            events.push((date, compact(out)));
        };
        if title.show_status.as_deref() == Some("Returning Series") {
            // One episode a week, on a weekday of its own.
            let offset = (art::hash(&title.id) % 7) as i64;
            if let Some(season) = title.server_seasons().last() {
                let american = title.id == "station-halley";
                for (week, number) in (-2_i64..).zip(1..=season.episodes.len() as u32) {
                    event(
                        shifted(week * 7 + offset),
                        Node::Episode(title, season, number),
                        json!({
                            "series_id": title.id,
                            "season_number": season.number,
                            "episode_number": number,
                            "episode_title": season.episodes[number as usize - 1],
                            "air_time": if american { "21:00" } else { "20:45" },
                            "air_timezone": american.then_some("America/New_York"),
                        }),
                    );
                }
            }
        }
        for (id, days) in [("la-ville-sans-midi", 2), ("les-intermittences", 9)] {
            if title.id == id {
                event(shifted(days), Node::Title(title), json!({ "badges": ["digital"] }));
            }
        }
    }
    events.sort_by_key(|e| e.0);
    let mut days: Vec<Value> = Vec::new();
    for (date, item) in events {
        let date = date.to_string();
        match days.last_mut().filter(|d| d["date"] == date.as_str()) {
            Some(day) => {
                if let Some(items) = day["items"].as_array_mut() {
                    items.push(item);
                }
            }
            None => days.push(json!({ "date": date, "items": [item] })),
        }
    }
    Ok(Json(json!({ "events": days })))
}
