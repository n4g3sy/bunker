use reqwest::Method;

use crate::client::Client;
use crate::error::Result;
use crate::types::{CatalogItem, HomeDismissal, PatchWatchedInputBody, RatingSet};

/// How many episodes the server marks in one go.
pub const TOGETHER: usize = 100;

impl Client {
    pub async fn set_watchlist(&self, id: &str, on: bool) -> Result<()> {
        self.tell(if on { Method::PUT } else { Method::DELETE }, &format!("/watchlist/{id}")).await
    }

    pub async fn set_favorite(&self, id: &str, on: bool) -> Result<()> {
        self.tell(if on { Method::PUT } else { Method::DELETE }, &format!("/favorites/{id}")).await
    }

    /// What the profile thinks of a title, from 1 to 10. None takes it back.
    pub async fn rate(&self, id: &str, rating: Option<u8>) -> Result<()> {
        let path = format!("/ratings/{id}");
        match rating {
            Some(rating) => self.tell_with(Method::PUT, &path, &RatingSet { rating }).await,
            None => self.tell(Method::DELETE, &path).await,
        }
    }

    pub async fn set_watched(&self, id: &str, on: bool) -> Result<()> {
        self.tell(if on { Method::POST } else { Method::DELETE }, &format!("/watched/{id}")).await
    }

    /// Same for several episodes, which the server takes together or not at all.
    pub async fn set_all_watched(&self, ids: &[String], on: bool) -> Result<()> {
        for part in ids.chunks(TOGETHER) {
            let (watched, unwatched) = if on { (part.to_vec(), Vec::new()) } else { (Vec::new(), part.to_vec()) };
            self.tell_with(Method::PATCH, "/watched", &PatchWatchedInputBody { watched, unwatched }).await?;
        }
        Ok(())
    }

    /// Takes a film or a series out of what to go on with, until it is played again. Where it was left stays.
    pub async fn dismiss(&self, title: &str) -> Result<()> {
        for section in self.home().await? {
            if !matches!(section.section_type.as_str(), "continue_watching" | "next_up") {
                continue;
            }
            let of = |card: &&CatalogItem| card.series_id.as_deref().unwrap_or(&card.content_id) == title;
            for card in section.items.iter().filter(of) {
                // An episode that was not started comes from the one before it, in either row.
                let (surface, body) = match card.progress_updated_at.clone() {
                    Some(at) => ("continue_watching", HomeDismissal { progress_updated_at: Some(at), series_id: None }),
                    None => ("next_up", HomeDismissal { progress_updated_at: None, series_id: card.series_id.clone() }),
                };
                let path = format!("/home/dismissals/{surface}/{}", card.content_id);
                self.tell_with(Method::PUT, &path, &body).await?;
            }
        }
        Ok(())
    }
}
