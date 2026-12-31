//! Media requests and discovery. A request's life is computed from the clock, so that the
//! download percentage moves without anything running in the background.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Routes, Shared};
use crate::art::hash;
use crate::auth::Viewer;
use crate::card::compact;
use crate::data::{Kind, Title, fold};
use crate::page::{Limits, Params, Payload, paginate};
use crate::problem::Problem;
use crate::state::{App, MediaRequest, stamp};

const DOWNLOAD_BYTES: u64 = 8_000_000_000;
const PAGE_SIZE: usize = 20;
const ROWS: [(&str, &str, &str); 6] = [
    ("trending_movies", "Trending Movies", "home.section.discoverTrendingMovies"),
    ("trending_series", "Trending Series", "home.section.discoverTrendingSeries"),
    ("popular_movies", "Popular Movies", "home.section.discoverPopularMovies"),
    ("popular_series", "Popular Series", "home.section.discoverPopularSeries"),
    ("upcoming_movies", "Upcoming Movies", "home.section.discoverUpcomingMovies"),
    ("on_air_series", "On Air Series", "home.section.discoverOnAirSeries"),
];

pub(super) fn routes() -> Routes {
    Routes::new()
        .route("/requests", post(create))
        .route("/requests/status", get(status))
        .route("/requests/mine", get(mine))
        .route("/requests/search", get(search))
        .route("/requests/discover", get(discover))
        .route("/requests/discover/{section}", get(section))
        .route("/requests/detail/{media_type}/{tmdb_id}", get(detail))
        .route("/requests/{id}", get(one).delete(remove))
        .route("/requests/{id}/cancel", post(cancel))
}

/// Where a request stands now.
pub(super) struct Stage {
    pub status: &'static str,
    pub state: &'static str,
    pub download: Option<Value>,
    pub completed_at: Option<Timestamp>,
}

pub(super) fn stage(app: &App, request: &MediaRequest) -> Stage {
    let now = Timestamp::now();
    let waiting = Stage { status: "pending", state: "pending", download: None, completed_at: None };
    let Some(from) = request.downloads_from.filter(|&from| from <= now) else {
        return waiting;
    };
    let total = SignedDuration::try_from(app.options.download_time).unwrap_or_default();
    let done = now.duration_since(from).as_secs_f64() / total.as_secs_f64().max(0.001);
    if done >= 1.0 {
        return Stage {
            status: "completed",
            state: "available",
            download: None,
            completed_at: from.checked_add(total).ok(),
        };
    }
    let percent = (done * 100.0) as u64;
    Stage {
        status: "downloading",
        state: "processing",
        download: Some(compact(json!({
            "phase": if percent >= 95 { "importing" } else { "downloading" },
            "percent": percent,
            "downloads": 1,
            "bytes_total": DOWNLOAD_BYTES,
            "bytes_left": DOWNLOAD_BYTES - DOWNLOAD_BYTES / 100 * percent,
            "estimated_completion_at": from.checked_add(total).ok().map(stamp),
            "updated_at": stamp(now),
        }))),
        completed_at: None,
    }
}

/// What the mock knows of a TMDB title, in the library or not.
#[derive(Clone, Copy)]
struct Known<'a> {
    app: &'a App,
    media_type: &'static str,
    tmdb_id: u32,
    title: &'a str,
    year: Option<u16>,
    overview: &'a str,
    library: Option<&'a Title>,
    /// Episode counts of a series the library does not have.
    absent_seasons: &'a [u32],
}

struct SeasonState {
    number: u32,
    episodes: usize,
    availability: &'static str,
}

