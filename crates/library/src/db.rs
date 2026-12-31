//! The local database. The screens read nothing else: it opens at once and works without the server.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use silo::types::{CatalogItem, Episode, ItemDetail, ProgressEntry, Season};

use crate::model::{Art, Kind, Library, Next, Remote, Title};
use crate::text::fold;

/// Each step brings the schema from its index to the next version. Never edit one that was released.
const STEPS: [&str; 4] =
    [include_str!("schema.sql"), include_str!("kept.sql"), include_str!("facts.sql"), include_str!("local.sql")];
pub(crate) const SILO: &str = "silo";
/// Past this share a title is finished: only the credits are left.
pub(crate) const FINISHED: f64 = 0.95;
/// A film left before this second was only looked at: it starts from its beginning.
const BEGUN: f64 = 60.;

/// Whether this place is worth coming back to. What is short is well under way before a minute.
pub fn begun(position: f64, duration: f64) -> bool {
    position >= BEGUN || share(position, duration) >= 0.1
}

/// What the user says of a title.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    Wanted,
    Liked,
    Seen,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("database: {0}")]
    Json(#[from] serde_json::Error),
    #[error("database: {0}")]
    Io(#[from] std::io::Error),
    #[error("this database comes from a newer version")]
    TooNew,
}

pub type Result<T> = std::result::Result<T, Error>;

/// Cheap to clone. Writes and reads take turns: none is long.
#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        Self::prepare(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut sql: Connection) -> Result<Self> {
        // Losing the last second in a power cut is fine: the server has it.
        sql.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA temp_store = MEMORY;")?;
        let version: u32 = sql.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        let version = version as usize;
        if version > STEPS.len() {
            return Err(Error::TooNew);
        }
        for (i, step) in STEPS.iter().enumerate().skip(version) {
            let tx = sql.transaction()?;
            tx.execute_batch(step)?;
            tx.pragma_update(None, "user_version", (i + 1) as u32)?;
            tx.commit()?;
        }
        // Of this run only: after a crash nothing plays.
        sql.execute_batch("CREATE TEMP TABLE watching (id TEXT NOT NULL)")?;
        Ok(Self(Arc::new(Mutex::new(sql))))
    }

    pub(crate) fn sql(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn write<T>(&self, work: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let mut sql = self.sql();
        let tx = sql.transaction()?;
        let done = work(&tx)?;
        tx.commit()?;
        Ok(done)
    }

    // ---- notes ---------------------------------------------------------------------------

    pub fn note<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        let body: Option<String> =
            self.sql().query_row("SELECT body FROM note WHERE name = ?1", [name], |row| row.get(0)).optional()?;
        Ok(body.map(|body| serde_json::from_str(&body)).transpose()?)
    }

    pub fn set_note(&self, name: &str, value: &impl Serialize) -> Result<()> {
        let body = serde_json::to_string(value)?;
        self.sql().execute("INSERT OR REPLACE INTO note VALUES (?1, ?2)", params![name, body])?;
        Ok(())
    }

    // ---- what the server says ------------------------------------------------------------

    /// Adds or updates cards. `round` is the number of the full listing they come from, 0 outside of one.
    pub fn put_cards(&self, cards: &[CatalogItem], round: i64) -> Result<()> {
        self.write(|tx| {
            let mut put = tx.prepare_cached(
                "INSERT INTO copy (source, id, key, kind, title, year, minutes, overview, added, poster, backdrop, logo,
                                   wanted, liked, seen, round, genres, rating, age)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
                 ON CONFLICT DO UPDATE SET key = excluded.key, title = excluded.title, year = excluded.year,
                   minutes = excluded.minutes, added = excluded.added, poster = excluded.poster,
                   backdrop = excluded.backdrop, logo = excluded.logo, seen = excluded.seen,
                   wanted = excluded.wanted, liked = excluded.liked, round = max(round, excluded.round),
                   genres = excluded.genres, rating = excluded.rating, age = excluded.age,
                   overview = CASE excluded.overview WHEN '' THEN overview ELSE excluded.overview END",
            )?;
            for card in cards {
                let Some(kind) = kind(&card.r#type) else { continue };
                let marks = card.user_state.clone().unwrap_or_default();
                put.execute(params![
                    SILO,
                    card.content_id,
                    key(card, kind),
                    kind as u8,
                    card.title,
                    card.year.unwrap_or(0),
                    card.runtime.unwrap_or(0.),
                    card.overview.as_deref().unwrap_or(""),
                    card.added_at.as_deref().unwrap_or(""),
                    card.poster_url,
                    card.backdrop_url,
                    card.logo_url,
                    marks.in_watchlist,
                    marks.is_favorite,
                    marks.played,
                    round,
                    card.genres.join("\n"),
                    card.rating_imdb.or(card.rating_tmdb).unwrap_or(0.),
                    card.content_rating.as_deref().unwrap_or(""),
                ])?;
            }
            Ok(())
        })
    }

    /// Forgets what the full listing `round` did not have. Returns how many titles went.
    pub fn sweep(&self, kind: Kind, round: i64) -> Result<usize> {
        self.write(|tx| {
            let gone = tx.execute(
                "DELETE FROM copy WHERE source = ?1 AND kind = ?2 AND round < ?3",
                params![SILO, kind as u8, round],
            )?;
            for table in ["DELETE FROM episode", "DELETE FROM season"] {
                let orphans = "WHERE source = ?1 AND series NOT IN (SELECT id FROM copy WHERE source = ?1)";
                tx.execute(&format!("{table} {orphans}"), [SILO])?;
            }
            tx.execute(
                "DELETE FROM credit WHERE source = ?1 AND title NOT IN (SELECT id FROM copy WHERE source = ?1)",
                [SILO],
            )?;
            Ok(gone)
        })
    }

    /// `body` is the whole answer, kept for the title page.
    pub fn put_detail(&self, detail: &ItemDetail, body: &serde_json::Value) -> Result<()> {
        self.put_cards(std::slice::from_ref(&detail.card), 0)?;
        let id = &detail.card.content_id;
        let jobs = |wanted: &[&str]| {
            let mut names: Vec<&str> = Vec::new();
            for credit in detail.crew.iter().filter(|c| wanted.contains(&c.job.as_str())) {
                if !names.contains(&credit.name.as_str()) {
                    names.push(&credit.name);
                }
            }
            names.truncate(2);
            names.join(", ")
        };
        let made_by = match detail.card.r#type.as_str() {
            "series" => jobs(&["Creator", "Created By", "Series Creator"]),
            _ => jobs(&["Director"]),
        };
        self.write(|tx| {
            tx.execute(
                "UPDATE copy SET made_by = ?3, detail = ?4, rated = ?5 WHERE source = ?1 AND id = ?2",
                params![SILO, id, made_by, body.to_string(), detail.user_rating.unwrap_or(0)],
            )?;
            tx.execute("DELETE FROM credit WHERE source = ?1 AND title = ?2", [SILO, id])?;
            let mut person = tx.prepare_cached("INSERT OR REPLACE INTO person VALUES (?1, ?2, ?3)")?;
            let mut credit = tx.prepare_cached("INSERT OR REPLACE INTO credit VALUES (?1, ?2, ?3, ?4, ?5)")?;
            let mut cast: Vec<_> = detail.cast.iter().collect();
            cast.sort_by_key(|c| c.order);
            for (place, c) in cast.into_iter().enumerate() {
                // Somebody the server has no page for is still named.
                let who = c.person_id.clone().unwrap_or_else(|| format!("name:{}", c.name));
                person.execute(params![who, c.name, c.photo_url])?;
                credit.execute(params![SILO, id, place as i64, who, c.character])?;
            }
            Ok(())
        })
    }

    /// The server has no page for it: it is not asked again.
    pub fn skip_detail(&self, id: &str) -> Result<()> {
        self.sql().execute("UPDATE copy SET detail = '{}' WHERE source = ?1 AND id = ?2", [SILO, id])?;
        Ok(())
    }

    /// The seasons of a series and all their episodes.
    pub fn put_seasons(&self, series: &str, seasons: &[Season], episodes: &[Episode]) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM season WHERE source = ?1 AND series = ?2", [SILO, series])?;
            tx.execute("DELETE FROM episode WHERE source = ?1 AND series = ?2", [SILO, series])?;
            let mut put = tx.prepare_cached("INSERT OR REPLACE INTO season VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
            for s in seasons {
                put.execute(params![SILO, series, s.season_number, s.content_id, s.title, s.poster_url])?;
            }
            let mut put = tx.prepare_cached(
                "INSERT OR REPLACE INTO episode (source, id, series, season, number, title, overview, minutes, still, aired)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            for e in episodes {
                put.execute(params![
                    SILO,
                    e.content_id,
                    series,
                    e.season_number,
                    e.episode_number,
                    e.title,
                    e.overview.as_deref().unwrap_or(""),
                    e.runtime,
                    e.still_url,
                    e.air_date,
                ])?;
            }
            crate::local::settle(tx)
        })
    }

    /// Adds the titles somebody is in. Their place in the credits is not known: after everybody else.
    pub fn put_titles_of(&self, person: &str, titles: &[CatalogItem]) -> Result<()> {
        self.write(|tx| {
            let mut put = tx.prepare_cached(
                "INSERT INTO credit SELECT ?1, ?2, 1000 + coalesce(max(place), 0), ?3, '' FROM credit
                 WHERE source = ?1 AND title = ?2
                 HAVING NOT EXISTS (SELECT 1 FROM credit WHERE source = ?1 AND title = ?2 AND person = ?3)",
            )?;
            for title in titles.iter().filter(|t| kind(&t.r#type).is_some()) {
                put.execute(params![SILO, title.content_id, person])?;
            }
            Ok(())
        })
    }

    /// The people of the titles already read whose name contains `query`, those with the most titles first.
    pub fn people(&self, query: &str, limit: usize) -> Result<Vec<(String, String, Option<Art>)>> {
        let query = fold(query.trim());
        let sql = self.sql();
        // Accents: SQLite cannot compare without them.
        let mut names = sql.prepare_cached("SELECT id, name FROM person")?;
        let all = names.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
        let mut found = Vec::new();
        for one in all {
            let (id, name) = one?;
            if fold(&name).contains(&query) {
                found.push(id);
            }
        }
        // Enough to choose among, when only one letter is typed.
        found.truncate(500);
        let mut known = sql.prepare_cached(
            "SELECT name, photo, (SELECT count(DISTINCT title) FROM credit WHERE person = id) FROM person WHERE id = ?1",
        )?;
        let mut people = Vec::new();
        for id in found {
            let (name, photo, titles) =
                known.query_row([&id], |row| Ok((row.get::<_, String>(0)?, art(row, 1)?, row.get::<_, u32>(2)?)))?;
            people.push((titles, id, name, photo));
        }
        people.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
        Ok(people.into_iter().take(limit).map(|(_, id, name, photo)| (id, name, photo)).collect())
    }

    /// The TMDB identifier of a title of the server.
    pub fn tmdb(&self, id: &str) -> Result<Option<String>> {
        let find = "SELECT key FROM copy WHERE source = ?1 AND id = ?2";
        let key: Option<String> = self.sql().query_row(find, [SILO, id], |row| row.get(0)).optional()?;
        Ok(key.filter(|k| k.starts_with("tmdb:")).and_then(|k| k.rsplit(':').next().map(str::to_owned)))
    }

    /// The user marked a title. Shown at once: the server follows.
    pub fn mark(&self, id: &str, mark: Mark, on: bool) -> Result<()> {
        let column = match mark {
            Mark::Wanted => "wanted",
            Mark::Liked => "liked",
            Mark::Seen => "seen",
        };
        self.write(|tx| {
            // The other copies follow: a film is shown with the marks of all of them.
            let set = format!("UPDATE copy SET {column} = (id = ?1 AND ?2) WHERE {SAME}");
            tx.execute(&set, params![id, on])?;
            if mark == Mark::Seen {
                // Seen or not, it is no longer in progress.
                let copies = format!("(SELECT id FROM copy WHERE {SAME})");
                tx.execute(&format!("DELETE FROM progress WHERE id = ?1 OR id IN {copies}"), [id])?;
                tx.execute(&format!("DELETE FROM resume WHERE title = ?1 OR title IN {copies}"), [id])?;
                // An episode has no copy: that it was seen is only written here.
                if on {
                    tx.execute(
                        "INSERT INTO progress SELECT id, 0, minutes * 60.0, 1, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), source = 'silo'
                         FROM episode WHERE id = ?1 LIMIT 1",
                        [id],
                    )?;
                }
            }
            Ok(())
        })
    }

    /// The episodes that the server has, among these: it refuses them all for one that it does not know.
    pub fn on_server(&self, ids: &[String]) -> Result<Vec<String>> {
        let sql = self.sql();
        let mut find = sql.prepare_cached("SELECT EXISTS (SELECT 1 FROM episode WHERE id = ?1 AND source = ?2)")?;
        let mut known = Vec::new();
        for id in ids {
            if find.query_row([id, SILO], |row| row.get(0))? {
                known.push(id.clone());
            }
        }
        Ok(known)
    }

    /// The user marked episodes. What only this PC has stays unsent, or the next list of the server would erase it.
    /// What to go on with moves to the first one after them that was not seen.
    pub fn mark_episodes(&self, ids: &[String], on: bool, now: &str) -> Result<()> {
        self.write(|tx| {
            for id in ids {
                tx.prepare_cached("DELETE FROM progress WHERE id = ?1")?.execute([id])?;
                if on {
                    tx.prepare_cached(
                        "INSERT INTO progress SELECT id, 0, minutes * 60.0, 1, ?2, source = 'silo'
                         FROM episode WHERE id = ?1 LIMIT 1",
                    )?
                    .execute([id, now])?;
                }
            }
            if !on {
                return Ok(());
            }
            for id in ids {
                let find = "SELECT e.series, e.season, e.number FROM resume r JOIN episode e ON e.id = r.episode
                            WHERE r.episode = ?1";
                let read = |row: &Row| Ok((row.get(0)?, row.get(1)?, row.get(2)?));
                let current: Option<(String, u32, u32)> = tx.prepare_cached(find)?.query_row([id], read).optional()?;
                let Some((series, season, number)) = current else { continue };
                let moved = tx.execute(
                    "UPDATE resume SET (episode, season, number, position, duration) =
                       (SELECT e.id, e.season, e.number, 0, e.minutes * 60.0 FROM episode e
                        LEFT JOIN progress p ON p.id = e.id
                        WHERE e.series = ?2 AND e.season > 0 AND (e.season, e.number) > (?3, ?4) AND NOT coalesce(p.done, 0)
                        ORDER BY e.season, e.number LIMIT 1)
                     WHERE episode = ?1 AND EXISTS
                       (SELECT 1 FROM episode e LEFT JOIN progress p ON p.id = e.id
                        WHERE e.series = ?2 AND e.season > 0 AND (e.season, e.number) > (?3, ?4) AND NOT coalesce(p.done, 0))",
                    params![id, series, season, number],
                )?;
                if moved == 0 {
                    tx.execute("DELETE FROM resume WHERE episode = ?1", [id])?;
                }
            }
            Ok(())
        })
    }

    /// Takes a title out of what to go on with. Where it was left stays.
    pub fn dismiss(&self, id: &str) -> Result<()> {
        let copies = format!("(SELECT id FROM copy WHERE {SAME})");
        self.sql().execute(&format!("DELETE FROM resume WHERE title = ?1 OR title IN {copies}"), [id])?;
        Ok(())
    }

    /// What the user thinks of a title, from 1 to 10. 0 takes it back.
    pub fn rate(&self, id: &str, rated: u8) -> Result<()> {
        let set = format!("UPDATE copy SET rated = CASE id WHEN ?1 THEN ?2 ELSE 0 END WHERE {SAME}");
        self.sql().execute(&set, params![id, rated])?;
        Ok(())
    }

    /// Replaces the whole list of a mark. For `Wanted` and `Liked`, which the server can list.
    pub fn put_marked(&self, mark: Mark, titles: &[CatalogItem]) -> Result<()> {
        let column = match mark {
            Mark::Wanted => "wanted",
            Mark::Liked => "liked",
            Mark::Seen => "seen",
        };
        self.write(|tx| {
            tx.execute(&format!("UPDATE copy SET {column} = 0 WHERE source = ?1 AND {column} = 1"), [SILO])?;
            let mut put = tx.prepare(&format!("UPDATE copy SET {column} = 1 WHERE source = ?1 AND id = ?2"))?;
            for title in titles {
                put.execute([SILO, &title.content_id])?;
            }
            Ok(())
        })
    }

    /// The titles whose page was never read, most recent first.
    pub fn without_detail(&self, limit: usize) -> Result<Vec<String>> {
        let sql = self.sql();
        let mut find = sql.prepare_cached(
            "SELECT id FROM copy WHERE source = ?1 AND detail IS NULL ORDER BY added DESC, id LIMIT ?2",
        )?;
        let found = find.query_map(params![SILO, limit as i64], |row| row.get(0))?;
        Ok(found.collect::<rusqlite::Result<_>>()?)
    }

    /// Replaces what the server knows of the progress. What it was not told yet stays.
    pub fn put_progress(&self, all: &[ProgressEntry]) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM progress WHERE sent = 1", [])?;
            let mut put = tx.prepare_cached("INSERT OR IGNORE INTO progress VALUES (?1, ?2, ?3, ?4, ?5, 1)")?;
            for p in all {
                put.execute(params![
                    p.media_item_id,
                    p.position_seconds,
                    p.duration_seconds,
                    p.completed,
                    p.updated_at
                ])?;
            }
            Ok(())
        })
    }

    /// Where a film or an episode was left. Known here at once, and by the server once it was told: see `unsent`.
    /// Past the credits it is finished, and a series goes on with its next episode.
    pub fn leave_at(&self, id: &str, position: f64, duration: f64, now: &str) -> Result<()> {
        let done = share(position, duration) >= FINISHED;
        self.write(|tx| {
            tx.prepare_cached("INSERT OR REPLACE INTO progress VALUES (?1, ?2, ?3, ?4, ?5, 0)")?
                .execute(params![id, position, duration, done, now])?;
            let find = "SELECT series, season, number FROM episode WHERE id = ?1";
            let episode = tx
                .prepare_cached(find)?
                .query_row([id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?, row.get::<_, u32>(2)?)));
            // What to go on with: this one, or the one after it.
            let (title, on) = match episode.optional()? {
                None => (id.to_owned(), (!done).then_some((None, None, None, position, duration))),
                Some((series, season, number)) if !done => {
                    (series, Some((Some(id.to_owned()), Some(season), Some(number), position, duration)))
                }
                Some((series, season, number)) => {
                    let next = tx
                        .prepare_cached(
                            "SELECT id, season, number, minutes * 60.0 FROM episode
                             WHERE series = ?1 AND season > 0 AND (season, number) > (?2, ?3)
                             ORDER BY season, number LIMIT 1",
                        )?
                        .query_row(params![series, season, number], |row| {
                            Ok((row.get(0)?, row.get(1)?, row.get(2)?, 0., row.get(3)?))
                        })
                        .optional()?;
                    (series, next)
                }
            };
            let Some((episode, season, number, position, duration)) = on else {
                tx.execute("DELETE FROM resume WHERE title = ?1", [&title])?;
                return Ok(());
            };
            let known = tx
                .prepare_cached(
                    "UPDATE resume SET episode = ?2, season = ?3, number = ?4, position = ?5, duration = ?6
                     WHERE title = ?1",
                )?
                .execute(params![title, episode, season, number, position, duration])?;
            if known == 0 {
                // Watched last: first of the row.
                tx.execute(
                    "INSERT INTO resume SELECT coalesce(min(place), 0) - 1, ?1, ?2, ?3, ?4, ?5, ?6 FROM resume",
                    params![title, episode, season, number, position, duration],
                )?;
            }
            Ok(())
        })
    }

    /// The second to start from. 0 for what was never started, or was finished. What was finished once and is being
    /// watched again has a place too: the server says `completed` with a position.
    pub fn place(&self, id: &str) -> Result<f64> {
        let find = "SELECT position, duration FROM progress WHERE id = ?1 AND position > 0";
        let found = self.sql().query_row(find, [id], |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
        Ok(found.filter(|&(at, of)| begun(at, of) && share(at, of) < FINISHED).map_or(0., |(at, _): (f64, f64)| at))
    }

    /// A film that plays tells the server by itself, until it ends. Told by the rest of the app as well, each second
    /// written would be a message, whose echo is one more reason to look for what was not sent.
    pub fn watching(&self, id: &str, on: bool) -> Result<()> {
        // One line per run: a film left and started again at once has two, and the first to end leaves the other.
        let sql = match on {
            true => "INSERT INTO watching VALUES (?1)",
            false => "DELETE FROM watching WHERE rowid = (SELECT rowid FROM watching WHERE id = ?1 LIMIT 1)",
        };
        self.sql().execute(sql, [id])?;
        Ok(())
    }

    /// What the server was not told yet. Files that only this PC has stay here.
    pub fn unsent(&self) -> Result<Vec<ProgressEntry>> {
        let sql = self.sql();
        let mut find = sql.prepare_cached(
            "SELECT id, position, duration, done, updated FROM progress WHERE sent = 0
             AND id NOT IN (SELECT id FROM watching)
             AND (id IN (SELECT id FROM copy WHERE source = ?1) OR id IN (SELECT id FROM episode WHERE source = ?1))",
        )?;
        let found = find.query_map([SILO], |row| {
            Ok(ProgressEntry {
                media_item_id: row.get(0)?,
                position_seconds: row.get(1)?,
                duration_seconds: row.get(2)?,
                completed: row.get(3)?,
                updated_at: row.get(4)?,
            })
        })?;
        Ok(found.collect::<rusqlite::Result<_>>()?)
    }

    /// The server knows it now, unless the film went on since.
    pub fn sent(&self, id: &str, updated: &str) -> Result<()> {
        self.sql().execute("UPDATE progress SET sent = 1 WHERE id = ?1 AND updated = ?2", [id, updated])?;
        Ok(())
    }

    /// What to go on with, in the order of the server.
    pub fn put_resume(&self, cards: &[CatalogItem]) -> Result<()> {
        self.write(|tx| {
            // The server knows nothing of what only this PC has.
            tx.execute("DELETE FROM resume WHERE title NOT IN (SELECT id FROM copy WHERE source = 'pc')", [])?;
            let mut put = tx.prepare_cached("INSERT INTO resume VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?;
            for (place, card) in cards.iter().enumerate() {
                let title = card.series_id.as_ref().unwrap_or(&card.content_id);
                let episode = card.series_id.is_some().then_some(&card.content_id);
                put.execute(params![
                    place as i64,
                    title,
                    episode,
                    card.season_number,
                    card.episode_number,
                    card.position_seconds.unwrap_or(0.),
                    card.duration_seconds.unwrap_or(0.),
                ])?;
            }
            Ok(())
        })
    }

    // ---- what the screens show -----------------------------------------------------------

    /// Everything the walls and the home page show.
    pub fn read(&self) -> Result<Library> {
        let kept = self.kept()?;
        let sql = self.sql();
        let left = lefts(&sql)?;
        let mut titles: Vec<Title> = Vec::new();
        let mut places: HashMap<String, usize> = HashMap::new();
        let mut by_copy: HashMap<String, usize> = HashMap::new();
        // The copy of the server first: it is the one with artwork.
        let mut all = sql.prepare(
            "SELECT key, source, id, kind, title, made_by, year, minutes, overview, poster, backdrop, logo, path, wanted,
                    liked, seen, genres, rating, age, rated, added
             FROM copy ORDER BY added DESC, source DESC, id",
        )?;
        let mut rows = all.query([])?;
        while let Some(row) = rows.next()? {
            let (key, id): (String, String) = (row.get(0)?, row.get(2)?);
            let place = match places.get(&key) {
                Some(&place) => {
                    merge(&mut titles[place], row)?;
                    place
                }
                None => {
                    titles.push(title(key.clone(), row)?);
                    places.insert(key, titles.len() - 1);
                    titles.len() - 1
                }
            };
            if let Some((progress, next)) = left.get(&id) {
                titles[place].progress = *progress;
                titles[place].next = next.clone();
            }
            by_copy.insert(id, place);
        }
        let mut library = Library::new(titles);
        let mut resume = sql.prepare("SELECT title, episode IS NULL, position, duration FROM resume ORDER BY place")?;
        let mut rows = resume.query([])?;
        while let Some(row) = rows.next()? {
            // A film that was only looked at is not to be resumed.
            if row.get(1)? && !begun(row.get(2)?, row.get(3)?) {
                continue;
            }
            if let Some(&place) = by_copy.get(&row.get::<_, String>(0)?)
                && !library.resume.contains(&place)
            {
                library.resume.push(place);
            }
        }
        let mut local = sql.prepare("SELECT path, title FROM local")?;
        for row in local.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))? {
            let (path, title) = row?;
            library.paths.insert(path.into(), title);
        }
        // An episode plays as the one of the server when there is one: the place where it is left is the same.
        let mut local = sql.prepare(
            "SELECT e.series, e.path, coalesce(s.id, e.id) FROM episode e
             LEFT JOIN copy c ON c.source = 'silo' AND c.key = e.series
             LEFT JOIN episode s ON s.source = 'silo' AND s.series = c.id AND s.season = e.season AND s.number = e.number
             WHERE e.source = 'pc' AND e.path IS NOT NULL",
        )?;
        let mut rows = local.query([])?;
        while let Some(row) = rows.next()? {
            library.files.insert(row.get(2)?, row.get::<_, String>(1)?.into());
            if let Some(place) = library.find(&row.get::<_, String>(0)?) {
                library.titles[place].here = true;
            }
        }
        for copy in &kept {
            let Some(path) = copy.path.as_ref().filter(|path| path.exists()) else { continue };
            library.files.insert(copy.id.clone(), path.clone());
            if let Some(&place) = by_copy.get(&copy.title) {
                let title = &mut library.titles[place];
                title.here = true;
                if !title.is_series() {
                    title.file.get_or_insert_with(|| path.clone());
                }
            }
        }
        library.kept = kept;
        Ok(library)
    }
}

