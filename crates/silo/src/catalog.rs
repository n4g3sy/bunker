use serde::{Deserialize, Serialize};

use crate::client::Client;
use crate::error::{Error, Result};
use crate::types::{
    Calendar, CalendarEvent, CatalogItem, Episode, HistoryCard, List, MediaRequest, PersonalCollection, ProgressEntry,
    Season, Section, SectionCollection, ServerCollectionsOutputBody, UserLibrary, WatchTrickplay,
};

/// Artwork widths, in device pixels: a poster is 200 px wide at most on screen, twice that on a dense one.
const SIZES: [(&str, &str); 5] = [
    ("poster_width", "400"),
    ("backdrop_width", "1920"),
    ("logo_width", "800"),
    ("still_width", "640"),
    ("photo_width", "300"),
];
const PAGE: &str = "200";

/// A collection, by where it comes from: each kind is read its own way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shelf {
    /// Of the profile.
    Personal,
    /// Of the server.
    Library,
}

impl Client {
    /// One page of a wall, last added first. `kind` is `movie` or `series`.
    pub async fn catalog(&self, kind: &str, cursor: Option<&str>) -> Result<List<CatalogItem>> {
        let mut query = vec![("type", kind), ("sort", "-added_at"), ("limit", PAGE), ("skip_total", "true")];
        query.extend(SIZES);
        query.extend(cursor.map(|c| ("cursor", c)));
        self.get("/catalog", &query).await
    }

    /// The same, of one library.
    pub async fn catalog_of(&self, library: &str, kind: &str, cursor: Option<&str>) -> Result<List<CatalogItem>> {
        let mut query = vec![("library_id", library), ("type", kind), ("sort", "-added_at")];
        query.extend([("limit", PAGE), ("skip_total", "true")]);
        query.extend(SIZES);
        query.extend(cursor.map(|c| ("cursor", c)));
        self.get("/catalog", &query).await
    }

    pub async fn libraries(&self) -> Result<Vec<UserLibrary>> {
        Ok(self.get::<List<UserLibrary>>("/user/libraries", &[]).await?.items)
    }

    /// The whole answer, an `ItemDetail`: it is kept as it is for the title page.
    pub async fn item(&self, id: &str) -> Result<serde_json::Value> {
        self.get(&format!("/catalog/items/{id}"), &SIZES).await
    }

    pub async fn seasons(&self, series: &str) -> Result<Vec<Season>> {
        Ok(self.get::<List<Season>>(&format!("/catalog/series/{series}/seasons"), &SIZES).await?.items)
    }

    /// Of one season. The server has no episodes for the identifier of a series: ask for its seasons first.
    pub async fn episodes(&self, season: &str) -> Result<Vec<Episode>> {
        Ok(self.get::<List<Episode>>(&format!("/catalog/items/{season}/episodes"), &SIZES).await?.items)
    }

    /// The titles of the library somebody is in.
    pub async fn titles_of(&self, person: &str) -> Result<Vec<CatalogItem>> {
        let mut query = vec![("source", "person"), ("person_id", person), ("limit", PAGE)];
        query.extend(SIZES);
        Ok(self.get::<List<CatalogItem>>("/catalog", &query).await?.items)
    }

    /// Titles of the library that resemble this one, the closest first.
    pub async fn similar(&self, id: &str) -> Result<Vec<CatalogItem>> {
        let mut query = vec![("limit", "20")];
        query.extend(SIZES);
        Ok(self.get::<List<CatalogItem>>(&format!("/recommendations/similar/{id}"), &query).await?.items)
    }

    /// The collections that hold something: where from, identifier and name. Those of the profile first.
    pub async fn collections(&self) -> Result<Vec<(Shelf, String, String)>> {
        let own: List<PersonalCollection> = self.get("/collections", &[]).await?;
        let own = own.items.into_iter().filter(|c| c.item_count > 0).map(|c| (Shelf::Personal, c.id, c.name));
        let mut all: Vec<_> = own.collect();
        let shared: ServerCollectionsOutputBody = self.get("/collections/server", &[]).await?;
        for c in shared.libraries.into_iter().flat_map(|l| l.collections).filter(|c| c.item_count > 0) {
            // One that spans several libraries is in each of them.
            if !all.iter().any(|(_, id, _)| *id == c.id) {
                let shelf = if c.creator_profile_id.is_some() { Shelf::Personal } else { Shelf::Library };
                all.push((shelf, c.id, c.title));
            }
        }
        Ok(all)
    }