impl Known<'_> {
    fn seasons(&self) -> Vec<SeasonState> {
        let arrived = self.completed_seasons();
        let held = |number, availability: &'static str| {
            if arrived.contains(&number) { "available" } else { availability }
        };
        match self.library {
            Some(t) => t
                .seasons
                .iter()
                .map(|s| {
                    let availability = match (s.on_server, s.partial) {
                        (false, _) => "missing",
                        (true, true) => "partial",
                        (true, false) => "available",
                    };
                    let unaired = if s.partial { 3 } else { 0 };
                    SeasonState {
                        number: s.number,
                        episodes: s.episodes.len() + unaired,
                        availability: held(s.number, availability),
                    }
                })
                .collect(),
            None => (1..)
                .zip(self.absent_seasons)
                .map(|(number, &n)| SeasonState { number, episodes: n as usize, availability: held(number, "missing") })
                .collect(),
        }
    }

    fn completed_seasons(&self) -> Vec<u32> {
        self.app
            .store()
            .requests
            .iter()
            .filter(|r| r.tmdb_id == self.tmdb_id && r.outcome == "active")
            .filter(|r| stage(self.app, r).status == "completed")
            .flat_map(|r| r.seasons.clone())
            .collect()
    }

    /// Nothing left to ask for.
    fn complete(&self) -> bool {
        if self.media_type == "series" {
            return self.seasons().iter().all(|s| s.availability == "available");
        }
        self.library.is_some()
            || self
                .app
                .store()
                .requests
                .iter()
                .any(|r| r.tmdb_id == self.tmdb_id && r.outcome == "active" && stage(self.app, r).status == "completed")
    }

    fn open_request(&self) -> Option<MediaRequest> {
        let requests = self.app.store().requests.clone();
        requests.into_iter().find(|r| {
            r.tmdb_id == self.tmdb_id
                && r.media_type == self.media_type
                && r.outcome == "active"
                && stage(self.app, r).status != "completed"
        })
    }

    /// `RequestMediaState` for the acting profile.
    fn request_state(&self, viewer: &Viewer, with_download: bool) -> Value {
        match self.open_request() {
            Some(r) => {
                let stage = stage(self.app, &r);
                let mine = r.profile == viewer.profile;
                compact(json!({
                    "status": stage.status,
                    "state": stage.state,
                    "requestable": false,
                    "reason": "already_requested",
                    "request_id": r.id,
                    "following": mine,
                    "requested_by_viewer": mine,
                    "download": if with_download { stage.download } else { None },
                }))
            }
            None => compact(json!({
                "requestable": !self.complete(),
                "reason": self.complete().then_some("already_available"),
                "following": false,
                "requested_by_viewer": false,
            })),
        }
    }

    /// `RequestMediaResult`.
    fn card(&self, viewer: &Viewer) -> Value {
        let seed = hash(&format!("tmdb-{}", self.tmdb_id));
        let library_id = self.library.map(|t| t.id.as_str());
        let in_watchlist =
            library_id.is_some_and(|id| self.app.store().profile(&viewer.profile).watchlist.contains_key(id));
        compact(json!({
            "media_type": self.media_type,
            "tmdb_id": self.tmdb_id,
            "title": self.title,
            "year": self.year,
            "overview": (!self.overview.is_empty()).then_some(self.overview),
            "poster_path": poster_path(self.tmdb_id),
            "backdrop_path": backdrop_path(self.tmdb_id),
            "release_date": self.year.map(|y| format!("{y}-{:02}-{:02}", 1 + seed % 12, 1 + (seed >> 8) % 28)),
            "popularity": (seed % 1000) as f64 / 10.0,
            "vote_average": (55 + seed % 35) as f64 / 10.0,
            "availability": if library_id.is_some() || self.complete() { "available" } else { "missing" },
            "library_content_id": library_id,
            "request": self.request_state(viewer, false),
            "in_watchlist": in_watchlist,
        }))
    }
}

/// The mock stands in for TMDB too, so these paths lead nowhere outside it.
fn poster_path(tmdb_id: u32) -> String {
    format!("/mock/{tmdb_id}.jpg")
}

fn backdrop_path(tmdb_id: u32) -> String {
    format!("/mock/{tmdb_id}-backdrop.jpg")
}

fn from_library<'a>(app: &'a App, title: &'a Title) -> Known<'a> {
    Known {
        app,
        media_type: if title.kind == Kind::Series { "series" } else { "movie" },
        tmdb_id: title.tmdb_id,
        title: &title.title,
        year: title.year,
        overview: &title.overview,
        library: Some(title),
        absent_seasons: &[],
    }
}

