//! Personal collections, a library's curated collections and the box sets found by search.

use axum::Json;
use axum::extract::{Path, State};
use axum::routing::get;
use serde_json::{Value, json};

use super::{Routes, Shared};
use crate::art::{self, ArtKind};
use crate::auth::Viewer;
use crate::card::{self, Sizes, compact};
use crate::data::{BoxSet, Collection, Node, Title, fold};
use crate::page::{LIMITS, Params, paginate};
use crate::problem::Problem;
use crate::state::App;

/// The collections the first profile made itself.
const PERSONAL: [&str; 2] = ["col-nuits-blanches", "col-en-famille"];
/// The collections the films library shows to everyone.
const CURATED: [&str; 3] = ["col-bord-de-mer", "col-courts-blender", "col-en-famille"];
const CURATED_LIBRARY: &str = "1";
const SINCE: &str = "2026-03-14T18:00:00.000Z";

pub(super) fn routes() -> Routes {
    Routes::new()
        .route("/collections", get(personal))
        .route("/collections/server", get(server))
        .route("/collections/{id}", get(personal_one))
        .route("/collections/{id}/items", get(personal_items))
        .route("/catalog/box-sets", get(box_sets))
        .route("/catalog/box-sets/{id}", get(box_set))
        .route("/library/{id}/collections", get(library_tab))
        .route("/library/{id}/collections/{collection_id}/items", get(library_items))
}

fn members<'a>(app: &'a App, ids: &'a [String], viewer: &'a Viewer) -> impl Iterator<Item = &'a Title> {
    ids.iter().filter_map(|id| app.catalog.title(id)).filter(|t| super::browse::visible(t, viewer.child))
}

fn poster(app: &App, into: &mut Value, id: &str) {
    into["poster_url"] = json!(art::url(ArtKind::Poster, id, 500));
    into["poster_thumbhash"] = json!(app.art.thumbhash(ArtKind::Poster, id));
    into["poster_is_collage"] = json!(false);
}

fn owns(app: &App, viewer: &Viewer) -> bool {
    app.catalog.profiles.first().is_some_and(|p| p.id == viewer.profile)
}

fn own<'a>(app: &'a App, viewer: &Viewer) -> impl Iterator<Item = &'a Collection> {
    let owner = owns(app, viewer);
    app.catalog.collections.iter().filter(move |c| owner && PERSONAL.contains(&c.id.as_str()))
}

/// `PersonalCollection`. Its null members are part of the contract.
fn personal_view(app: &App, viewer: &Viewer, order: usize, c: &Collection, contains: Option<&str>) -> Value {
    let mut out = json!({
        "id": c.id,
        "name": c.title,
        "description": "",
        "collection_type": "manual",
        "profile_id": viewer.profile,
        "creator_profile_id": viewer.profile,
        "group_id": null,
        "include_in_server_collections": false,
        "is_shared": false,
        "item_count": members(app, &c.items, viewer).count(),
        "sort_order": order,
        "sort_config": null,
        "query_definition": null,
        "source_url": "",
        "sync_cadence": "",
        "sync_schedule": "",
        "last_sync_at": null,
        "last_sync_message": "",
        "last_sync_status": "",
        "next_sync_at": null,
        "created_at": SINCE,
        "updated_at": SINCE,
    });
    poster(app, &mut out, &c.id);
    if let Some(item) = contains {
        out["contains"] = json!(c.items.iter().any(|i| i == item));
    }
    out
}

async fn personal(State(app): Shared, viewer: Viewer, params: Params) -> Json<Value> {
    let contains = params.get("contains_item");
    let items: Vec<Value> =
        own(&app, &viewer).enumerate().map(|(order, c)| personal_view(&app, &viewer, order, c, contains)).collect();
    Json(json!({ "items": items, "groups": [], "page": { "has_more": false } }))
}

fn find_own<'a>(app: &'a App, viewer: &Viewer, id: &str) -> Result<&'a Collection, Problem> {
    own(app, viewer).find(|c| c.id == id).ok_or_else(|| Problem::not_found("No such collection."))
}

async fn personal_one(State(app): Shared, viewer: Viewer, Path(id): Path<String>) -> Result<Json<Value>, Problem> {
    let collection = find_own(&app, &viewer, &id)?;
    Ok(Json(personal_view(&app, &viewer, 0, collection, None)))
}

/// Members only name their title: the client reads each card from the catalog.
async fn personal_items(
    State(app): Shared,
    viewer: Viewer,
    params: Params,
    Path(id): Path<String>,
) -> Result<Json<Value>, Problem> {
    let collection = find_own(&app, &viewer, &id)?;
    let items: Vec<Value> = (0_u32..)
        .zip(members(&app, &collection.items, &viewer))
        .map(|(position, t)| {
            json!({
                "collection_id": collection.id,
                "media_item_id": t.id,
                "position": position,
                "title": t.title,
                "added_at": SINCE,
            })
        })
        .collect();
    let filter = params.filter_key(&format!("collection:{id}"));
    let window = paginate(items, &params, &LIMITS, &filter)?;
    Ok(Json(window.collection(|v| v)))
}

/// The fields `CatalogBoxSet` and `CatalogBoxSetDetail` share.
fn box_set_view(app: &App, viewer: &Viewer, set: &BoxSet) -> Value {
    let data = app.store().profile(&viewer.profile).clone();
    let films: Vec<&Title> = members(app, &set.items, viewer).collect();
    let mut out = json!({
        "id": set.id,
        "library_id": CURATED_LIBRARY,
        "title": set.name,
        "overview": (!set.overview.is_empty()).then_some(&set.overview),
        "movie_count": films.len(),
        "played_count": films.iter().filter(|t| data.progress.get(&t.id).is_some_and(|p| p.completed)).count(),
        "first_year": films.iter().filter_map(|t| t.year).min(),
        "last_year": films.iter().filter_map(|t| t.year).max(),
        "backdrop_url": art::url(ArtKind::Backdrop, &set.id, 1280),
        "backdrop_thumbhash": app.art.thumbhash(ArtKind::Backdrop, &set.id),
    });
    poster(app, &mut out, &set.id);
    if let Some(map) = out.as_object_mut() {
        map.remove("poster_is_collage");
    }
    compact(out)
}

