//! RFC 9457 problem documents with the server's types: clients branch on `type` and status.

use std::sync::atomic::{AtomicU64, Ordering};

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

const ORIGIN: &str = "https://siloserver.org/docs/api/v2/problems/";

#[derive(Debug, Clone)]
pub(crate) struct Problem {
    status: StatusCode,
    kind: &'static str,
    title: &'static str,
    detail: String,
    errors: Vec<Value>,
    retry_after: Option<u64>,
}

impl Problem {
    pub fn new(status: StatusCode, kind: &'static str, title: &'static str, detail: impl Into<String>) -> Self {
        Self { status, kind, title, detail: detail.into(), errors: Vec::new(), retry_after: None }
    }

    pub fn authentication_required() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "authentication_required",
            "Authentication required",
            "Authentication is required.",
        )
    }

    pub fn invalid_token() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "invalid_token", "Invalid token", "The credential is invalid or expired.")
    }

    pub fn session_expired() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "session_expired",
            "Session expired",
            "The session is no longer valid; sign in again.",
        )
    }

    pub fn profile_verification_required() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "profile_verification_required",
            "Profile verification required",
            "The declared profile is locked; verify it and retry with X-Profile-Token.",
        )
    }

    pub fn permission_denied(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "permission_denied", "Permission denied", detail)
    }

    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", "Not found", detail)
    }

    pub fn conflict(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "conflict", "Conflict", detail)
    }

    pub fn invalid_cursor() -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "invalid_cursor",
            "Invalid cursor",
            "The cursor does not belong to this listing.",
        )
    }

    pub fn malformed() -> Self {
        Self::new(StatusCode::BAD_REQUEST, "malformed_request", "Malformed request", "The request could not be parsed.")
    }

    pub fn unsupported_media_type() -> Self {
        Self::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            "Unsupported media type",
            "Send application/json.",
        )
    }

    /// One field of the request is wrong: `location` is `body.x`, `query.x` or `header.x`.
    pub fn validation(location: &str, code: &str, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        let mut problem =
            Self::new(StatusCode::UNPROCESSABLE_ENTITY, "validation_failed", "Validation failed", detail.clone());
        problem.errors.push(json!({ "location": location, "code": code, "detail": detail }));
        problem
    }

    pub fn rate_limited(retry_after: u64) -> Self {
        let mut problem = Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "Rate limited",
            "Too many requests; retry after the Retry-After delay.",
        );
        problem.retry_after = Some(retry_after);
        problem
    }

    pub fn internal() -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal_error",
            "Internal error",
            "An unexpected error occurred.",
        )
    }

    /// The problem the real server would send with this status, for injected failures.
    pub fn for_status(status: u16) -> Self {
        match status {
            401 => Self::invalid_token(),
            403 => Self::permission_denied("Injected failure."),
            404 => Self::not_found("Injected failure."),
            409 => Self::conflict("Injected failure."),
            429 => Self::rate_limited(1),
            503 => {
                let mut problem = Self::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "dependency_unavailable",
                    "Dependency unavailable",
                    "Injected failure.",
                );
                problem.retry_after = Some(1);
                problem
            }
            other => {
                let status = StatusCode::from_u16(other).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                Self::new(status, "internal_error", "Internal error", "Injected failure.")
            }
        }
    }

    pub fn body(&self, instance: &str) -> Value {
        let mut body = json!({
            "type": format!("{ORIGIN}{}", self.kind),
            "title": self.title,
            "status": self.status.as_u16(),
            "detail": self.detail,
            "instance": instance,
        });
        if !self.errors.is_empty() {
            body["errors"] = Value::Array(self.errors.clone());
        }
        body
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        static REQUESTS: AtomicU64 = AtomicU64::new(1);
        let id = format!("mock-{}", REQUESTS.fetch_add(1, Ordering::Relaxed));
        let body = self.body(&format!("urn:silo:request:{id}")).to_string();
        let mut response = (self.status, body).into_response();
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/problem+json"));
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        if let Ok(value) = HeaderValue::from_str(&id) {
            headers.insert("x-request-id", value);
        }
        if let Some(seconds) = self.retry_after {
            headers.insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        response
    }
}
