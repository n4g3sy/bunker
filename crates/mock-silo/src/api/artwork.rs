//! Signed artwork links: no credentials, as image loaders send none.

use axum::body::Bytes;
use axum::extract::{OriginalUri, Path, State};
use axum::http::{Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use super::{Routes, Shared, watch};
use crate::art::{self, ArtKind};
use crate::page::Params;
use crate::problem::Problem;
use crate::state::App;

pub(super) fn routes() -> Routes {
    Routes::new()
        .route("/artwork/{kind}/{id}/{file}", get(picture))
        .route("/artwork/trickplay/{file_id}/{sheet}", get(sheet))
}

/// Stands in for TMDB's images, which clients fetch themselves for titles found by a request.
pub(super) fn tmdb() -> Routes {
    Routes::new().route("/t/p/{size}/mock/{file}", get(foreign))
}

async fn foreign(State(app): Shared, Path((_, file)): Path<(String, String)>) -> Result<Response, Problem> {
    let id = file.strip_suffix(".jpg").ok_or_else(gone)?;
    let bytes = app.art.get(ArtKind::Poster, &format!("tmdb-{id}"), 500).await.ok_or_else(gone)?;
    Ok(image(ArtKind::Poster.content_type(), bytes))
}

/// A bad or expired link is a missing picture, not an authentication failure.
fn gone() -> Problem {
    Problem::not_found("This artwork link is not valid any more.")
}

fn check_link(uri: &Uri, params: &Params) -> Result<(), Problem> {
    params
        .get("exp")
        .zip(params.get("sig"))
        .is_some_and(|(exp, sig)| art::signature_is_valid(uri.path(), exp, sig))
        .then_some(())
        .ok_or_else(gone)
}

fn image(content_type: &'static str, bytes: Bytes) -> Response {
    ([(header::CONTENT_TYPE, content_type), (header::CACHE_CONTROL, "private, max-age=14400, immutable")], bytes)
        .into_response()
}

async fn sheet(
    State(app): Shared,
    OriginalUri(uri): OriginalUri,
    params: Params,
    Path((file_id, file)): Path<(String, String)>,
) -> Result<Response, Problem> {
    check_link(&uri, &params)?;
    let node = app.catalog.find_file(&file_id).ok_or_else(gone)?;
    let index: u32 = file.strip_suffix(".jpg").and_then(|n| n.parse().ok()).ok_or_else(gone)?;
    let per_sheet = watch::GRID * watch::GRID;
    let before = index.checked_mul(per_sheet).ok_or_else(gone)?;
    let filled = watch::thumbnail_count(&app, node).checked_sub(before).filter(|&n| n > 0).ok_or_else(gone)?;
    let bytes = app
        .art
        .sheet(format!("{file_id}-{index}"), (watch::TILE_WIDTH, watch::TILE_HEIGHT), watch::GRID, filled)
        .await
        .ok_or_else(Problem::internal)?;
    Ok(image("image/jpeg", bytes))
}

/// The poster of a title that is not in the library. The server would send TMDB's.
pub(super) fn request_poster(_app: &App, tmdb_id: u32) -> String {
    art::url(ArtKind::Poster, &format!("tmdb-{tmdb_id}"), 500)
}

async fn picture(
    State(app): Shared,
    OriginalUri(uri): OriginalUri,
    params: Params,
    Path((kind, id, file)): Path<(String, String, String)>,
) -> Result<Response, Problem> {
    check_link(&uri, &params)?;
    let kind = ArtKind::from_name(&kind).ok_or_else(gone)?;
    let width: u32 = file
        .strip_prefix('w')
        .and_then(|f| f.split_once('.'))
        .and_then(|(w, _)| w.parse().ok())
        .filter(|w| kind.ladder().contains(w))
        .ok_or_else(gone)?;
    let bytes = app.art.get(kind, &id, width).await.ok_or_else(Problem::internal)?;
    Ok(image(kind.content_type(), bytes))
}
