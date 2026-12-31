//! What the page of a title adds to its poster.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use silo::types::{FileVersion, ItemDetail, ItemVideoInfo, WatchTrickplay};

use crate::db::{Db, Result, SILO, art, begun, share};
use crate::model::{Art, Remote, Scene, Title};

/// Scenes shown at most, evenly spread over the film.
const SCENES: usize = 12;

#[derive(Clone, Debug, Default)]
pub struct Sheet {
    /// Key of the title.
    pub id: String,
    pub scenes: Vec<Scene>,
    pub cast: Vec<Member>,
    pub facts: Facts,
    pub seasons: Vec<Season>,
    pub episodes: Vec<Episode>,
    /// What sites say of it: their name, and what they give on their own scale.
    pub ratings: Vec<(String, String)>,
    pub tagline: String,
    /// The address of its trailer, on another site.
    pub trailer: Option<String>,
    /// Its identifiers on the sites that know it. Empty when the server has none.
    pub tmdb: String,
    pub imdb: String,
    pub credits: Vec<(Job, String)>,
    /// Titles of the library that resemble it, by their identifiers on the server.
    pub similar: Vec<String>,
    /// The server told what is in the title, once at least.
    pub read: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Direction,
    Writing,
    Music,
    Camera,
}

/// Somebody, in a title.
#[derive(Clone, Debug)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub role: String,
    pub photo: Option<Art>,
    /// Its identifiers on the sites that know it. Empty when the server has none.
    pub tmdb: String,
    pub imdb: String,
}

#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub file: Option<String>,
    /// `2160p`, `1080p`.
    pub resolution: String,
    pub hdr: bool,
    /// Language codes, as the file gives them.
    pub sound: Vec<String>,
    pub subtitles: Vec<String>,
    /// Gigabytes.
    pub size: f32,
    /// `2024-02-28`.
    pub released: String,
    pub original_title: String,
    /// Studios of a film, networks of a series.
    pub studios: Vec<String>,
    /// Codes of two letters, as a rule.
    pub countries: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Season {
    pub number: u32,
    pub state: SeasonState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeasonState {
    /// At least some of it is in the library.
    Here,
    Missing,
    Requested,
}

#[derive(Clone, Debug)]
pub struct Episode {
    pub id: String,
    pub season: u32,
    pub number: u32,
    pub name: String,
    pub image: Option<Art>,
    pub minutes: f32,
    pub progress: f32,
    pub seen: bool,
}

/// Somebody, and what the library has of them.
#[derive(Clone, Debug, Default)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub photo: Option<Art>,
    /// Keys.
    pub titles: Vec<String>,
}

/// Names of the notes about one title.
pub(crate) fn tiles_note(id: &str) -> String {
    format!("tiles:{id}")
}
pub(crate) fn similar_note(id: &str) -> String {
    format!("similar:{id}")
}
pub(crate) fn seasons_note(id: &str) -> String {
    format!("seasons:{id}")
}

/// The episodes of a series as one source has them.
const EPISODES: &str = "SELECT e.id, e.season, e.number, e.title, e.still, e.minutes, p.position, p.duration, p.done
                        FROM episode e LEFT JOIN progress p ON p.id = e.id
                        WHERE e.source = ?1 AND e.series = ?2 ORDER BY e.season, e.number";

fn episode(row: &rusqlite::Row) -> rusqlite::Result<Episode> {
    let (at, of) = (row.get::<_, Option<f64>>(6)?.unwrap_or(0.), row.get::<_, Option<f64>>(7)?.unwrap_or(0.));
    let at = if begun(at, of) { share(at, of) } else { 0. };
    Ok(Episode {
        id: row.get(0)?,
        season: row.get(1)?,
        number: row.get(2)?,
        name: row.get(3)?,
        image: art(row, 4)?,
        minutes: row.get(5)?,
        progress: at as f32,
        seen: row.get::<_, Option<bool>>(8)?.unwrap_or(false),
    })
}

