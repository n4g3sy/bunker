//! Habits of the profile, shared with the other apps of the server.

use reqwest::Method;
use serde_json::{Value, json};

use crate::client::Client;
use crate::downloads::Device;
use crate::error::Result;
use crate::types::{EffectiveSettingValue, List};

/// Language heard first. Null is the original one.
pub const AUDIO_LANGUAGE: &str = "playback.audio_language";
/// off, auto or always.
pub const SUBTITLE_MODE: &str = "playback.subtitle_mode";
/// Language read first. Null is none.
pub const SUBTITLE_LANGUAGE: &str = "playback.subtitle_language";

impl Client {
    /// What applies to the profile on this device, by key. The server refuses to answer without the device.
    pub async fn settings(&self, device: &Device, keys: &[&str]) -> Result<Vec<EffectiveSettingValue>> {
        let query: Vec<_> = keys.iter().map(|key| ("keys", *key)).collect();
        let found: List<EffectiveSettingValue> =
            self.device_get("/settings/values/effective", &query, device).await?.json().await?;
        Ok(found.items)
    }

    pub async fn set_setting(&self, key: &str, value: Value) -> Result<()> {
        self.tell_with(Method::PUT, &format!("/settings/values/{key}?scope=profile"), &json!({ "value": value })).await
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use mock_silo::{Mock, Options};

    use super::*;
    use crate::{Proof, Shelf, Url};

    async fn ready() -> (Mock, Client) {
        let mock = Mock::start(Options::default()).unwrap();
        let client = Client::new(Url::parse(&mock.url()).unwrap(), None, None, || {}).unwrap();
        client.sign_in(mock_silo::USERNAME, mock_silo::PASSWORD).await.unwrap();
        (mock, client.acting_as(Some(Proof { id: "pr-camille".into(), token: None })))
    }

    #[tokio::test]
    async fn a_habit_is_kept_by_the_server() {
        let (_mock, client) = ready().await;
        client.set_setting(AUDIO_LANGUAGE, "fr".into()).await.unwrap();
        client.set_setting(SUBTITLE_MODE, "off".into()).await.unwrap();
        let device = Device { id: "test-habits".into(), name: "Test".into() };
        let found = client.settings(&device, &[AUDIO_LANGUAGE, SUBTITLE_MODE]).await.unwrap();
        let of = |key: &str| found.iter().find(|s| s.key == key).unwrap().value.clone();
        assert_eq!((of(AUDIO_LANGUAGE), of(SUBTITLE_MODE)), ("fr".into(), "off".into()));
    }

    #[tokio::test]
    async fn collections_have_titles() {
        let (_mock, client) = ready().await;
        let all = client.collections().await.unwrap();
        assert!(all.iter().any(|c| c.0 == Shelf::Personal) && all.iter().any(|c| c.0 == Shelf::Library));
        for (shelf, id, _) in all {
            assert!(!client.collection(shelf, &id).await.unwrap().is_empty(), "{id}");
        }
    }

    #[tokio::test]
    async fn titles_to_ask_for_are_found() {
        let (_mock, client) = ready().await;
        let offered = client.suggestions().await.unwrap();
        let absent = offered.iter().flat_map(|s| &s.results).find(|r| r.library_content_id.is_none()).unwrap();
        let found = client.search_requests(&absent.title).await.unwrap();
        assert!(found.iter().any(|r| r.tmdb_id == absent.tmdb_id));
    }
}
