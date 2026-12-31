use std::time::Duration;

use serde::Deserialize;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The server cannot be reached, or answers that it is not available.
    #[error("the server does not answer")]
    Offline,
    /// The session is over: sign in again.
    #[error("the session is over")]
    SignedOut,
    /// The profile needs its PIN again.
    #[error("the profile is locked")]
    Locked,
    /// The server refused. `kind` is stable, `detail` is only for a log.
    #[error("{kind} ({status}): {detail}")]
    Refused { status: u16, kind: String, detail: String, retry_after: Option<Duration> },
    #[error("unexpected answer: {0}")]
    Unexpected(String),
    #[error("this is not the address of a Silo server")]
    NotSilo,
}

impl Error {
    pub fn is_offline(&self) -> bool {
        matches!(self, Self::Offline)
    }

    /// The problem the server names, when it refused.
    pub fn kind(&self) -> &str {
        match self {
            Self::Refused { kind, .. } => kind,
            _ => "",
        }
    }
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        // The address may carry a signature: never in a message.
        let error = error.without_url();
        if error.is_decode() {
            return Self::Unexpected(error.to_string());
        }
        log::debug!("request failed: {error}");
        Self::Offline
    }
}

/// RFC 9457, the shape of every error of the API.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Problem {
    r#type: String,
    detail: String,
}

impl Problem {
    /// The last segment of the type is the identifier.
    pub fn kind(&self) -> &str {
        self.r#type.rsplit('/').next().unwrap_or_default()
    }

    pub fn into_error(self, status: u16, retry_after: Option<Duration>) -> Error {
        let kind = self.kind().to_owned();
        match (status, kind.as_str()) {
            (_, "profile_verification_required") => Error::Locked,
            (502..=504, _) => Error::Offline,
            _ => Error::Refused { status, kind, detail: self.detail, retry_after },
        }
    }
}
