//! Watchlist, favorites and watched marks.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post, put};
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};

use super::titles::find;
use super::{NO_CONTENT, Routes, Shared};
use crate::auth::Viewer;
use crate::card::{self, Sizes};
use crate::data::Node;
use crate::page::{LIMITS, Params, Payload, paginate};
use crate::problem::Problem;
use crate::state::{App, ProfileData, Progress, stamp};

#[derive(Clone, Copy)]
enum List {
    Watchlist,
    Favorites,
}

impl List {
    fn of(self, data: &mut ProfileData) -> &mut BTreeMap<String, Timestamp> {
        match self {
            List::Watchlist => &mut data.watchlist,
            List::Favorites => &mut data.favorites,
        }
    }
}

pub(super) fn routes() -> Routes {
    let list = |routes: Routes, path: &str, list: List| {
        routes
            .route(
                path,
                get(move |app: Shared, viewer: Viewer, params: Params| async move {
                    page(&app.0, list, &viewer, &params).map(Json)
                })
                .patch(
                    move |app: Shared, viewer: Viewer, Payload(input): Payload<Batch>| async move {
                        batch(&app.0, list, &viewer, input)
                    },
                ),
            )
            .route(
                &format!("{path}/{{id}}"),
                get(move |app: Shared, viewer: Viewer, Path(id): Path<String>| async move {
                    entry(&app.0, list, &viewer, &id).map(Json)
                })
                .put(move |app: Shared, viewer: Viewer, Path(id): Path<String>| async move {
                    add(&app.0, list, &viewer, &id)
                })
                .delete(move |app: Shared, viewer: Viewer, Path(id): Path<String>| async move {
                    remove(&app.0, list, &viewer, &id);
                    NO_CONTENT
                }),
            )
    };
    let routes = list(Routes::new(), "/watchlist", List::Watchlist);
    list(routes, "/favorites", List::Favorites)
        .route("/home/dismissals/{surface}/{id}", put(dismiss))
        .route("/watched", patch(watched_batch))
        .route("/watched/{id}", post(watched).delete(unwatched))
        .route("/ratings/{id}", get(rating).put(rate).delete(unrate))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RatingSet {
    rating: u8,
}

async fn rating(State(app): Shared, viewer: Viewer, Path(id): Path<String>) -> Result<Json<Value>, Problem> {
    let known = app.store().profile(&viewer.profile).ratings.get(&id).copied();
    let (rating, at) = known.ok_or_else(|| Problem::not_found("Not rated."))?;
    Ok(Json(json!({ "item_id": id, "rating": rating, "rated_at": stamp(at) })))
}

async fn rate(
    State(app): Shared,
    viewer: Viewer,
    Path(id): Path<String>,
    Payload(input): Payload<RatingSet>,
) -> Result<StatusCode, Problem> {
    find(&app, &viewer, &id)?;
    if !(1..=10).contains(&input.rating) {
        return Err(Problem::validation("body.rating", "out_of_range", "A rating runs from 1 to 10."));
    }
    app.store().profile(&viewer.profile).ratings.insert(id, (input.rating, Timestamp::now()));
    Ok(NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Dismissal {
    progress_updated_at: Option<Timestamp>,
    series_id: Option<String>,
}

async fn dismiss(
    State(app): Shared,
    viewer: Viewer,
    Path((surface, id)): Path<(String, String)>,
    Payload(input): Payload<Dismissal>,
) -> Result<StatusCode, Problem> {
    let title = find(&app, &viewer, &id)?.title().id.clone();
    let named = match surface.as_str() {
        "continue_watching" => input.progress_updated_at.is_some(),
        "next_up" => input.series_id.is_some(),
        _ => false,
    };
    if !named {
        return Err(Problem::validation("body", "required", "Say which card."));
    }
    app.store().profile(&viewer.profile).dismissed.insert(title, Timestamp::now());
    Ok(NO_CONTENT)
}

async fn unrate(State(app): Shared, viewer: Viewer, Path(id): Path<String>) -> StatusCode {
    app.store().profile(&viewer.profile).ratings.remove(&id);
    NO_CONTENT
}

fn page(app: &App, list: List, viewer: &Viewer, params: &Params) -> Result<Value, Problem> {
    let sizes = Sizes::from_params(params)?;
    let data = app.store().profile(&viewer.profile).clone();
    let map = match list {
        List::Watchlist => &data.watchlist,
        List::Favorites => &data.favorites,
    };
    let mut ids: Vec<(&String, &Timestamp)> = map.iter().collect();
    ids.sort_by(|a, b| b.1.cmp(a.1).then(b.0.cmp(a.0)));
    let nodes: Vec<Node<'_>> = ids.into_iter().filter_map(|(id, _)| app.catalog.find(id)).collect();
    let filter = params.filter_key(&format!("list:{}:{}", list as u8, viewer.profile));
    let window = paginate(nodes, params, &LIMITS, &filter)?;
    Ok(window.collection(|n| card::item(app, &data, n, sizes)))
}

fn entry(app: &App, list: List, viewer: &Viewer, id: &str) -> Result<Value, Problem> {
    let added = list
        .of(app.store().profile(&viewer.profile))
        .get(id)
        .copied()
        .ok_or_else(|| Problem::not_found("Not in this list."))?;
    Ok(json!({ "item_id": id, "added_at": stamp(added) }))
}

fn add(app: &App, list: List, viewer: &Viewer, id: &str) -> Result<StatusCode, Problem> {
    find(app, viewer, id)?;
    list.of(app.store().profile(&viewer.profile)).entry(id.to_owned()).or_insert_with(Timestamp::now);
    announce(app, list, viewer, id, true);
    Ok(NO_CONTENT)
}

fn remove(app: &App, list: List, viewer: &Viewer, id: &str) {
    if list.of(app.store().profile(&viewer.profile)).remove(id).is_some() {
        announce(app, list, viewer, id, false);
    }
}

fn announce(app: &App, list: List, viewer: &Viewer, id: &str, member: bool) {
    let (change, flag) = match list {
        List::Watchlist => ("watchlist", "in_watchlist"),
        List::Favorites => ("favorite", "is_favorite"),
    };
    app.user_changed(&viewer.profile, id, change, json!({ flag: member }));
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    #[serde(default)]
    add: Vec<String>,
    #[serde(default)]
    remove: Vec<String>,
}

fn batch(app: &App, list: List, viewer: &Viewer, input: Batch) -> Result<StatusCode, Problem> {
    for id in &input.add {
        add(app, list, viewer, id)?;
    }
    for id in &input.remove {
        remove(app, list, viewer, id);
    }
    Ok(NO_CONTENT)
}

/// Marks a film, an episode, or every episode of a season or series.
fn mark(app: &App, viewer: &Viewer, id: &str, completed: bool) -> Result<(), Problem> {
    let node = find(app, viewer, id)?;
    let title = node.title();
    let targets: Vec<Node<'_>> = match node {
        Node::Episode(..) => vec![node],
        Node::Season(_, season) => title
            .episodes()
            .filter(|(s, _)| s.number == season.number)
            .map(|(s, n)| Node::Episode(title, s, n))
            .collect(),
        Node::Title(_) if node.kind() == "series" => {
            title.episodes().map(|(s, n)| Node::Episode(title, s, n)).collect()
        }
        Node::Title(_) => vec![node],
    };
    let now = Timestamp::now();
    let mut store = app.store();
    let data = store.profile(&viewer.profile);
    for &target in &targets {
        if completed {
            data.progress.insert(
                target.id(),
                Progress { position: 0.0, duration: app.duration_of(target), completed: true, updated_at: now },
            );
            data.watched(&target.id(), "manual");
            // A finished film leaves the watchlist, as with the server's default setting.
            if target.kind() == "movie" {
                data.watchlist.remove(&target.id());
            }
        } else {
            data.progress.remove(&target.id());
        }
    }
    drop(store);
    for target in targets {
        app.user_changed(&viewer.profile, &target.id(), "watched", json!({ "played": completed }));
    }
    Ok(())
}

async fn watched(State(app): Shared, viewer: Viewer, Path(id): Path<String>) -> Result<StatusCode, Problem> {
    mark(&app, &viewer, &id, true).map(|()| NO_CONTENT)
}

async fn unwatched(State(app): Shared, viewer: Viewer, Path(id): Path<String>) -> Result<StatusCode, Problem> {
    mark(&app, &viewer, &id, false).map(|()| NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WatchedBatch {
    #[serde(default)]
    watched: Vec<String>,
    #[serde(default)]
    unwatched: Vec<String>,
}

async fn watched_batch(
    State(app): Shared,
    viewer: Viewer,
    Payload(input): Payload<WatchedBatch>,
) -> Result<StatusCode, Problem> {
    for id in &input.watched {
        mark(&app, &viewer, id, true)?;
    }
    for id in &input.unwatched {
        mark(&app, &viewer, id, false)?;
    }
    Ok(NO_CONTENT)
}