pub(crate) fn share(position: f64, duration: f64) -> f64 {
    if duration > 0. { (position / duration).clamp(0., 1.) } else { 0. }
}

pub(crate) fn art(row: &Row, column: usize) -> rusqlite::Result<Option<Art>> {
    Ok(row.get::<_, Option<String>>(column)?.filter(|a| !a.is_empty()).map(|a| match a.strip_prefix("file:") {
        Some(path) => Art::File(path.into()),
        None => Art::Silo(Remote(a)),
    }))
}

/// How far each title was watched, by identifier of the copy.
fn lefts(sql: &Connection) -> Result<HashMap<String, (f32, Option<Next>)>> {
    let mut left = HashMap::new();
    let mut films = sql.prepare("SELECT id, position, duration FROM progress WHERE position > 0")?;
    let mut rows = films.query([])?;
    while let Some(row) = rows.next()? {
        let (at, of) = (row.get(1)?, row.get(2)?);
        let share = share(at, of);
        if begun(at, of) && share < FINISHED {
            left.insert(row.get(0)?, (share as f32, None));
        }
    }
    let mut current = sql.prepare("SELECT title, episode, season, number, position, duration FROM resume")?;
    let mut rows = current.query([])?;
    while let Some(row) = rows.next()? {
        let (at, of): (f64, f64) = (row.get(4)?, row.get(5)?);
        let next = match (row.get(1)?, row.get(2)?, row.get(3)?) {
            (Some(id), Some(season), Some(number)) => Some(Next { id, season, number, minutes: (of / 60.) as f32 }),
            _ => None,
        };
        left.insert(row.get(0)?, (if begun(at, of) { share(at, of) as f32 } else { 0. }, next));
    }
    Ok(left)
}