impl Db {
    /// The page of a title, from what is known now.
    pub fn sheet(&self, title: &Title) -> Result<Sheet> {
        let mut sheet = Sheet { id: title.id.clone(), ..Default::default() };
        if let Some(id) = &title.silo {
            self.read_sheet(title, id, &mut sheet)?;
        }
        self.add_local(title, &mut sheet)?;
        Ok(sheet)
    }

    /// What the server says of it.
    fn read_sheet(&self, title: &Title, id: &str, sheet: &mut Sheet) -> Result<()> {
        let detail = {
            let sql = self.sql();
            let body: Option<Option<String>> = sql
                .query_row("SELECT detail FROM copy WHERE source = ?1 AND id = ?2", [SILO, id], |row| row.get(0))
                .optional()?;
            let mut cast = sql.prepare_cached(
                "SELECT p.id, p.name, c.role, p.photo FROM credit c JOIN person p ON p.id = c.person
                 WHERE c.source = ?1 AND c.title = ?2 ORDER BY c.place LIMIT 40",
            )?;
            let members = cast.query_map([SILO, id], |row| {
                Ok(Member {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    role: row.get(2)?,
                    photo: art(row, 3)?,
                    tmdb: String::new(),
                    imdb: String::new(),
                })
            })?;
            sheet.cast = members.collect::<rusqlite::Result<_>>()?;
            let mut episodes = sql.prepare_cached(EPISODES)?;
            let found = episodes.query_map([SILO, id], episode)?;
            sheet.episodes = found.collect::<rusqlite::Result<_>>()?;
            let mut seasons = sql.prepare_cached(
                "SELECT number FROM season WHERE source = ?1 AND series = ?2 ORDER BY number = 0, number",
            )?;
            let found =
                seasons.query_map([SILO, id], |row| Ok(Season { number: row.get(0)?, state: SeasonState::Here }))?;
            sheet.seasons = found.collect::<rusqlite::Result<_>>()?;
            body.flatten()
        };
        for (number, state) in self.note::<Vec<(u32, SeasonState)>>(&seasons_note(id))?.unwrap_or_default() {
            if number > 0 && !sheet.seasons.iter().any(|s| s.number == number) {
                sheet.seasons.push(Season { number, state });
            }
        }
        // The specials last, as the first thing to watch is the first season.
        sheet.seasons.sort_by_key(|s| (s.number == 0, s.number));
        if let Some(detail) = detail.as_deref().and_then(|text| serde_json::from_str::<ItemDetail>(text).ok()) {
            if let Some(file) = detail.versions.first() {
                sheet.scenes = chapters(file);
                sheet.facts = facts(file);
            }
            // The server gives no file for a series, whose episodes have theirs.
            sheet.read = !detail.versions.is_empty() || title.is_series();
            about(sheet, detail);
        }
        sheet.similar = self.note(&similar_note(id))?.unwrap_or_default();
        if sheet.scenes.is_empty()
            && let Some(tiles) = self.note::<WatchTrickplay>(&tiles_note(id))?
        {
            sheet.scenes = tiles_scenes(&tiles, title.minutes);
        }
        Ok(())
    }

    /// The episodes that only this PC has.
    fn add_local(&self, title: &Title, sheet: &mut Sheet) -> Result<()> {
        sheet.read |= title.silo.is_none();
        let sql = self.sql();
        let mut find = sql.prepare_cached(EPISODES)?;
        let found = find.query_map(["pc", &title.id], episode)?.collect::<rusqlite::Result<Vec<_>>>()?;
        for episode in found {
            match sheet.seasons.iter_mut().find(|s| s.number == episode.season) {
                Some(season) => season.state = SeasonState::Here,
                None => sheet.seasons.push(Season { number: episode.season, state: SeasonState::Here }),
            }
            if !sheet.episodes.iter().any(|e| (e.season, e.number) == (episode.season, episode.number)) {
                sheet.episodes.push(episode);
            }
        }
        sheet.episodes.sort_by_key(|e| (e.season, e.number));
        sheet.seasons.sort_by_key(|s| (s.number == 0, s.number));
        Ok(())
    }

