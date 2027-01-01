use reqwest::Method;
use serde_json::json;

use crate::client::Client;
use crate::error::Result;
use crate::types::{
    DiscoverSection, DiscoverSectionCollection, MediaRequest, MediaRequestCreate, RequestMediaDetail, RequestMediaPage,
    RequestMediaResult,
};

/// Where the posters of titles that the library does not have come from. The server only gives their names.
pub fn poster(path: &str) -> Option<String> {
    (!path.is_empty()).then(|| format!("{}/t/p/w342{path}", posters()))
}

/// Where the posters of TMDB are.
pub fn posters() -> String {
    std::env::var("BUNKER_TMDB").unwrap_or_else(|_| "https://image.tmdb.org".into())
}

impl Client {
    /// `kind` is `movie` or `series`.
    pub async fn request_detail(&self, kind: &str, tmdb: &str) -> Result<RequestMediaDetail> {
        self.get(&format!("/requests/detail/{kind}/{tmdb}"), &[]).await
    }

    /// Whether the server takes requests. An administrator turns them on.
    pub async fn takes_requests(&self) -> Result<bool> {
        let status: serde_json::Value = self.get("/requests/status", &[]).await?;
        Ok(status["requests_enabled"] == true)
    }

    /// What people watch elsewhere, by theme.
    pub async fn suggestions(&self) -> Result<Vec<DiscoverSection>> {
        let sections: DiscoverSectionCollection = self.get("/requests/discover", &[]).await?;
        Ok(sections.items)
    }

    /// Films and series of the whole world by name, the first page.
    pub async fn search_requests(&self, query: &str) -> Result<Vec<RequestMediaResult>> {
        let page: RequestMediaPage =
            self.get("/requests/search", &[("q", query), ("media_type", "all"), ("page", "1")]).await?;
        Ok(page.results)
    }

    /// Asks for a title: it may start a download. Only ever on a click of the user.
    pub async fn request(&self, wanted: &MediaRequestCreate) -> Result<MediaRequest> {
        self.post("/requests", wanted).await
    }

    /// Takes a request back. The server refuses, with 409, once it was sent to what downloads.
    pub async fn cancel_request(&self, id: &str) -> Result<()> {
        self.tell_with(Method::POST, &format!("/requests/{id}/cancel"), &json!({})).await
    }

    /// Forgets a request that failed. The server refuses, with 409, when a part of it arrived.
    pub async fn remove_request(&self, id: &str) -> Result<()> {
        self.tell(Method::DELETE, &format!("/requests/{id}")).await
    }
}