/// Titles the library lacks first, then the library's own.
fn known<'a>(app: &'a App, child: bool) -> impl Iterator<Item = Known<'a>> {
    let outside = app.catalog.requestable.iter().filter(move |_| !child).map(move |r| Known {
        app,
        media_type: if r.kind == "series" { "series" } else { "movie" },
        tmdb_id: r.tmdb_id,
        title: &r.title,
        year: r.year,
        overview: &r.overview,
        library: None,
        absent_seasons: &r.seasons,
    });
    outside.chain(
        app.catalog.titles.iter().filter(move |t| super::browse::visible(t, child)).map(move |t| from_library(app, t)),
    )
}

fn find<'a>(app: &'a App, child: bool, media_type: &str, tmdb_id: u32) -> Option<Known<'a>> {
    known(app, child).find(|k| k.tmdb_id == tmdb_id && k.media_type == media_type)
}

/// Seasons of a library series the server still lacks, wholly or in part.
pub(super) fn lacking_seasons(app: &App, title: &Title) -> Vec<u32> {
    from_library(app, title).seasons().iter().filter(|s| s.availability != "available").map(|s| s.number).collect()
}

/// The seasons of the title's open request, when it has one.
pub(super) fn open_seasons(app: &App, title: &Title) -> Option<Vec<u32>> {
    from_library(app, title).open_request().map(|r| r.seasons)
}

/// `MediaRequest`.
pub(super) fn view(app: &App, request: &MediaRequest) -> Value {
    let mut stage = stage(app, request);
    let active = request.outcome == "active";
    if !active {
        stage = Stage { status: "pending", state: "pending", download: None, completed_at: None };
    }
    let state = if active { stage.state } else { request.outcome };
    let known = find(app, false, &request.media_type, request.tmdb_id);
    let seasons = known.map(|k| k.seasons()).unwrap_or_default();
    let season_progress: Vec<Value> = request
        .seasons
        .iter()
        .map(|&n| {
            let episodes = seasons.iter().find(|s| s.number == n).map_or(8, |s| s.episodes);
            let available = if stage.status == "completed" { episodes } else { 0 };
            json!({ "season_number": n, "episodes_aired": episodes, "episodes_available": available })
        })
        .collect();
    let library_id = known.and_then(|k| k.library).map(|t| t.id.clone());
    let approved = request.downloads_from.filter(|&t| t <= Timestamp::now());
    compact(json!({
        "id": request.id,
        "media_type": request.media_type,
        "tmdb_id": request.tmdb_id,
        "title": request.title,
        "year": request.year,
        "overview": (!request.overview.is_empty()).then_some(&request.overview),
        "poster_path": poster_path(request.tmdb_id),
        "poster_url": super::artwork::request_poster(app, request.tmdb_id),
        "backdrop_path": backdrop_path(request.tmdb_id),
        "status": stage.status,
        "state": state,
        "outcome": request.outcome,
        "seasons": request.seasons,
        "season_progress": season_progress,
        "targets": [],
        "is_anime": false,
        "provider": "tmdb",
        "source": "manual",
        "requested_by_profile_id": request.profile,
        "requested_by_user_id": "1",
        "created_at": stamp(request.created),
        "updated_at": stamp(approved.unwrap_or(request.created)),
        "approved_at": approved.map(stamp),
        "completed_at": stage.completed_at.map(stamp),
        "outcome_reason": (request.outcome == "declined").then_some("Déjà vu cent fois"),
        "last_error": (request.outcome == "failed").then_some("No indexer has it"),
        "library_content_id": (stage.status == "completed").then_some(library_id),
        "download": stage.download,
    }))
}

async fn status(_viewer: Viewer) -> Json<Value> {
    Json(json!({
        "allowed": true,
        "discover_rows_supported": true,
        "download_progress_supported": true,
        "follow_supported": false,
        "missing_seasons_requestable": true,
        "rating_restrictions_enforced": true,
        "remove_failed_supported": true,
        "requests_enabled": true,
        "revision": "mock-1",
        "season_requests_supported": true,
        "state": "available",
        "watchlist_requests": false,
        "watchlist_titles_supported": false,
    }))
}

