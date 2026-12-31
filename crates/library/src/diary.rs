//! What comes out, and what was watched: both by date.

use std::collections::HashMap;

use jiff::civil::Date;
use jiff::{Span, Timestamp};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use silo::types::{CalendarEvent, HistoryCard};

use crate::db::{Db, FINISHED, Result, SILO, art, share};
use crate::model::Art;
use crate::sync::CALENDAR;

/// The calendar is read by four weeks: the server refuses more than 30 days.
pub const PERIOD: i64 = 28;
/// Periods further than this from today are read again rather than kept.
const KEPT_WEEKS: i64 = 26;
const PERIODS: &str = "calendar:";
const HISTORY: &str = "history";

/// The last day of the period that starts on `start`.
pub fn last_day(start: Date) -> Date {
    start.saturating_add(Span::new().days(PERIOD - 1))
}

/// A film or an episode, the last time it was watched.
#[derive(Clone, Debug, PartialEq)]
pub struct Watched {
    /// Of the film or of the episode.
    pub id: String,
    /// Key of its title.
    pub title: String,
    pub at: Timestamp,
    /// None for a film, and for an episode that is not known yet.
    pub episode: Option<Episode>,
    /// Where it was left, from 0 to 1. 0 when it was seen to its end.
    pub progress: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Episode {
    pub season: u32,
    pub number: u32,
    pub name: String,
    pub image: Option<Art>,
}

/// What the server says of a title in its history. It names the last play of each and no other: the episodes before
/// it are told by the progress.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Play {
    title: String,
    /// The episode, for a series.
    item: String,
    at: Timestamp,
}

impl Db {
    /// What comes out in the four weeks from `start`. None when nobody read them yet.
    pub fn period(&self, start: Date) -> Result<Option<Vec<CalendarEvent>>> {
        if let Some(known) = self.note(&format!("{PERIODS}{start}"))? {
            return Ok(Some(known));
        }
        // The home page has read a part of it.
        let days = start.to_string()..=last_day(start).to_string();
        let mut soon: Vec<CalendarEvent> = self.note(CALENDAR)?.unwrap_or_default();
        soon.retain(|event| days.contains(&event.local_air_date));
        Ok(Some(soon).filter(|soon| !soon.is_empty()))
    }

    pub(crate) fn put_period(&self, start: Date, today: Date, events: &[CalendarEvent]) -> Result<()> {
        self.set_note(&format!("{PERIODS}{start}"), &events)?;
        let far = Span::new().weeks(KEPT_WEEKS);
        let (first, last) = (today.saturating_sub(far), today.saturating_add(far));
        // As they are written, dates sort as text.
        self.sql().execute(
            "DELETE FROM note WHERE name GLOB ?1 || '[0-9]*' AND name NOT BETWEEN ?1 || ?2 AND ?1 || ?3 AND name != ?1 || ?4",
            params![PERIODS, first.to_string(), last.to_string(), start.to_string()],
        )?;
        Ok(())
    }

    /// Keeps a page of the history. `first` for the one that starts now, `last` when nothing comes after it.
    pub(crate) fn put_history(&self, page: &[HistoryCard], first: bool, last: bool) -> Result<()> {
        let new: Vec<Play> = page
            .iter()
            .filter_map(|card| {
                let at = card.watch.watched_at.parse().ok()?;
                Some(Play { title: card.card.content_id.clone(), item: card.watch.media_item_id.clone(), at })
            })
            .collect();
        let (newest, oldest) = (new.iter().map(|p| p.at).max(), new.iter().map(|p| p.at).min());
        let mut all: Vec<Play> = self.note(HISTORY)?.unwrap_or_default();
        all.retain(|old| {
            // Between two plays of the page and not in it: it was taken out of the history.
            let after = last || oldest.is_some_and(|oldest| old.at >= oldest);
            let before = first && (last || newest.is_some()) || newest.is_some_and(|newest| old.at <= newest);
            !(after && before) && new.iter().all(|p| p.title != old.title)
        });
        all.extend(new);
        self.set_note(HISTORY, &all)
    }

