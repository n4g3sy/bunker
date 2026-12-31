//! Brings what the server has into the database. Each step stands alone: whatever fails, the rest is up to date.

use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use silo::Client;
use silo::Shelf;
use silo::types::{
    CalendarEvent, CatalogItem, ItemDetail, MediaRequest, ProgressSyncItem, RequestMediaSeason, WatchTrickplay,
};

use crate::db::{self, Db, Mark};
use crate::diary;
use crate::folder::Folder;
use crate::model::Kind;
use crate::sheet::{SeasonState, seasons_note, similar_note, tiles_note};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Silo(#[from] silo::Error),
    #[error(transparent)]
    Db(#[from] db::Error),
    #[error("the disk: {0}")]
    Disk(std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Names of the notes.
pub const REQUESTS: &str = "requests";
pub const HIDDEN: &str = "requests:hidden";
pub const CALENDAR: &str = "calendar";
pub const COLLECTIONS: &str = "collections";
pub const FOLDERS: &str = "libraries";
const ROUND: &str = "round";
/// How far ahead the calendar looks. The server refuses a longer range.
const AHEAD_DAYS: i64 = 30;

/// Lists all the titles. `shown` is called each time there is something new to show.
pub async fn catalog(client: &Client, db: &Db, shown: impl Fn()) -> Result<()> {
    let round = db.note::<i64>(ROUND)?.unwrap_or(0) + 1;
    db.set_note(ROUND, &round)?;
    for (name, kind) in [("movie", Kind::Film), ("series", Kind::Series)] {
        let mut cursor: Option<String> = None;
        let mut pages = 0u32;
        loop {
            let page = client.catalog(name, cursor.as_deref()).await?;
            db.put_cards(&page.items, round)?;
            // The first page fills the screen. After that, less and less often: each reading costs more.
            if pages.is_power_of_two() || pages == 0 {
                shown();
            }
            pages += 1;
            cursor = page.next().map(str::to_owned);
            if cursor.is_none() {
                break;
            }
        }
        // Only a listing that reached its end can tell what is gone.
        let gone = db.sweep(kind, round)?;
        if gone > 0 {
            log::info!("{gone} titles are no longer on the server");
        }
        shown();
    }
    Ok(())
}

/// The titles added since the last listing: the first page is enough most of the time. When it holds them all, it also
/// tells what is gone.
pub async fn latest(client: &Client, db: &Db) -> Result<()> {
    for (name, kind) in [("movie", Kind::Film), ("series", Kind::Series)] {
        let page = client.catalog(name, None).await?;
        if page.next().is_some() {
            db.put_cards(&page.items, 0)?;
            continue;
        }
        let round = db.note::<i64>(ROUND)?.unwrap_or(0) + 1;
        db.set_note(ROUND, &round)?;
        db.put_cards(&page.items, round)?;
        let gone = db.sweep(kind, round)?;
        if gone > 0 {
            log::info!("{gone} titles are no longer on the server");
        }
    }
    Ok(())
}

/// The libraries of the server. Which one a title is in is only asked when several hold the same kind. `whole` reads
/// their lists to the end, otherwise what came lately is added.
pub async fn folders(client: &Client, db: &Db, whole: bool) -> Result<()> {
    let before: Vec<Folder> = db.note(FOLDERS)?.unwrap_or_default();
    let mut all: Vec<Folder> = Vec::new();
    for library in client.libraries().await? {
        let id = library.id.as_str().map_or_else(|| library.id.to_string(), str::to_owned);
        all.push(Folder { id, name: library.name, kind: library.r#type.to_lowercase(), titles: Vec::new() });
    }
    for (name, kind) in [("movie", Kind::Film), ("series", Kind::Series)] {
        if all.iter().filter(|f| f.holds(kind)).count() < 2 {
            continue;
        }
        for folder in all.iter_mut().filter(|f| f.holds(kind)) {
            let known = before.iter().find(|f| f.id == folder.id).filter(|f| !whole && !f.titles.is_empty());
            let mut cursor: Option<String> = None;
            loop {
                let page = client.catalog_of(&folder.id, name, cursor.as_deref()).await?;
                folder.titles.extend(page.items.iter().map(|c| c.content_id.clone()));
                cursor = page.next().map(str::to_owned).filter(|_| known.is_none());
                if cursor.is_none() {
                    break;
                }
            }
            folder.titles.extend(known.into_iter().flat_map(|f| f.titles.iter().cloned()));
        }
    }
    for folder in &mut all {
        folder.titles.sort();
        folder.titles.dedup();
    }
    if all != before {
        db.set_note(FOLDERS, &all)?;
    }
    Ok(())
}

/// Tells the server what was watched without it.
pub async fn catch_up(client: &Client, db: &Db) -> Result<()> {
    let left = db.unsent()?;
    for part in left.chunks(50) {
        let items: Vec<_> = part
            .iter()
            .map(|p| ProgressSyncItem {
                media_item_id: p.media_item_id.clone(),
                position_ms: (p.position_seconds * 1000.) as i64,
                duration_ms: (p.duration_seconds * 1000.) as i64,
                updated_at: p.updated_at.clone(),
            })
            .collect();
        let settled = client.catch_up(&items).await?;
        for (p, settled) in part.iter().zip(settled) {
            if settled {
                db.sent(&p.media_item_id, &p.updated_at)?;
            }
        }
    }
    Ok(())
}

/// Progress, and what to go on with.
pub async fn marks(client: &Client, db: &Db) -> Result<()> {
    catch_up(client, db).await?;
    db.put_progress(&client.progress().await?)?;
    let row =
        client.home().await?.into_iter().filter(|s| matches!(s.section_type.as_str(), "continue_watching" | "next_up"));
    let cards: Vec<CatalogItem> = row.flat_map(|s| s.items).collect();
    db.put_resume(&cards)?;
    Ok(())
}

/// The watchlist and the favourites, which may have changed on another device while nobody listened.
pub async fn lists(client: &Client, db: &Db) -> Result<()> {
    db.put_marked(Mark::Wanted, &client.watchlist().await?)?;
    db.put_marked(Mark::Liked, &client.favorites().await?)?;
    Ok(())
}

/// One reading of the requests at a time: an older answer must not come after a newer one.
static READING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// Held while the list of what is hidden changes.
static HIDING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn hiding() -> std::sync::MutexGuard<'static, ()> {
    HIDING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the account asked for. Returns whether something changed.
pub async fn requests(client: &Client, db: &Db) -> Result<bool> {
    let _turn = READING.lock().await;
    let mut requests: Vec<MediaRequest> = client.my_requests().await?;
    // The server lists those of every profile. Only the others keep a name, see `MediaRequest`.
    let own = client.profile().map(|p| p.id.as_str());
    for request in &mut requests {
        request.requested_by_profile_id.take_if(|by| own == Some(by.as_str()));
    }
    let known: Option<Vec<MediaRequest>> = db.note(REQUESTS)?;
    let before = known.as_deref().unwrap_or_default();
    for request in requests.iter_mut().filter(|r| r.poster_url.is_none()) {
        request.poster_url = request.poster_path.as_deref().and_then(silo::requests::poster);
        if request.poster_url.is_some() {
            continue;
        }
        // A request made from another app may have come without its poster. That is looked for once.
        request.poster_url = match before.iter().find(|k| k.id == request.id) {
            Some(known) => known.poster_url.clone(),
            None => {
                let detail = client.request_detail(&request.media_type, &request.tmdb_id.to_string()).await;
                detail.ok().and_then(|detail| silo::requests::poster(&detail.poster_path?))
            }
        };
    }
    let changed = known.as_ref() != Some(&requests);
    if changed {
        db.set_note(REQUESTS, &requests)?;
        // Those the server forgot are not there to be hidden.
        let _guard = hiding();
        let mut away: Hidden = db.note(HIDDEN)?.unwrap_or_default();
        let count = away.len();
        away.retain(|id, _| requests.iter().any(|r| r.id == *id));
        if away.len() != count {
            db.set_note(HIDDEN, &away)?;
        }
    }
    Ok(changed)
}

/// Requests that the user took off the list, and the state they were in: one that fails later comes back.
pub type Hidden = std::collections::BTreeMap<String, String>;

/// Takes a request off the list. On the server it stays as it is.
pub fn hide_request(db: &Db, id: &str) -> db::Result<()> {
    let known: Vec<MediaRequest> = db.note(REQUESTS)?.unwrap_or_default();
    let Some(request) = known.iter().find(|r| r.id == id) else { return Ok(()) };
    let _guard = hiding();
    let mut away: Hidden = db.note(HIDDEN)?.unwrap_or_default();
    away.insert(id.to_owned(), request.state.clone());
    db.set_note(HIDDEN, &away)
}

/// Puts back on the list what was taken off it.
pub fn show_hidden(db: &Db) -> db::Result<()> {
    let _guard = hiding();
    db.set_note(HIDDEN, &Hidden::default())
}

/// What comes out soon.
pub async fn calendar(client: &Client, db: &Db) -> Result<()> {
    let today = jiff::Zoned::now().date();
    let end = today.saturating_add(jiff::Span::new().days(AHEAD_DAYS));
    db.set_note(CALENDAR, &between(client, today, end).await?)?;
    Ok(())
}

/// What comes out in the four weeks from `start`.
pub async fn period(client: &Client, db: &Db, start: Date) -> Result<()> {
    let events = between(client, start, diary::last_day(start)).await?;
    db.put_period(start, jiff::Zoned::now().date(), &events)?;
    Ok(())
}

/// The days are those of this PC.
async fn between(client: &Client, start: Date, end: Date) -> Result<Vec<CalendarEvent>> {
    let zone = jiff::tz::TimeZone::system();
    Ok(client.calendar(&start.to_string(), &end.to_string(), zone.iana_name()).await?)
}

/// A page of the history: the one that starts now, or the one after `cursor`. Returns the cursor of the next one.
pub async fn history(client: &Client, db: &Db, cursor: Option<&str>) -> Result<Option<String>> {
    let page = client.history(cursor).await?;
    let next = page.next().map(str::to_owned);
    let cards: Vec<CatalogItem> = page.items.iter().map(|card| card.card.clone()).collect();
    db.put_cards(&cards, 0)?;
    db.put_history(&page.items, cursor.is_none(), next.is_none())?;
    Ok(next)
}

/// The episodes of the series of the history that nobody opened: without them it cannot say what was watched.
/// `read` is called after each.
pub async fn history_episodes(client: &Client, db: &Db, read: impl Fn()) -> Result<()> {
    for series in db.unread_series()? {
        match episodes(client, db, &series).await {
            Ok(()) => read(),
            Err(Error::Silo(silo::Error::Refused { .. } | silo::Error::Unexpected(_))) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

async fn episodes(client: &Client, db: &Db, series: &str) -> Result<()> {
    let seasons = client.seasons(series).await?;
    let mut episodes = Vec::new();
    for season in &seasons {
        episodes.extend(client.episodes(&season.content_id).await?);
    }
    db.put_seasons(series, &seasons, &episodes)?;
    Ok(())
}

/// A collection of the server and its titles, by their identifiers there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub shelf: Shelf,
    pub id: String,
    pub name: String,
    pub titles: Vec<String>,
}

/// The collections. One that cannot be read keeps the titles it had.
pub async fn collections(client: &Client, db: &Db) -> Result<()> {
    let before: Vec<Collection> = db.note(COLLECTIONS)?.unwrap_or_default();
    let mut all = Vec::new();
    for (shelf, id, name) in client.collections().await? {
        let titles = match client.collection(shelf, &id).await {
            Ok(cards) => {
                db.put_cards(&cards, 0)?;
                cards.into_iter().map(|c| c.content_id).collect()
            }
            Err(error @ (silo::Error::Offline | silo::Error::SignedOut | silo::Error::Locked)) => {
                return Err(error.into());
            }
            Err(error) => {
                log::warn!("a collection cannot be read: {error}");
                let known = before.iter().find(|c| c.shelf == shelf && c.id == id);
                known.map(|c| c.titles.clone()).unwrap_or_default()
            }
        };
        all.push(Collection { shelf, id, name, titles });
    }
    db.set_note(COLLECTIONS, &all)?;
    Ok(())
}

/// The whole page of one title.
pub async fn detail(client: &Client, db: &Db, id: &str) -> Result<()> {
    let body = client.item(id).await?;
    let detail: ItemDetail = serde_json::from_value(body.clone()).map_err(db::Error::from)?;
    db.put_detail(&detail, &body)?;
    Ok(())
}

/// Everything the page of a title shows. `kind` is known from the card.
pub async fn sheet(client: &Client, db: &Db, id: &str, kind: Kind) -> Result<()> {
    detail(client, db, id).await?;
    // Only an extra: some servers do not compute it, and the rest of the page does not wait on it.
    match client.similar(id).await {
        Ok(cards) => {
            db.put_cards(&cards, 0)?;
            let ids: Vec<&str> = cards.iter().map(|c| c.content_id.as_str()).collect();
            db.set_note(&similar_note(id), &ids)?;
        }
        Err(silo::Error::Refused { .. } | silo::Error::Unexpected(_)) => {}
        Err(error) => return Err(error.into()),
    }
    if kind == Kind::Film {
        // Most servers have no such images: the page then has no scenes.
        if let Some(tiles) = client.trickplay(id).await? {
            db.set_note(&tiles_note(id), &tiles)?;
        }
        return Ok(());
    }
    episodes(client, db, id).await?;
    // The seasons the library misses, when the server takes requests.
    let Some(tmdb) = db.tmdb(id)? else { return Ok(()) };
    match client.request_detail("series", &tmdb).await {
        Ok(known) => {
            let state = |s: &RequestMediaSeason| match s.availability.as_str() {
                "missing" if s.requested => SeasonState::Requested,
                "missing" => SeasonState::Missing,
                _ => SeasonState::Here,
            };
            let states: Vec<_> = known.seasons.iter().map(|s| (s.season_number, state(s))).collect();
            db.set_note(&seasons_note(id), &states)?;
        }
        Err(silo::Error::Refused { .. }) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

/// The images made for seeking in a film or an episode. Kept: they do not change.
pub async fn tiles(client: Option<&Client>, db: &Db, id: &str) -> Result<Option<WatchTrickplay>> {
    let note = tiles_note(id);
    if let Some(known) = db.note(&note)? {
        return Ok(Some(known));
    }
    let Some(client) = client else { return Ok(None) };
    let tiles = client.trickplay(id).await?;
    if let Some(tiles) = &tiles {
        db.set_note(&note, tiles)?;
    }
    Ok(tiles)
}

/// Somebody: the server knows all their titles, the pages already read only some.
pub async fn person(client: &Client, db: &Db, id: &str) -> Result<()> {
    let titles = client.titles_of(id).await?;
    db.put_cards(&titles, 0)?;
    db.put_titles_of(id, &titles)?;
    Ok(())
}