async fn mine(State(app): Shared, viewer: Viewer, params: Params) -> Result<Json<Value>, Problem> {
    let status = params.get("status");
    let outcome = params.get("outcome");
    let requests: Vec<MediaRequest> = app.store().requests.clone();
    let mut items: Vec<Value> = requests
        .iter()
        .map(|r| view(&app, r))
        .filter(|v| status.is_none_or(|s| v["status"] == s))
        .filter(|v| outcome.is_none_or(|o| v["outcome"] == o))
        .collect();
    items.sort_by(|a, b| b["created_at"].as_str().cmp(&a["created_at"].as_str()));
    let limits = Limits { default: 50, max: 50 };
    let filter = params.filter_key(&format!("requests:{}", viewer.profile));
    let window = paginate(items, &params, &limits, &filter)?;
    Ok(Json(window.collection(|v| v)))
}

fn page_number(params: &Params) -> Result<usize, Problem> {
    match params.number("page")? {
        None => Ok(1),
        Some(0) => Err(Problem::validation("query.page", "out_of_range", "Pages are counted from 1.")),
        Some(n) => Ok(usize::try_from(n).unwrap_or(usize::MAX)),
    }
}

/// `RequestMediaPage`: discovery is paged by number, not by cursor.
fn result_page(found: &[Known<'_>], viewer: &Viewer, page: usize) -> Value {
    let results: Vec<Value> =
        found.iter().skip((page - 1).saturating_mul(PAGE_SIZE)).take(PAGE_SIZE).map(|k| k.card(viewer)).collect();
    json!({
        "page": page,
        "results": results,
        "total_pages": found.len().div_ceil(PAGE_SIZE),
        "total_results": found.len(),
    })
}

async fn search(State(app): Shared, viewer: Viewer, params: Params) -> Result<Json<Value>, Problem> {
    let query = fold(params.get("q").unwrap_or_default().trim());
    if query.is_empty() {
        return Err(Problem::validation("query.q", "required", "expected a non-blank search query"));
    }
    let media_type = params.get("media_type").unwrap_or("all");
    if !["movie", "series", "all"].contains(&media_type) {
        return Err(Problem::validation("query.media_type", "invalid", "expected movie, series or all"));
    }
    let found: Vec<Known<'_>> = known(&app, viewer.child)
        .filter(|k| media_type == "all" || k.media_type == media_type)
        .filter(|k| fold(k.title).contains(&query))
        .collect();
    Ok(Json(result_page(&found, &viewer, page_number(&params)?)))
}

/// One row: the titles to request, then a slice of the library that differs per row.
fn row<'a>(app: &'a App, viewer: &Viewer, key: &str) -> Vec<Known<'a>> {
    let media_type = if key.ends_with("movies") { "movie" } else { "series" };
    let mut found: Vec<Known<'a>> = known(app, viewer.child).filter(|k| k.media_type == media_type).collect();
    let outside = found.iter().filter(|k| k.library.is_none()).count();
    // Upcoming and on air hold nothing the library already has.
    if key.starts_with("upcoming") || key.starts_with("on_air") {
        found.truncate(outside);
    } else {
        found.sort_by_key(|k| hash(&format!("{key}:{}", k.tmdb_id)));
        found.truncate(3 * PAGE_SIZE);
    }
    found
}

fn section_view(app: &App, viewer: &Viewer, key: &str, title: &str, title_key: &str, page: usize) -> Value {
    let mut out = result_page(&row(app, viewer, key), viewer, page);
    out["key"] = json!(key);
    out["title"] = json!(title);
    out["title_key"] = json!(title_key);
    if page < out["total_pages"].as_u64().map_or(0, |n| usize::try_from(n).unwrap_or(0)) {
        out["next_page"] = json!(page + 1);
    }
    out
}

async fn discover(State(app): Shared, viewer: Viewer) -> Json<Value> {
    let items: Vec<Value> = ROWS
        .iter()
        .map(|(key, title, title_key)| section_view(&app, &viewer, key, title, title_key, 1))
        .filter(|section| section["total_results"] != 0)
        .collect();
    let row_order: Vec<Value> = ROWS
        .iter()
        .map(|(key, title, title_key)| {
            json!({ "key": key, "type": "tmdb_chart", "title": title, "title_key": title_key })
        })
        .collect();
    Json(json!({ "items": items, "row_order": row_order, "page": { "has_more": false } }))
}

