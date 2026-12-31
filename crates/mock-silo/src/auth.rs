//! Tokens and the checks in front of every operation. Tokens carry what is needed to check
//! them, so that they survive a restart of the mock as they would a restart of the server.

use std::sync::Arc;

use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use jiff::Timestamp;

use crate::art::hash;
use crate::data::Profile;
use crate::problem::Problem;
use crate::state::{App, Session, Store};

const SECRET: &str = "mock-silo-signing-key";
/// Profile tokens outlast an access token; the client asks for the PIN again the next day.
const PROFILE_TOKEN_SECONDS: i64 = 24 * 3600;

/// Appends a keyed checksum, so that a made up string is refused.
pub(crate) fn sign(payload: &str) -> String {
    format!("{payload}.{:016x}", hash(&format!("{SECRET}{payload}")))
}

/// The fields of a signed token of the given kind.
fn fields<'a>(token: &'a str, kind: &str) -> Option<Vec<&'a str>> {
    let (payload, _) = token.rsplit_once('.')?;
    if sign(payload) != token {
        return None;
    }
    let mut parts = payload.split('.');
    (parts.next()? == kind).then(|| parts.collect())
}

pub(crate) fn access_token(store: &mut Store, session: &str, ttl_seconds: u64) -> String {
    let now = Timestamp::now().as_microsecond();
    let expires = now.saturating_add(i64::try_from(ttl_seconds).unwrap_or(0) * 1_000_000);
    // The serial keeps two tokens issued in the same instant apart.
    let serial = store.next_serial();
    sign(&format!("mta.{session}.{now}.{expires}.{serial}"))
}

pub(crate) fn refresh_token(session: &str, generation: u64) -> String {
    sign(&format!("mtr.{session}.{generation}"))
}

/// The session and generation a refresh token stands for.
pub(crate) fn read_refresh(token: &str) -> Option<(String, u64)> {
    match fields(token, "mtr")?.as_slice() {
        [session, generation] => Some(((*session).to_owned(), generation.parse().ok()?)),
        _ => None,
    }
}

pub(crate) fn profile_token(session: &str, profile: &str) -> (String, Timestamp) {
    let expires = Timestamp::now().as_second() + PROFILE_TOKEN_SECONDS;
    let at = Timestamp::from_second(expires).unwrap_or(Timestamp::MAX);
    (sign(&format!("mtp.{session}.{profile}.{expires}")), at)
}

fn profile_token_is_valid(token: &str, session: &str, profile: &str) -> bool {
    matches!(
        fields(token, "mtp").as_deref(),
        Some([s, p, expires]) if *s == session && *p == profile
            && expires.parse::<i64>().is_ok_and(|e| e > Timestamp::now().as_second())
    )
}

/// Starts a login session and returns its id.
pub(crate) fn new_session(store: &mut Store) -> String {
    let id = format!("s{:x}-{}", Timestamp::now().as_millisecond(), store.next_serial());
    store.sessions.insert(id.clone(), Session { refresh_generation: 0, revoked: false });
    id
}

fn header<'a>(parts: &'a Parts, name: &str) -> Option<&'a str> {
    parts.headers.get(name)?.to_str().ok()
}

/// A valid access token, without a household profile.
pub(crate) struct Account {
    pub session: String,
    /// When the token was issued and when it lapses, in microseconds.
    pub issued: i64,
    pub expires: i64,
}

impl Account {
    fn check(parts: &Parts, app: &App) -> Result<Self, Problem> {
        let token = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or_else(Problem::authentication_required)?;
        Self::of_token(token, app)
    }

    pub fn of_token(token: &str, app: &App) -> Result<Self, Problem> {
        let claims = fields(token, "mta").ok_or_else(Problem::invalid_token)?;
        let [session, issued, expires, _serial] = claims[..] else {
            return Err(Problem::invalid_token());
        };
        let issued: i64 = issued.parse().map_err(|_| Problem::invalid_token())?;
        let expires: i64 = expires.parse().map_err(|_| Problem::invalid_token())?;
        let mut store = app.store();
        if expires <= Timestamp::now().as_microsecond() || issued <= store.revoked_before_us {
            return Err(Problem::invalid_token());
        }
        let known =
            store.sessions.entry(session.to_owned()).or_insert(Session { refresh_generation: 0, revoked: false });
        if known.revoked {
            return Err(Problem::session_expired());
        }
        Ok(Self { session: session.to_owned(), issued, expires })
    }
}

/// Checks that the account may act as `id`: it exists, and its PIN was proven if it has one.
fn check_profile<'a>(parts: &Parts, app: &'a App, session: &str, id: &str) -> Result<&'a Profile, Problem> {
    let profile = app.catalog.profile(id).ok_or_else(|| Problem::not_found("No such profile."))?;
    let proven = profile.pin.is_none()
        || header(parts, "x-profile-token").is_some_and(|token| profile_token_is_valid(token, session, id));
    if proven { Ok(profile) } else { Err(Problem::profile_verification_required()) }
}

/// An account acting as a household profile: the `X-Profile-Id` operations.
pub(crate) struct Viewer {
    pub profile: String,
    pub child: bool,
}

/// An operation where the profile is optional but checked when given.
pub(crate) struct MaybeViewer {
    pub profile: Option<String>,
    pub child: bool,
}

impl FromRequestParts<Arc<App>> for Account {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Problem> {
        Self::check(parts, app)
    }
}

impl FromRequestParts<Arc<App>> for MaybeViewer {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Problem> {
        let account = Account::check(parts, app)?;
        let profile = match header(parts, "x-profile-id") {
            Some(id) => Some(check_profile(parts, app, &account.session, id)?),
            None => None,
        };
        Ok(Self { profile: profile.map(|p| p.id.clone()), child: profile.is_some_and(|p| p.child) })
    }
}

impl FromRequestParts<Arc<App>> for Viewer {
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Problem> {
        let account = Account::check(parts, app)?;
        let id = header(parts, "x-profile-id").ok_or_else(|| {
            Problem::validation("header.X-Profile-Id", "required", "The X-Profile-Id header is required.")
        })?;
        let profile = check_profile(parts, app, &account.session, id)?;
        Ok(Self { profile: profile.id.clone(), child: profile.child })
    }
}