    /// A season was asked for.
    pub fn ask(&self, series: &str, season: u32) -> Result<()> {
        let mut known = self.note::<Vec<(u32, SeasonState)>>(&seasons_note(series))?.unwrap_or_default();
        known.retain(|(number, _)| *number != season);
        known.push((season, SeasonState::Requested));
        self.set_note(&seasons_note(series), &known)
    }

    /// Somebody, and the titles of the library known to have them.
    pub fn person(&self, id: &str) -> Result<Option<Person>> {
        let sql = self.sql();
        let found = sql.query_row("SELECT name, photo FROM person WHERE id = ?1", [id], |row| {
            Ok(Person { id: id.to_owned(), name: row.get(0)?, photo: art(row, 1)?, titles: Vec::new() })
        });
        let Some(mut person) = found.optional()? else { return Ok(None) };
        let mut titles = sql.prepare_cached(
            "SELECT DISTINCT copy.key, copy.year FROM credit JOIN copy ON copy.source = credit.source AND copy.id = credit.title
             WHERE credit.person = ?1 ORDER BY copy.year DESC, copy.key",
        )?;
        person.titles = titles.query_map(params![id], |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(Some(person))
    }
}

/// The chapters that have an image. Thinned out when there are many.
fn chapters(file: &FileVersion) -> Vec<Scene> {
    if file.duration <= 0. {
        return Vec::new();
    }
    let all: Vec<Scene> = file
        .chapters
        .iter()
        .filter_map(|c| {
            let image = c.thumbnail_url.clone().filter(|url| !url.is_empty())?;
            Some(Scene { image: Art::Silo(Remote(image)), at: (c.start_seconds / file.duration) as f32 })
        })
        .collect();
    let step = all.len().div_ceil(SCENES).max(1);
    all.into_iter().step_by(step).collect()
}

/// Scenes cut out of the sheets the server made for seeking.
fn tiles_scenes(t: &WatchTrickplay, minutes: f32) -> Vec<Scene> {
    let per_sheet = t.tile_columns * t.tile_rows;
    if per_sheet == 0 || t.thumbnail_count == 0 || t.interval_ms == 0 {
        return Vec::new();
    }
    let length = (minutes * 60_000.).max((t.thumbnail_count * t.interval_ms) as f32);
    let count = SCENES.min(t.thumbnail_count as usize);
    (0..count)
        .filter_map(|i| {
            // Neither the first logo nor the last credits.
            let share = (i as f32 + 0.6) / (count as f32 + 1.2);
            let n = ((length * share) as u32 / t.interval_ms).min(t.thumbnail_count - 1);
            Some(Scene { image: tile(t, n)?, at: (n * t.interval_ms) as f32 / length })
        })
        .collect()
}

/// The image number `n` of the seeking sheets.
pub fn tile(t: &WatchTrickplay, n: u32) -> Option<Art> {
    let (sheet, n) = (n / (t.tile_columns * t.tile_rows).max(1), n % (t.tile_columns * t.tile_rows).max(1));
    let url = &t.sheets.iter().find(|s| s.index == sheet)?.url;
    let (w, h) = (t.thumbnail_width, t.thumbnail_height);
    let part = [n % t.tile_columns * w, n / t.tile_columns * h, w, h];
    Some(Art::Part(Remote(url.clone()), part))
}

/// What is said of the title itself, whatever its file.
fn about(sheet: &mut Sheet, detail: ItemDetail) {
    const JOBS: [(Job, &[&str]); 4] = [
        (Job::Direction, &["Director"]),
        (Job::Writing, &["Writer", "Screenplay", "Author"]),
        (Job::Music, &["Original Music Composer", "Composer", "Music"]),
        (Job::Camera, &["Director of Photography", "Cinematography"]),
    ];
    for (job, names) in JOBS {
        let mut who: Vec<&str> = Vec::new();
        for credit in detail.crew.iter().filter(|c| names.contains(&c.job.as_str())) {
            if !who.contains(&credit.name.as_str()) && who.len() < 3 {
                who.push(&credit.name);
            }
        }
        if !who.is_empty() {
            sheet.credits.push((job, who.join(", ")));
        }
    }
    for member in &mut sheet.cast {
        let known = detail.cast.iter().find(|c| c.person_id.as_ref() == Some(&member.id));
        member.tmdb = known.and_then(|c| c.tmdb_id.clone()).unwrap_or_default();
        member.imdb = known.and_then(|c| c.imdb_id.clone()).unwrap_or_default();
    }
    sheet.tmdb = detail.card.tmdb_id.clone().unwrap_or_default();
    sheet.imdb = detail.card.imdb_id.clone().unwrap_or_default();
    sheet.trailer = trailer(&detail.videos);
    sheet.ratings = detail.ratings.into_iter().map(|r| (r.name, r.display)).collect();
    sheet.tagline = detail.tagline.unwrap_or_default();
    let facts = &mut sheet.facts;
    facts.released = detail.release_date.or(detail.first_air_date).unwrap_or_default();
    facts.original_title = detail.original_title.filter(|t| *t != detail.card.title).unwrap_or_default();
    facts.studios = if detail.networks.is_empty() { detail.studios } else { detail.networks };
    facts.studios.truncate(2);
    facts.countries = detail.countries;
}

/// The address of the best trailer. What the server gives goes in an address: only plain keys are taken.
fn trailer(videos: &[ItemVideoInfo]) -> Option<String> {
    let known = |v: &&ItemVideoInfo| {
        let plain = v.site_key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        // Servers do not agree on the capitals.
        let site = ["youtube", "vimeo"].iter().any(|s| v.site.eq_ignore_ascii_case(s));
        plain && !v.site_key.is_empty() && site && v.kind.eq_ignore_ascii_case("trailer")
    };
    let best = videos.iter().filter(known).min_by_key(|v| !v.is_official)?;
    Some(match best.site.to_ascii_lowercase().as_str() {
        "vimeo" => format!("https://vimeo.com/{}", best.site_key),
        _ => format!("https://www.youtube.com/watch?v={}", best.site_key),
    })
}

fn facts(file: &FileVersion) -> Facts {
    let languages = |all: Vec<Option<String>>| {
        let mut found: Vec<String> = Vec::new();
        for language in all.into_iter().flatten().filter(|l| !l.is_empty() && l != "und") {
            if !found.contains(&language) {
                found.push(language);
            }
        }
        found
    };
    Facts {
        file: file.edition_raw.clone().filter(|e| !e.is_empty()),
        resolution: file.resolution.clone(),
        hdr: file.hdr,
        sound: languages(file.audio_tracks.iter().map(|t| t.language.clone()).collect()),
        subtitles: languages(file.subtitle_tracks.iter().map(|t| t.language.clone()).collect()),
        size: file.file_size as f32 / 1e9,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use silo::types::WatchTrickplaySheet;

    use super::*;

    #[test]
    fn scenes_are_cut_from_the_right_place() {
        let sheets = (0..3).map(|index| WatchTrickplaySheet { index, url: format!("/s{index}") }).collect();
        let t = WatchTrickplay {
            interval_ms: 10_000,
            sheets,
            thumbnail_count: 250,
            thumbnail_height: 170,
            thumbnail_width: 300,
            tile_columns: 10,
            tile_rows: 10,
        };
        assert_eq!(tile(&t, 123), Some(Art::Part(Remote("/s1".into()), [900, 340, 300, 170])));
        let scenes = tiles_scenes(&t, 40.);
        assert_eq!(scenes.len(), SCENES);
        assert!(scenes.is_sorted_by(|a, b| a.at < b.at) && scenes[0].at > 0.02 && scenes[11].at < 0.97);
    }
}