async fn section(
    State(app): Shared,
    viewer: Viewer,
    params: Params,
    Path(name): Path<String>,
) -> Result<Json<Value>, Problem> {
    let (key, title, title_key) =
        ROWS.iter().find(|(key, ..)| *key == name).ok_or_else(|| Problem::not_found("No such discovery row."))?;
    Ok(Json(section_view(&app, &viewer, key, title, title_key, page_number(&params)?)))
}

async fn detail(
    State(app): Shared,
    viewer: Viewer,
    Path((media_type, tmdb_id)): Path<(String, u32)>,
) -> Result<Json<Value>, Problem> {
    if media_type != "movie" && media_type != "series" {
        return Err(Problem::validation("path.media_type", "invalid", "expected movie or series"));
    }
    let known = find(&app, viewer.child, &media_type, tmdb_id).ok_or_else(|| Problem::not_found("No such title."))?;
    let card = known.card(&viewer);
    let covered = known.open_request().map(|r| r.seasons).unwrap_or_default();
    let states = known.seasons();
    let seasons: Vec<Value> = states
        .iter()
        .map(|s| {
            compact(json!({
                "season_number": s.number,
                "name": format!("Saison {}", s.number),
                "episode_count": s.episodes,
                "availability": s.availability,
                "air_date": format!("{}-03-01", 2019 + s.number.min(5)),
                "requested": covered.contains(&s.number),
                "poster_path": poster_path(tmdb_id),
            }))
        })
        .collect();
    let library = known.library;
    let people = |id: &str| app.catalog.people.iter().find(|p| p.id == id);
    let cast: Vec<Value> = library
        .iter()
        .flat_map(|t| &t.cast)
        .zip(0_u32..)
        .filter_map(|((id, character), order)| {
            people(id).map(|p| json!({ "name": p.name, "character": character, "order": order }))
        })
        .collect();
    let recommendations: Vec<Value> = row(&app, &viewer, &format!("popular_{}", plural(&media_type)))
        .iter()
        .filter(|k| k.tmdb_id != tmdb_id)
        .take(8)
        .map(|k| k.card(&viewer))
        .collect();
    let mut out = json!({
        "media_type": known.media_type,
        "tmdb_id": tmdb_id,
        "title": known.title,
        "original_title": library.and_then(|t| t.original_title.as_ref()),
        "tagline": library.and_then(|t| t.tagline.as_ref()),
        "runtime": library.map_or(Some(95 + tmdb_id % 40), |t| Some(t.minutes)),
        "genres": library.map_or_else(|| vec!["Drame".to_owned()], |t| t.genres.clone()),
        "director": library.and_then(|t| t.director.as_deref()).and_then(people).map(|p| &p.name),
        "content_rating": library.and_then(|t| t.age.as_ref()),
        "vote_count": 40 + tmdb_id % 900,
        "number_of_seasons": (media_type == "series").then_some(states.len()),
        "number_of_episodes": (media_type == "series").then(|| states.iter().map(|s| s.episodes).sum::<usize>()),
        "cast": cast,
        "creators": [],
        "networks": [],
        "production_companies": [],
        "seasons": seasons,
        "recommendations": recommendations,
    });
    for field in [
        "year",
        "overview",
        "poster_path",
        "backdrop_path",
        "release_date",
        "vote_average",
        "availability",
        "library_content_id",
        "in_watchlist",
    ] {
        out[field] = card[field].clone();
    }
    out["request"] = known.request_state(&viewer, true);
    Ok(Json(compact(out)))
}