    /// Everything that was watched, last first. Each film and each episode is there once.
    pub fn watched(&self) -> Result<Vec<Watched>> {
        let plays: Vec<Play> = self.note(HISTORY)?.unwrap_or_default();
        let sql = self.sql();
        // On this PC an episode knows the key of its series, on the server its identifier.
        let known = "SELECT coalesce(s.key, e.series, c.key), e.season, e.number, e.title, e.still, c.kind
                     FROM (SELECT ?1 AS id) i
                     LEFT JOIN episode e ON e.id = i.id
                     LEFT JOIN copy s ON s.source = 'silo' AND e.source = 'silo' AND s.id = e.series
                     LEFT JOIN copy c ON c.id = i.id";
        let mut known = sql.prepare_cached(known)?;
        let mut find = |id: &str, at: Timestamp, progress: f32| -> Result<Option<Watched>> {
            let found = known.query_row([id], |row| {
                let episode = match (row.get(1)?, row.get(2)?) {
                    (Some(season), Some(number)) => Some(Episode {
                        season,
                        number,
                        name: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        image: art(row, 4)?,
                    }),
                    _ => None,
                };
                Ok((row.get::<_, Option<String>>(0)?, episode))
            })?;
            let (Some(title), episode) = found else { return Ok(None) };
            Ok(Some(Watched { id: id.to_owned(), title, at, episode, progress }))
        };
        let mut all: HashMap<String, Watched> = HashMap::new();
        let mut progress = sql.prepare_cached("SELECT id, position, duration, done, updated FROM progress")?;
        let mut rows = progress.query([])?;
        while let Some(row) = rows.next()? {
            let (id, updated): (String, String) = (row.get(0)?, row.get(4)?);
            let left = share(row.get(1)?, row.get(2)?);
            // A place that was taken back is not something that was watched.
            let (seen, Ok(at)) = (row.get::<_, bool>(3)?, updated.parse()) else { continue };
            if (seen || left > 0.)
                && let Some(watched) = find(&id, at, if left < FINISHED { left as f32 } else { 0. })?
            {
                all.insert(id, watched);
            }
        }
        for play in plays {
            if let Some(known) = all.get_mut(&play.item) {
                known.at = known.at.max(play.at);
            } else if let Some(watched) = match find(&play.item, play.at, 0.)? {
                None => find(&play.title, play.at, 0.)?.map(|w| Watched { id: play.item.clone(), ..w }),
                known => known,
            } {
                all.insert(play.item, watched);
            }
        }
        let mut all: Vec<Watched> = all.into_values().collect();
        // Marked all at once, the episodes of a series have one time: the last of them comes first.
        let place = |w: &Watched| w.episode.as_ref().map(|e| (e.season, e.number));
        all.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.title.cmp(&b.title)).then_with(|| place(b).cmp(&place(a))));
        Ok(all)
    }

    /// The series of the history whose episodes were never read, last watched first.
    pub(crate) fn unread_series(&self) -> Result<Vec<String>> {
        let mut plays: Vec<Play> = self.note(HISTORY)?.unwrap_or_default();
        plays.sort_by_key(|play| std::cmp::Reverse(play.at));
        let sql = self.sql();
        let mut read = sql.prepare_cached("SELECT EXISTS (SELECT 1 FROM episode WHERE source = ?1 AND series = ?2)")?;
        let mut found = Vec::new();
        for play in plays.into_iter().filter(|play| play.title != play.item) {
            if !read.query_row([SILO, &play.title], |row| row.get::<_, bool>(0))? {
                found.push(play.title);
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use silo::types::{CatalogItem, HistoryWatch};

    use super::*;

    fn card(id: &str, item: &str, at: &str) -> HistoryCard {
        let kind = if id == item { "movie" } else { "series" };
        HistoryCard {
            card: CatalogItem { content_id: id.into(), r#type: kind.into(), title: id.into(), ..Default::default() },
            watch: HistoryWatch {
                media_item_id: item.into(),
                watched_at: at.into(),
                duration_seconds: 100.,
                completed: true,
            },
        }
    }

    fn seen(db: &Db) -> Vec<String> {
        db.watched().unwrap().into_iter().map(|w| w.id).collect()
    }

    fn put(db: &Db, page: &[HistoryCard], first: bool, last: bool) {
        db.put_cards(&page.iter().map(|c| c.card.clone()).collect::<Vec<_>>(), 0).unwrap();
        db.put_history(page, first, last).unwrap();
    }

    #[test]
    fn a_page_of_history_replaces_what_it_covers() {
        let db = Db::in_memory().unwrap();
        let (a, b) = (card("a", "a", "2026-12-04T10:00:00Z"), card("b", "b", "2026-12-03T10:00:00Z"));
        let (c, d) = (card("c", "c", "2026-12-02T10:00:00Z"), card("d", "d", "2026-12-01T10:00:00Z"));
        put(&db, &[a.clone(), b, c.clone(), d.clone()], true, true);
        assert_eq!(seen(&db), ["a", "b", "c", "d"]);
        // `b` was taken out, `d` is on the next page.
        put(&db, &[a.clone(), c], true, false);
        assert_eq!(seen(&db), ["a", "c", "d"]);
        // A page that the server emptied says nothing, unless it is the last.
        put(&db, &[], false, false);
        assert_eq!(seen(&db), ["a", "c", "d"]);
        // Watched again, it is there once.
        put(&db, &[card("d", "d", "2026-12-05T10:00:00Z"), a], true, false);
        assert_eq!(seen(&db), ["d", "a", "c"]);
        put(&db, &[], true, true);
        assert!(seen(&db).is_empty());
    }

    #[test]
    fn the_later_of_the_history_and_of_the_progress_counts() {
        let db = Db::in_memory().unwrap();
        put(&db, &[card("s", "s:1:2", "2026-12-03T10:00:00Z"), card("f", "f", "2026-12-01T10:00:00Z")], true, true);
        // The episode is not known yet: its series is.
        let first = &db.watched().unwrap()[0];
        assert_eq!((first.title.as_str(), &first.episode), ("silo:s", &None));
        assert_eq!(db.unread_series().unwrap(), ["s"]);
        db.sql()
            .execute_batch(
                "INSERT INTO episode (source, id, series, season, number, title) VALUES
                 ('silo', 's:1:1', 's', 1, 1, 'Un'), ('silo', 's:1:2', 's', 1, 2, 'Deux'), ('silo', 's:1:3', 's', 1, 3, '');",
            )
            .unwrap();
        db.leave_at("f", 40., 100., "2026-12-04T10:00:00Z").unwrap();
        db.leave_at("s:1:1", 100., 100., "2026-12-02T10:00:00Z").unwrap();
        db.leave_at("s:1:3", 0., 100., "2026-12-05T10:00:00Z").unwrap();
        let all = db.watched().unwrap();
        let ids: Vec<_> = all.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(ids, ["f", "s:1:2", "s:1:1"], "what was not started was not watched");
        assert_eq!((all[0].progress, all[2].progress), (0.4, 0.));
        assert_eq!(all[1].episode.as_ref().unwrap().name, "Deux");
        assert!(db.unread_series().unwrap().is_empty());
    }

    #[test]
    fn far_periods_are_forgotten() {
        let db = Db::in_memory().unwrap();
        let day = |iso: &str| iso.parse::<Date>().unwrap();
        db.set_note(CALENDAR, &[event("2027-01-02"), event("2027-02-20")]).unwrap();
        let today = day("2026-12-29");
        // What the home page knows, while the rest is on its way.
        assert_eq!(db.period(day("2026-12-28")).unwrap().unwrap().len(), 1);
        assert!(db.period(day("2025-01-06")).unwrap().is_none());
        db.put_period(day("2026-12-28"), today, &[]).unwrap();
        db.put_period(day("2025-01-06"), today, &[]).unwrap();
        assert!(db.period(day("2025-01-06")).unwrap().is_some(), "the one that was just asked for stays");
        db.put_period(day("2027-01-25"), today, &[]).unwrap();
        assert!(db.period(day("2025-01-06")).unwrap().is_none());
        assert!(db.period(day("2026-12-28")).unwrap().unwrap().is_empty(), "read, and nothing comes out");
        assert!(db.note::<Vec<CalendarEvent>>(CALENDAR).unwrap().is_some());
    }

    fn event(day: &str) -> CalendarEvent {
        serde_json::from_value(serde_json::json!({
            "title": "x", "local_air_date": day, "content_id": "x", "type": "movie",
        }))
        .unwrap()
    }
}
