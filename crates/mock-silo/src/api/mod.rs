//! Routes. Everything under `/api/v2` goes through the switches and the log; `/mock/*` does not.

mod artwork;
mod auth;
mod browse;
mod collections;
mod control;
mod downloads;
mod events;
mod home;
mod marks;
mod playback;
mod profiles;
mod requests;
mod settings;
mod subtitles;
mod system;
mod titles;
mod together;
mod watch;

use std::sync::Arc;

use axum::Router;
use axum::extract::{OriginalUri, Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};

use crate::problem::Problem;
use crate::state::App;

pub(crate) use events::watch_requests;
pub(crate) use together::watch_rooms;

pub(crate) type Shared = State<Arc<App>>;
pub(crate) type Routes = Router<Arc<App>>;

/// The answer of most writes.
pub(crate) const NO_CONTENT: StatusCode = StatusCode::NO_CONTENT;

pub(crate) fn router(app: Arc<App>) -> Router {
    let api = Router::new()
        .merge(system::routes())
        .merge(auth::routes())
        .merge(profiles::routes())
        .merge(browse::routes())
        .merge(home::routes())
        .merge(titles::routes())
        .merge(marks::routes())
        .merge(requests::routes())
        .merge(artwork::routes())
        .merge(watch::routes())
        .merge(playback::routes())
        .merge(subtitles::routes())
        .merge(collections::routes())
        .merge(downloads::routes())
        .merge(events::routes())
        .merge(settings::routes())
        .merge(together::routes())
        .fallback(unknown)
        .method_not_allowed_fallback(wrong_method)
        .layer(middleware::from_fn_with_state(Arc::clone(&app), observe));
    Router::new().nest("/api/v2", api).merge(control::routes()).merge(artwork::tmdb()).with_state(app)
}

/// Slowness, injected failures and the request log.
async fn observe(State(app): Shared, OriginalUri(uri): OriginalUri, request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = uri.path().to_owned();
    let slow = app.switches().slow;
    if let Some(delay) = slow {
        tokio::time::sleep(delay).await;
    }
    let response = match app.take_failure(path.strip_prefix("/api/v2").unwrap_or(&path)) {
        Some(status) => Problem::for_status(status).into_response(),
        None => next.run(request).await,
    };
    app.store().record(method.as_str(), &path, response.status().as_u16());
    response
}

async fn unknown() -> Problem {
    Problem::not_found("This operation is not served by the mock.")
}

async fn wrong_method() -> Problem {
    Problem::new(
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        "Method not allowed",
        "The path exists with another method.",
    )
}
