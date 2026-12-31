//! Query parameters, cursor pagination and the body of a request.

use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, Query, Request};
use axum::http::header::CONTENT_TYPE;
use axum::http::request::Parts;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::art::hash;
use crate::problem::Problem;
use crate::state::App;

#[derive(Default)]
pub(crate) struct Params(pub HashMap<String, String>);

impl Params {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str).filter(|v| !v.is_empty())
    }

    pub fn number(&self, name: &str) -> Result<Option<u64>, Problem> {
        self.get(name)
            .map(|v| {
                v.parse().map_err(|_| {
                    Problem::validation(&format!("query.{name}"), "invalid", format!("{name} must be a whole number."))
                })
            })
            .transpose()
    }

    pub fn flag(&self, name: &str) -> bool {
        self.get(name) == Some("true")
    }

    /// What the parameters select, for binding a cursor to it. The window does not count.
    pub fn filter_key(&self, operation: &str) -> String {
        let mut pairs: Vec<_> = self
            .0
            .iter()
            .filter(|(k, _)| !matches!(k.as_str(), "cursor" | "seek" | "skip_total"))
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        pairs.sort();
        format!("{operation}?{}", pairs.join("&"))
    }
}

impl FromRequestParts<Arc<App>> for Params {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Problem> {
        let Query(pairs) =
            Query::<HashMap<String, String>>::from_request_parts(parts, app).await.map_err(|_| Problem::malformed())?;
        Ok(Self(pairs))
    }
}

/// One window of a listing.
pub(crate) struct Window<T> {
    pub items: Vec<T>,
    pub offset: usize,
    pub has_more: bool,
    pub next_cursor: Option<String>,
}

impl<T> Window<T> {
    pub fn info(&self) -> Value {
        match &self.next_cursor {
            Some(cursor) => json!({ "has_more": self.has_more, "next_cursor": cursor }),
            None => json!({ "has_more": self.has_more }),
        }
    }

    /// `{ "items": [...], "page": {...} }`.
    pub fn collection(self, item: impl FnMut(T) -> Value) -> Value {
        let page = self.info();
        let items: Vec<Value> = self.items.into_iter().map(item).collect();
        json!({ "items": items, "page": page })
    }
}

pub(crate) struct Limits {
    pub default: u64,
    pub max: u64,
}

pub(crate) const LIMITS: Limits = Limits { default: 50, max: 200 };

fn cursor_for(offset: usize, filter: &str) -> String {
    URL_SAFE_NO_PAD.encode(format!("{offset}.{:016x}", hash(filter)))
}

fn read_cursor(cursor: &str, filter: &str) -> Option<usize> {
    let text = String::from_utf8(URL_SAFE_NO_PAD.decode(cursor).ok()?).ok()?;
    let (offset, bound) = text.split_once('.')?;
    (bound == format!("{:016x}", hash(filter))).then(|| offset.parse().ok())?
}

/// Cuts the page `limit`, `cursor` and `seek` ask for.
pub(crate) fn paginate<T>(all: Vec<T>, params: &Params, limits: &Limits, filter: &str) -> Result<Window<T>, Problem> {
    let limit = params.number("limit")?.unwrap_or(limits.default);
    if limit == 0 || limit > limits.max {
        return Err(Problem::validation(
            "query.limit",
            "out_of_range",
            format!("limit must be between 1 and {}.", limits.max),
        ));
    }
    let filter = format!("{filter}#{limit}");
    let offset = match params.get("cursor") {
        Some(cursor) => read_cursor(cursor, &filter).ok_or_else(Problem::invalid_cursor)?,
        None => params.number("seek")?.map_or(0, |s| usize::try_from(s).unwrap_or(usize::MAX)),
    };
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let has_more = all.len() > offset.saturating_add(limit);
    let items: Vec<T> = all.into_iter().skip(offset).take(limit).collect();
    Ok(Window { items, offset, has_more, next_cursor: has_more.then(|| cursor_for(offset + limit, &filter)) })
}

/// A JSON body, refused the way the server refuses it: unknown members are errors.
pub(crate) struct Payload<T>(pub T);

impl<T: DeserializeOwned> FromRequest<Arc<App>> for Payload<T> {
    type Rejection = Problem;

    async fn from_request(request: Request, app: &Arc<App>) -> Result<Self, Problem> {
        let json_type = request
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("application/json"));
        let bytes = Bytes::from_request(request, app).await.map_err(|_| Problem::malformed())?;
        if !bytes.is_empty() && !json_type {
            return Err(Problem::unsupported_media_type());
        }
        serde_json::from_slice(&bytes).map(Self).map_err(|error| {
            if error.is_data() {
                Problem::validation("body", "invalid", error.to_string())
            } else {
                Problem::malformed()
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_walk_and_are_bound_to_their_filter() {
        let mut params = Params::default();
        params.0.insert("limit".to_owned(), "3".to_owned());
        let mut seen = Vec::new();
        loop {
            let window = paginate((0..8).collect(), &params, &LIMITS, "a").unwrap();
            seen.extend(window.items);
            let Some(cursor) = window.next_cursor else {
                break;
            };
            assert!(paginate(vec![0], &params, &LIMITS, "a").is_ok());
            params.0.insert("cursor".to_owned(), cursor.clone());
            assert!(paginate(vec![0], &params, &LIMITS, "b").is_err());
        }
        assert_eq!(seen, (0..8).collect::<Vec<_>>());
    }
}
