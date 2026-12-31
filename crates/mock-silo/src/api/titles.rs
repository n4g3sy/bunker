//! Title pages: detail, seasons, episodes, versions, request state and people.

use axum::Json;
use axum::extract::{Path, State};
use axum::routing::get;
use serde_json::{Value, json};

use super::browse::visible;
use super::{Routes, Shared, requests};
use crate::auth::Viewer;
use crate::card::{self, Sizes};
use crate::data::{Kind, Node, Title};
use crate::page::Params;
use crate::problem::Problem;
use crate::state::App;

pub(super) fn routes() -> Routes {
    Routes::new()
        .route("/catalog/items/{id}", get(item))
        .route("/catalog/items/{id}/episodes", get(episodes))
        .route("/catalog/items/{id}/versions", get(versions))
        .route("/catalog/items/{id}/request-state", get(request_state))
        .route("/catalog/series/{id}/seasons", get(seasons))
        .route("/catalog/people/{id}", get(person))
        .route("/recommendations/similar/{id}", get(similar))
}

/// The titles of the same kind that share the most genres.
async fn similar(
    State(app): Shared,
    viewer: Viewer,
    params: Params,
    Path(id): Path<String>,
) -> Result<Json<Value>, Problem> {
    let sizes = Sizes::from_params(&params)?;
    let title = find(&app, &viewer, &id)?.title();
    let shared = |other: &Title| other.genres.iter().filter(|g| title.genres.contains(g)).count();
    let mut found: Vec<(usize, &Title)> = app
        .catalog
        .titles
        .iter()
        .filter(|t| t.id != title.id && t.kind == title.kind && visible(t, viewer.child))
        .map(|t| (shared(t), t))
        .filter(|(count, _)| *count > 0)
        .collect();
    found.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
    let data = app.store().profile(&viewer.profile).clone();
    let items: Vec<Value> =
        found.into_iter().take(20).map(|(_, t)| card::item(&app, &data, Node::Title(t), sizes)).collect();
    Ok(Json(json!({ "items": items })))
}

pub(super) fn find<'a>(app: &'a App, viewer: &Viewer, id: &str) -> Result<Node<'a>, Problem> {
    find_for(app, viewer.child, id)
}

pub(super) fn find_for<'a>(app: &'a App, child: bool, id: &str) -> Result<Node<'a>, Problem> {
    app.catalog.find(id).filter(|n| visible(n.title(), child)).ok_or_else(|| Problem::not_found("No such title."))
}

async fn item(
    State(app): Shared,
    viewer: Viewer,
    params: Params,
    Path(id): Path<String>,
) -> Result<Json<Value>, Problem> {
    let sizes = Sizes::from_params(&params)?;
    let node = find(&app, &viewer, &id)?;
    let data = app.store().profile(&viewer.profile).clone();
    Ok(Json(card::detail(&app, &data, node, sizes)))
}

/// Episodes of a season, and of nothing else: the server does not know a series here.
async fn episodes(
    State(app): Shared,
    viewer: Viewer,
    params: Params,
    Path(id): Path<String>,
) -> Result<Json<Value>, Problem> {
    let sizes = Sizes::from_params(&params)?;
    let Node::Season(title, season) = find(&app, &viewer, &id)? else {
        return Err(Problem::not_found("Item not found"));
    };
    let data = app.store().profile(&viewer.profile).clone();
    let items: Vec<Value> = title
        .episodes()
        .filter(|(s, _)| s.number == season.number)
        .filter_map(|(s, n)| card::episode(&app, &data, Node::Episode(title, s, n), sizes))
        .collect();
    Ok(Json(json!({ "items": items, "page": { "has_more": false } })))
}

async fn versions(State(app): Shared, viewer: Viewer, Path(id): Path<String>) -> Result<Json<Value>, Problem> {
    let node = find(&app, &viewer, &id)?;
    let items: Vec<Value> = card::version(&app, node).into_iter().collect();
    Ok(Json(json!({ "items": items, "page": { "has_more": false } })))
}

async fn seasons(
    State(app): Shared,
    viewer: Viewer,
    params: Params,
    Path(id): Path<String>,
) -> Result<Json<Value>, Problem> {
    let sizes = Sizes::from_params(&params)?;
    let title = find(&app, &viewer, &id)?.title();
    if title.kind != Kind::Series {
        return Err(Problem::not_found("No such series."));
    }
    let data = app.store().profile(&viewer.profile).clone();
    let items: Vec<Value> = title.server_seasons().map(|s| card::season(&app, &data, title, s, sizes)).collect();
    Ok(Json(json!({ "items": items, "page": { "has_more": false } })))
}

/// Whether the seasons the server lacks can be asked for.
async fn request_state(State(app): Shared, viewer: Viewer, Path(id): Path<String>) -> Result<Json<Value>, Problem> {
    let title = find(&app, &viewer, &id)?.title();
    let missing = requests::lacking_seasons(&app, title);
    // A title has one open request at most, so nothing else can be asked for meanwhile.
    let requested = requests::open_seasons(&app, title);
    let open = if requested.is_some() { Vec::new() } else { missing.clone() };
    let state = if !open.is_empty() {
        "requestable"
    } else if !missing.is_empty() {
        "requested"
    } else {
        "none"
    };
    let covered = requested.unwrap_or_default();
    let season = open.first().or(covered.first()).or(missing.first()).copied().unwrap_or(0);
    let mut out = json!({
        "state": state,
        "season_number": season,
        "requested_by_viewer": state == "requested",
        "following": false,
    });
    if state != "none" {
        out["tmdb_id"] = json!(title.tmdb_id);
    }
    if state == "requestable" {
        out["request"] = json!({
            "media_type": "series",
            "tmdb_id": title.tmdb_id,
            "title": title.title,
            "seasons": open,
        });
    }
    Ok(Json(out))
}

async fn person(State(app): Shared, _viewer: Viewer, Path(id): Path<String>) -> Result<Json<Value>, Problem> {
    card::person(&app, &id).map(Json).ok_or_else(|| Problem::not_found("No such person."))
}
