//! Signing in: in the browser, or with a password. Then choosing who watches.

use std::time::Duration;

use serde_json::json;

use crate::client::{Client, Proof, Tokens};
use crate::error::{Error, Result};
use crate::types::{DeviceLoginPoll, DeviceLoginStart, List, LoginStatus, Profile, ProfileVerification, TokenPair};

/// A sign-in the user has to approve in their browser.
#[derive(Clone, Debug)]
pub struct Waiting {
    code: String,
    /// To compare with the browser: `4821 7730`.
    pub shown: String,
    /// The page to open.
    pub page: String,
    pub interval: Duration,
}

#[derive(Debug, PartialEq)]
pub enum Poll {
    /// Ask again after this long.
    Pending(Duration),
    SignedIn,
    /// Refused, too late or used: start again.
    Over(LoginStatus),
}

impl Client {
    pub async fn start_sign_in(&self, device: &str) -> Result<Waiting> {
        let body = json!({ "device_name": device, "device_platform": "linux", "client_purpose": "device_login" });
        let start: DeviceLoginStart = self.post_open("/auth/device/start", &body).await?;
        let digits: String = start.user_code.chars().filter(char::is_ascii_digit).collect();
        let shown = match digits.split_at_checked(4) {
            Some((a, b)) => format!("{a} {b}"),
            None => start.user_code,
        };
        Ok(Waiting {
            code: start.device_code,
            shown,
            page: start.verification_uri_complete,
            interval: Duration::from_secs(start.interval.max(1)),
        })
    }

    pub async fn poll_sign_in(&self, waiting: &Waiting) -> Result<Poll> {
        let body = json!({ "device_code": waiting.code });
        let poll: DeviceLoginPoll = self.post_open("/auth/device/poll", &body).await?;
        Ok(match (poll.status, poll.tokens) {
            (_, Some(tokens)) => {
                self.signed(tokens);
                Poll::SignedIn
            }
            (LoginStatus::Pending | LoginStatus::Approved, None) => {
                Poll::Pending(Duration::from_secs(poll.poll_after.max(1)))
            }
            (status, None) => Poll::Over(status),
        })
    }

    /// The user went elsewhere: the code must not be approved later.
    pub async fn cancel_sign_in(&self, waiting: &Waiting) -> Result<()> {
        let _: serde_json::Value =
            self.post_open("/auth/device/cancel", &json!({ "device_code": waiting.code })).await?;
        Ok(())
    }

    pub async fn sign_in(&self, username: &str, password: &str) -> Result<()> {
        let body = json!({ "username": username, "password": password });
        self.signed(self.post_open("/auth/login", &body).await?);
        Ok(())
    }

    fn signed(&self, tokens: TokenPair) {
        self.set_tokens(Some(Tokens { access: tokens.access_token, refresh: tokens.refresh_token }), tokens.expires_in);
    }

    /// Ends the session here, and on the server if it answers.
    pub async fn sign_out(&self) {
        if let Err(error) = self.tell(reqwest::Method::POST, "/auth/logout").await {
            log::warn!("the server did not end the session: {error}");
        }
        self.set_tokens(None, 0);
    }

    pub async fn profiles(&self) -> Result<Vec<Profile>> {
        Ok(self.get_as_account::<List<Profile>>("/profiles").await?.items)
    }

    /// The proof to act as `profile`, None when the PIN is wrong. Never sent twice: each try counts.
    pub async fn unlock(&self, profile: &str, pin: &str) -> Result<Option<Proof>> {
        let answer: ProfileVerification =
            self.post_as_account(&format!("/profiles/{profile}/verify-pin"), &json!({ "pin": pin })).await?;
        if !answer.valid {
            return Ok(None);
        }
        let token = answer.profile_token.ok_or_else(|| Error::Unexpected("no profile token".into()))?;
        Ok(Some(Proof { id: profile.to_owned(), token: Some(token) }))
    }
}