fn title(key: String, row: &Row) -> rusqlite::Result<Title> {
    let (name, by): (String, String) = (row.get(4)?, row.get(5)?);
    let on_silo = row.get::<_, String>(1)? == SILO;
    Ok(Title {
        id: key,
        kind: match row.get::<_, u8>(3)? {
            1 => Kind::Series,
            2 => Kind::Video,
            _ => Kind::Film,
        },
        folded: Title::fold(&name, &by),
        title: name,
        by,
        year: row.get(6)?,
        minutes: row.get(7)?,
        progress: 0.,
        overview: row.get(8)?,
        poster: art(row, 9)?,
        backdrop: art(row, 10)?,
        logo: art(row, 11)?,
        scenes: Vec::new(),
        file: row.get::<_, Option<String>>(12)?.map(Into::into),
        here: row.get::<_, Option<String>>(12)?.is_some(),
        silo: if on_silo { Some(row.get(2)?) } else { None },
        next: None,
        wanted: row.get(13)?,
        liked: row.get(14)?,
        seen: row.get(15)?,
        genres: crate::text::genres(row.get::<_, String>(16)?.lines()),
        rating: row.get(17)?,
        age: row.get(18)?,
        rated: row.get(19)?,
        added: row.get(20)?,
    })
}

/// Completes a title with another copy of it.
fn merge(title: &mut Title, row: &Row) -> rusqlite::Result<()> {
    let other = self::title(String::new(), row)?;
    title.file = title.file.take().or(other.file);
    title.here |= other.here;
    title.silo = title.silo.take().or(other.silo);
    title.poster = title.poster.take().or(other.poster);
    title.backdrop = title.backdrop.take().or(other.backdrop);
    title.logo = title.logo.take().or(other.logo);
    title.wanted |= other.wanted;
    title.liked |= other.liked;
    title.seen |= other.seen;
    title.rated = title.rated.max(other.rated);
    if title.genres.is_empty() {
        title.genres = other.genres;
    }
    if title.rating == 0. {
        title.rating = other.rating;
    }
    if title.overview.is_empty() {
        title.overview = other.overview;
    }
    if title.by.is_empty() {
        (title.by, title.folded) = (other.by, Title::fold(&title.title, &title.by));
    }
    if title.minutes == 0. {
        title.minutes = other.minutes;
    }
    Ok(())
}