/// Box sets have no listing: they are found by name, or through two of their films.
async fn box_sets(State(app): Shared, viewer: Viewer, params: Params) -> Result<Json<Value>, Problem> {
    let words: Vec<String> = fold(params.get("q").unwrap_or_default()).split_whitespace().map(str::to_owned).collect();
    if words.is_empty() {
        return Err(Problem::validation("query.q", "required", "expected a non-blank search query"));
    }
    let limit = params.number("limit")?.unwrap_or(5);
    if !(1..=20).contains(&limit) {
        return Err(Problem::validation("query.limit", "out_of_range", "limit runs from 1 to 20."));
    }
    let matches = |text: &str| {
        let text = fold(text);
        words.iter().all(|w| text.contains(w.as_str()))
    };
    let library = params.get("library_id");
    let items: Vec<Value> = app
        .catalog
        .box_sets
        .iter()
        .filter(|_| library.is_none_or(|l| l == CURATED_LIBRARY))
        .filter(|set| {
            matches(&set.name) || members(&app, &set.items, &viewer).filter(|t| matches(&t.title)).count() >= 2
        })
        .take(usize::try_from(limit).unwrap_or(20))
        .map(|set| box_set_view(&app, &viewer, set))
        .collect();
    Ok(Json(json!({ "items": items })))
}

async fn box_set(
    State(app): Shared,
    viewer: Viewer,
    params: Params,
    Path(id): Path<String>,
) -> Result<Json<Value>, Problem> {
    let set = app.catalog.box_sets.iter().find(|s| s.id == id);
    let set = set.ok_or_else(|| Problem::not_found("No such box set."))?;
    let sizes = Sizes::from_params(&params)?;
    let data = app.store().profile(&viewer.profile).clone();
    let mut out = box_set_view(&app, &viewer, set);
    let items: Vec<Value> =
        members(&app, &set.items, &viewer).map(|t| card::item(&app, &data, Node::Title(t), sizes)).collect();
    out["items"] = json!(items);
    Ok(Json(out))
}

fn curated<'a>(app: &'a App, library: &'a str) -> impl Iterator<Item = &'a Collection> {
    app.catalog.collections.iter().filter(move |c| library == CURATED_LIBRARY && CURATED.contains(&c.id.as_str()))
}

/// `LibraryCollectionTab`.
async fn library_tab(State(app): Shared, viewer: Viewer, Path(id): Path<String>) -> Result<Json<Value>, Problem> {
    if !app.catalog.libraries.iter().any(|l| l.id == id) {
        return Err(Problem::not_found("No such library."));
    }
    let collections: Vec<Value> = curated(&app, &id)
        .zip(0_u32..)
        .map(|(c, order)| {
            let mut out = json!({
                "id": c.id,
                "title": c.title,
                "slug": c.id.trim_start_matches("col-"),
                "description": "",
                "collection_type": "manual",
                "library_id": id,
                "library_ids": [id],
                "featured": order == 0,
                "group_id": null,
                "item_count": members(&app, &c.items, &viewer).count(),
                "sort_order": order,
                "sort_config": null,
                "query_definition": null,
                "source_config": null,
                "source_url": "",
                "management_key": "",
                "management_mode": "manual",
                "management_source": "",
                "last_sync_message": "",
                "last_sync_status": "",
                "visibility": "visible",
                "backdrop_url": art::url(ArtKind::Backdrop, &c.id, 1280),
                "created_at": SINCE,
                "updated_at": SINCE,
            });
            poster(&app, &mut out, &c.id);
            out
        })
        .collect();
    Ok(Json(json!({ "library_id": id, "groups": [], "collections": collections })))
}

/// `ServerCollectionsOutputBody`: what every library shows.
async fn server(State(app): Shared, viewer: Viewer) -> Json<Value> {
    let libraries: Vec<Value> = app
        .catalog
        .libraries
        .iter()
        .filter_map(|l| {
            let collections: Vec<Value> = curated(&app, &l.id)
                .map(|c| {
                    let mut out = json!({
                        "id": c.id,
                        "title": c.title,
                        "item_count": members(&app, &c.items, &viewer).count(),
                    });
                    poster(&app, &mut out, &c.id);
                    out
                })
                .collect();
            (!collections.is_empty()).then(|| {
                json!({
                    "library_id": l.id,
                    "library_name": l.name,
                    "total_count": collections.len(),
                    "collections": collections,
                })
            })
        })
        .collect();
    Json(json!({ "libraries": libraries }))
}

async fn library_items(
    State(app): Shared,
    viewer: Viewer,
    params: Params,
    Path((library, id)): Path<(String, String)>,
) -> Result<Json<Value>, Problem> {
    let collection = curated(&app, &library).find(|c| c.id == id);
    let collection = collection.ok_or_else(|| Problem::not_found("No such collection."))?;
    let sizes = Sizes::from_params(&params)?;
    let data = app.store().profile(&viewer.profile).clone();
    let films: Vec<&Title> = members(&app, &collection.items, &viewer).collect();
    let filter = params.filter_key(&format!("library-collection:{library}:{id}:{}", viewer.profile));
    let window = paginate(films, &params, &LIMITS, &filter)?;
    Ok(Json(window.collection(|t| card::item(&app, &data, Node::Title(t), sizes))))
}