    /// The titles of a collection, in its order.
    pub async fn collection(&self, shelf: Shelf, id: &str) -> Result<Vec<CatalogItem>> {
        let source = match shelf {
            Shelf::Personal => "user_collection",
            Shelf::Library => "library_collection",
        };
        let mut found = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut query = vec![("source", source), ("collection_id", id), ("limit", PAGE)];
            query.extend(SIZES);
            query.extend(cursor.as_deref().map(|c| ("cursor", c)));
            let page: List<CatalogItem> = self.get("/catalog", &query).await?;
            cursor = page.next().map(str::to_owned);
            found.extend(page.items);
            if cursor.is_none() {
                return Ok(found);
            }
        }
    }

    /// The images for seeking in a film or an episode. None when the server has not made any. It keeps them by file
    /// and refuses to be asked by title only: these are of the first version that has some.
    pub async fn trickplay(&self, id: &str) -> Result<Option<WatchTrickplay>> {
        let versions = match self.watch(id).await {
            Ok(watch) => watch.versions,
            Err(Error::Refused { status: 404, .. }) => return Ok(None),
            Err(error) => return Err(error),
        };
        let Some(version) = versions.into_iter().find(|v| v.trickplay_available) else { return Ok(None) };
        match self.get(&format!("/watch/{id}/trickplay"), &[("file_id", &version.file_id)]).await {
            Ok(tiles) => Ok(Some(tiles)),
            Err(Error::Refused { status: 404, .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub async fn home(&self) -> Result<Vec<Section>> {
        let mut query = vec![("item_limit", "24")];
        query.extend(SIZES);
        Ok(self.get::<SectionCollection>("/home/sections", &query).await?.sections)
    }

    pub async fn watchlist(&self) -> Result<Vec<CatalogItem>> {
        self.all("/watchlist", PAGE).await
    }

    pub async fn favorites(&self) -> Result<Vec<CatalogItem>> {
        self.all("/favorites", PAGE).await
    }

    pub async fn progress(&self) -> Result<Vec<ProgressEntry>> {
        self.all("/progress", "100").await
    }

    pub async fn my_requests(&self) -> Result<Vec<MediaRequest>> {
        self.all("/requests/mine", "50").await
    }

    /// One page of what the profile watched, last first. Each title is in it once, and the pages are cut before the
    /// server drops what it already gave: one may be empty with others after it.
    pub async fn history(&self, cursor: Option<&str>) -> Result<List<HistoryCard>> {
        let mut query = vec![("limit", PAGE)];
        query.extend(SIZES);
        query.extend(cursor.map(|c| ("cursor", c)));
        self.get("/history", &query).await
    }

    /// What comes out between two dates, `2026-12-28`, 30 days apart at most. `zone` is where the days are those of,
    /// `Europe/Paris`: without it the server answers for UTC, and an evening in America falls on the wrong day.
    pub async fn calendar(&self, start: &str, end: &str, zone: Option<&str>) -> Result<Vec<CalendarEvent>> {
        let mut query = vec![("start", start), ("end", end)];
        query.extend(zone.map(|z| ("timezone", z)));
        let days: Calendar = self.get("/calendar", &query).await?;
        Ok(days.events.into_iter().flat_map(|day| day.items).collect())
    }

    /// Every page of a list. `limit` is the longest page the server gives.
    async fn all<T: serde::de::DeserializeOwned>(&self, path: &str, limit: &str) -> Result<Vec<T>> {
        let mut found = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut query = vec![("limit", limit)];
            query.extend(cursor.as_deref().map(|c| ("cursor", c)));
            let page: List<T> = self.get(path, &query).await?;
            cursor = page.next().map(str::to_owned);
            found.extend(page.items);
            if cursor.is_none() {
                return Ok(found);
            }
        }
    }
}