/// The copies of the title whose identifier is `?1`.
const SAME: &str = "key IN (SELECT key FROM copy WHERE id = ?1)";

fn kind(name: &str) -> Option<Kind> {
    match name {
        "movie" => Some(Kind::Film),
        "series" => Some(Kind::Series),
        _ => None,
    }
}

/// The same work has the same key wherever it is.
fn key(card: &CatalogItem, kind: Kind) -> String {
    let what = if kind == Kind::Series { "tv" } else { "movie" };
    let known = |id: &Option<String>| id.clone().filter(|id| !id.is_empty() && id != "0");
    if let Some(id) = known(&card.tmdb_id) {
        return format!("tmdb:{what}:{id}");
    }
    if let Some(id) = known(&card.imdb_id) {
        return format!("imdb:{id}");
    }
    match known(&card.tvdb_id) {
        Some(id) => format!("tvdb:{what}:{id}"),
        None => format!("silo:{}", card.content_id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: &str, tmdb: Option<&str>, added: &str) -> CatalogItem {
        CatalogItem {
            content_id: id.into(),
            r#type: "movie".into(),
            title: format!("Film {id}"),
            tmdb_id: tmdb.map(Into::into),
            added_at: Some(added.into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_film_in_two_places_is_one_poster() {
        let db = Db::in_memory().unwrap();
        db.put_cards(&[card("a", Some("7"), "2026-01-02T00:00:00Z"), card("b", None, "2026-01-01T00:00:00Z")], 1)
            .unwrap();
        db.sql()
            .execute(
                "INSERT INTO copy (source, id, key, kind, title, made_by, path) VALUES ('pc', 'f', 'tmdb:movie:7', 0, 'x', 'Y', '/x.mkv')",
                [],
            )
            .unwrap();
        let library = db.read().unwrap();
        assert_eq!(library.titles.len(), 2);
        let film = &library.titles[library.find("tmdb:movie:7").unwrap()];
        assert_eq!((film.title.as_str(), film.by.as_str(), film.silo.as_deref()), ("Film a", "Y", Some("a")));
        assert!(film.file.is_some() && library.find("silo:b").is_some());
    }

    #[test]
    fn a_full_listing_forgets_what_is_gone() {
        let db = Db::in_memory().unwrap();
        db.put_cards(&[card("a", None, "1"), card("b", None, "2")], 1).unwrap();
        db.put_cards(&[card("a", None, "1")], 2).unwrap();
        // An update outside of a listing does not make it look older.
        db.put_cards(&[card("a", None, "1")], 0).unwrap();
        assert_eq!(db.sweep(Kind::Film, 2).unwrap(), 1);
        assert_eq!(db.read().unwrap().titles.len(), 1);
    }

    #[test]
    fn progress_the_server_was_not_told_stays() {
        let db = Db::in_memory().unwrap();
        db.put_cards(&[card("a", None, "1"), card("b", None, "2")], 1).unwrap();
        db.sql().execute("INSERT INTO progress VALUES ('a', 50, 100, 0, 'now', 0)", []).unwrap();
        let entry = |id: &str, position| ProgressEntry {
            media_item_id: id.into(),
            position_seconds: position,
            duration_seconds: 100.,
            completed: false,
            updated_at: "before".into(),
        };
        db.put_progress(&[entry("a", 10.), entry("b", 98.)]).unwrap();
        let library = db.read().unwrap();
        let progress = |id: &str| library.titles[library.find(id).unwrap()].progress;
        assert_eq!((progress("silo:a"), progress("silo:b")), (0.5, 0.));
    }

    #[test]
    fn a_series_goes_on_with_its_next_episode() {
        let db = Db::in_memory().unwrap();
        db.put_cards(&[CatalogItem { r#type: "series".into(), ..card("s", None, "1") }], 1).unwrap();
        let episode = |season_number, episode_number| Episode {
            content_id: format!("s{season_number}e{episode_number}"),
            season_number,
            episode_number,
            title: String::new(),
            overview: None,
            runtime: 50.,
            still_url: None,
            air_date: None,
            user_data: None,
        };
        db.put_seasons("s", &[], &[episode(1, 1), episode(1, 2), episode(2, 1)]).unwrap();
        let next = |db: &Db| {
            let library = db.read().unwrap();
            let title = &library.titles[library.find("silo:s").unwrap()];
            (title.next.as_ref().map(|n| n.id.clone()), title.progress, library.resume.len())
        };
        db.leave_at("s1e2", 1500., 3000., "a").unwrap();
        assert_eq!((next(&db), db.place("s1e2").unwrap()), ((Some("s1e2".into()), 0.5, 1), 1500.));
        db.leave_at("s1e2", 2950., 3000., "b").unwrap();
        assert_eq!((next(&db), db.place("s1e2").unwrap()), ((Some("s2e1".into()), 0., 1), 0.));
        assert_eq!(db.unsent().unwrap().len(), 1);
        // The film went on while the server was told: what it was told is no longer the last word.
        db.sent("s1e2", "a").unwrap();
        assert_eq!(db.unsent().unwrap().len(), 1);
        db.watching("s1e2", true).unwrap();
        assert!(db.unsent().unwrap().is_empty());
        db.watching("s1e2", true).unwrap();
        db.watching("s1e2", false).unwrap();
        assert!(db.unsent().unwrap().is_empty(), "it was started again");
        db.watching("s1e2", false).unwrap();
        assert_eq!(db.unsent().unwrap().len(), 1);
        db.sent("s1e2", "b").unwrap();
        assert!(db.unsent().unwrap().is_empty());
        db.leave_at("s2e1", 30., 3000., "c").unwrap();
        assert_eq!((next(&db), db.place("s2e1").unwrap()), ((Some("s2e1".into()), 0., 1), 0.), "only looked at");
        db.leave_at("s2e1", 3000., 3000., "c").unwrap();
        assert_eq!(next(&db), (None, 0., 0));
        // By hand: what was marked is not what comes next.
        db.mark_episodes(&["s1e1".into(), "s1e2".into(), "s2e1".into()], false, "d").unwrap();
        db.leave_at("s1e1", 1500., 3000., "e").unwrap();
        db.mark_episodes(&["s1e2".into()], true, "f").unwrap();
        db.mark_episodes(&["s1e1".into()], true, "f").unwrap();
        assert_eq!(next(&db), (Some("s2e1".into()), 0., 1));
        db.dismiss("s").unwrap();
        assert_eq!(next(&db).2, 0);
    }
}