fn plural(media_type: &str) -> &'static str {
    if media_type == "movie" { "movies" } else { "series" }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateInput {
    media_type: String,
    tmdb_id: u32,
    title: String,
    year: Option<u16>,
    overview: Option<String>,
    #[serde(default)]
    seasons: Vec<u32>,
    // Accepted because the contract has them; the mock has nothing to do with them.
    #[serde(rename = "tvdb_id")]
    _tvdb_id: Option<u32>,
    #[serde(rename = "imdb_id")]
    _imdb_id: Option<String>,
    #[serde(rename = "poster_path")]
    _poster_path: Option<String>,
    #[serde(rename = "backdrop_path")]
    _backdrop_path: Option<String>,
    #[serde(rename = "catalog_season_id")]
    _catalog_season_id: Option<String>,
}

async fn create(
    State(app): Shared,
    viewer: Viewer,
    Payload(input): Payload<CreateInput>,
) -> Result<(StatusCode, Json<Value>), Problem> {
    if input.media_type != "movie" && input.media_type != "series" {
        return Err(Problem::validation("body.media_type", "invalid", "expected movie or series"));
    }
    if input.title.trim().is_empty() || input.tmdb_id == 0 {
        return Err(Problem::validation("body.title", "required", "A request needs a title and a TMDB id."));
    }
    let known = find(&app, viewer.child, &input.media_type, input.tmdb_id)
        .ok_or_else(|| Problem::validation("body.tmdb_id", "invalid", "The mock does not know this title."))?;
    if known.open_request().is_some() {
        return Err(Problem::conflict("The media already has an active request."));
    }
    if known.complete() {
        return Err(Problem::conflict("The media is already available in the library."));
    }
    let wanted: Vec<u32> = known.seasons().iter().filter(|s| s.availability != "available").map(|s| s.number).collect();
    let seasons = match input.media_type.as_str() {
        "series" if input.seasons.is_empty() => wanted,
        "series" if input.seasons.iter().all(|n| wanted.contains(n)) => input.seasons,
        "series" => {
            return Err(Problem::validation("body.seasons", "invalid", "A season asked for is not missing."));
        }
        _ => Vec::new(),
    };
    let now = Timestamp::now();
    // A short wait first, so that the pending state can be seen.
    let wait = SignedDuration::try_from(app.options.download_time / 12).unwrap_or_default();
    let mut store = app.store();
    let request = MediaRequest {
        id: format!("req-{}", store.next_serial()),
        media_type: input.media_type,
        tmdb_id: input.tmdb_id,
        title: input.title,
        year: input.year.or(known.year),
        overview: input.overview.unwrap_or_else(|| known.overview.to_owned()),
        seasons,
        profile: viewer.profile,
        created: now,
        downloads_from: now.checked_add(wait).ok(),
        outcome: "active",
    };
    store.requests.push(request.clone());
    drop(store);
    Ok((StatusCode::CREATED, Json(view(&app, &request))))
}

async fn one(State(app): Shared, _viewer: Viewer, Path(id): Path<String>) -> Result<Json<Value>, Problem> {
    let request = app.store().requests.iter().find(|r| r.id == id).cloned();
    let request = request.ok_or_else(|| Problem::not_found("The request was not found."))?;
    Ok(Json(view(&app, &request)))
}

async fn remove(State(app): Shared, _viewer: Viewer, Path(id): Path<String>) -> Result<StatusCode, Problem> {
    let mut store = app.store();
    let k = store.requests.iter().position(|r| r.id == id);
    let k = k.ok_or_else(|| Problem::not_found("The request was not found."))?;
    if store.requests[k].outcome != "failed" {
        return Err(Problem::conflict("The request is not in a state that allows this action."));
    }
    store.requests.remove(k);
    Ok(super::NO_CONTENT)
}

async fn cancel(State(app): Shared, _viewer: Viewer, Path(id): Path<String>) -> Result<Json<Value>, Problem> {
    let request = app.store().requests.iter().find(|r| r.id == id).cloned();
    let mut request = request.ok_or_else(|| Problem::not_found("The request was not found."))?;
    // What was sent to the downloads stays there.
    if request.outcome != "active" || stage(&app, &request).status != "pending" {
        return Err(Problem::conflict("The request is not in a state that allows this action."));
    }
    request.outcome = "cancelled";
    if let Some(kept) = app.store().requests.iter_mut().find(|r| r.id == id) {
        kept.outcome = "cancelled";
    }
    Ok(Json(view(&app, &request)))
}
