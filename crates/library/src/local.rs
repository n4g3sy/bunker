//! The video files of this PC in the database, next to the titles of the server. Whoever scans the folders says what
//! each file is; here the same film gets the same key wherever it is.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use rusqlite::{Transaction, params};

use crate::Kind;
use crate::db::{Db, Result};
use crate::text::fold;

const PC: &str = "pc";

/// A video file, and what it is.
#[derive(Clone, Debug)]
pub struct Local {
    pub path: PathBuf,
    pub size: u64,
    /// Its disk is not plugged in.
    pub absent: bool,
    pub kind: Kind,
    pub title: String,
    pub year: u32,
    pub tmdb: Option<u64>,
    pub imdb: Option<String>,
    pub minutes: f32,
    pub by: String,
    pub overview: String,
    /// `file:` and a path, or an address.
    pub poster: Option<String>,
    pub backdrop: Option<String>,
    /// RFC 3339, UTC.
    pub added: String,
    pub episode: Option<LocalEpisode>,
}

#[derive(Clone, Debug)]
pub struct LocalEpisode {
    pub season: u32,
    pub number: u32,
    pub title: String,
    pub overview: String,
    pub still: Option<String>,
}

/// The titles of the server, by what a file can say of itself.
struct Known {
    keys: HashSet<String>,
    names: HashMap<(u8, String, u32), String>,
}

impl Known {
    fn read(tx: &Transaction) -> rusqlite::Result<Self> {
        let mut known = Self { keys: HashSet::new(), names: HashMap::new() };
        let mut all = tx.prepare("SELECT key, kind, title, year FROM copy WHERE source = 'silo'")?;
        let mut rows = all.query([])?;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            known.keys.insert(key.clone());
            known.names.insert((row.get(1)?, fold(&row.get::<_, String>(2)?), row.get(3)?), key);
        }
        Ok(known)
    }

    fn key(&self, file: &Local) -> String {
        if file.kind == Kind::Video {
            return format!("file:{}", file.path.display());
        }
        let what = if file.kind == Kind::Series { "tv" } else { "movie" };
        let ids = [file.tmdb.map(|id| format!("tmdb:{what}:{id}")), file.imdb.as_ref().map(|id| format!("imdb:{id}"))];
        if let Some(known) = ids.iter().flatten().find(|id| self.keys.contains(*id)) {
            return known.clone();
        }
        let name = fold(&file.title);
        if let Some(known) = self.names.get(&(file.kind as u8, name.clone(), file.year)).filter(|_| file.year > 0) {
            return known.clone();
        }
        ids.into_iter().flatten().next().unwrap_or_else(|| format!("pc:{what}:{name}:{}", file.year))
    }
}

/// What a file was before it was read again: its title, and the episode of it.
fn before(tx: &Transaction) -> rusqlite::Result<HashMap<String, (String, Option<String>)>> {
    let mut all = tx.prepare("SELECT path, title, episode FROM local")?;
    all.query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?.collect()
}

/// Gives the place left in a film or an episode to its new identifier. The last one written wins. False when it is
/// not the one of `from`.
fn carry(tx: &Transaction, from: &str, to: &str) -> rusqlite::Result<bool> {
    tx.execute(
        "DELETE FROM progress WHERE id = ?2 AND updated <= (SELECT updated FROM progress WHERE id = ?1)",
        [from, to],
    )?;
    let moved = tx.execute("UPDATE OR IGNORE progress SET id = ?2 WHERE id = ?1", [from, to])? > 0;
    tx.execute("DELETE FROM progress WHERE id = ?1", [from])?;
    Ok(moved)
}

/// The same for what to go on with. `ours` when the place of `from` is the one that stays.
fn carry_on(tx: &Transaction, from: &str, to: &str, ours: bool) -> rusqlite::Result<()> {
    if ours {
        let known = "DELETE FROM resume WHERE title = ?2 AND EXISTS (SELECT 1 FROM resume WHERE title = ?1)";
        tx.execute(known, [from, to])?;
    }
    let free = "UPDATE resume SET title = ?2 WHERE title = ?1 AND NOT EXISTS (SELECT 1 FROM resume WHERE title = ?2)";
    tx.execute(free, [from, to])?;
    tx.execute("DELETE FROM resume WHERE title = ?1", [from])?;
    Ok(())
}

/// What is on the server and here is played as the one of the server: what was left in the file goes there.
pub(crate) fn settle(tx: &Transaction) -> Result<()> {
    let pairs = |sql: &str| -> rusqlite::Result<Vec<(String, String)>> {
        tx.prepare(sql)?.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
    };
    let episodes = pairs(
        "SELECT e.id, min(s.id) FROM episode e
         JOIN copy c ON c.source = 'silo' AND c.key = e.series
         JOIN episode s ON s.source = 'silo' AND s.series = c.id AND s.season = e.season AND s.number = e.number
         WHERE e.source = 'pc' AND (e.id IN (SELECT id FROM progress) OR e.id IN (SELECT episode FROM resume))
         GROUP BY e.id",
    )?;
    for (from, to) in episodes {
        carry(tx, &from, &to)?;
        tx.execute("UPDATE resume SET episode = ?2 WHERE episode = ?1", [&from, &to])?;
    }
    // A series goes on with an episode: it follows once the server is known to have that one.
    let titles = pairs(
        "SELECT c.id, min(s.id) FROM copy c JOIN copy s ON s.source = 'silo' AND s.key = c.key
         WHERE c.source = 'pc' AND c.id != s.id
           AND (c.id IN (SELECT id FROM progress)
                OR c.id IN (SELECT title FROM resume WHERE episode IS NULL
                            OR episode IN (SELECT id FROM episode WHERE source = 'silo')))
         GROUP BY c.id",
    )?;
    for (from, to) in titles {
        let ours = carry(tx, &from, &to)?;
        carry_on(tx, &from, &to, ours)?;
    }
    Ok(())
}

/// A file that is now known as something else keeps what the user said of it. `moves` are pairs of identifiers.
fn follow(tx: &Transaction, titles: &HashSet<Move>, episodes: &HashSet<Move>) -> Result<()> {
    // A title that still has a file keeps its own.
    let mut gone = tx.prepare("SELECT NOT EXISTS (SELECT 1 FROM local WHERE title = ?1 OR episode = ?1)")?;
    let mut gone = |id: &str| gone.query_row([id], |row| row.get::<_, bool>(0));
    for (from, to) in episodes {
        if gone(from)? {
            carry(tx, from, to)?;
            tx.execute(
                "UPDATE resume SET (episode, season, number) =
                   (SELECT id, season, number FROM episode WHERE source = 'pc' AND id = ?2)
                 WHERE episode = ?1",
                [from, to],
            )?;
        }
    }
    for (from, to) in titles {
        if gone(from)? {
            tx.execute(
                "UPDATE copy SET wanted = max(copy.wanted, o.wanted), liked = max(copy.liked, o.liked),
                                 seen = max(copy.seen, o.seen), rated = max(copy.rated, o.rated)
                 FROM copy o WHERE copy.source = 'pc' AND copy.id = ?2 AND o.source = 'pc' AND o.id = ?1",
                [from, to],
            )?;
            let ours = carry(tx, from, to)?;
            carry_on(tx, from, to, ours)?;
        }
    }
    Ok(())
}

/// From an identifier to another one.
type Move = (String, String);

impl Db {
    pub fn has_local(&self) -> Result<bool> {
        Ok(self.sql().query_row("SELECT EXISTS (SELECT 1 FROM local)", [], |row| row.get(0))?)
    }

    /// Replaces what is known of the files of this PC. What the user said of a title stays.
    pub fn put_local(&self, files: &[Local]) -> Result<()> {
        // The largest file of a title is the one that plays, and those on a disk that is not there come last.
        let mut files: Vec<&Local> = files.iter().filter(|f| f.path.to_str().is_some()).collect();
        files.sort_by_key(|f| (f.absent, std::cmp::Reverse(f.size)));
        self.write(|tx| {
            let known = Known::read(tx)?;
            let before = before(tx)?;
            let (mut titles, mut episodes) = (HashSet::new(), HashSet::new());
            tx.execute("UPDATE copy SET round = 0 WHERE source = ?1", [PC])?;
            tx.execute("DELETE FROM episode WHERE source = ?1", [PC])?;
            tx.execute("DELETE FROM local", [])?;
            let mut copy = tx.prepare(
                "INSERT INTO copy (source, id, key, kind, title, made_by, year, minutes, overview, added, poster, backdrop,
                                   path, round)
                 VALUES (?1, ?2, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 1)
                 ON CONFLICT DO UPDATE SET kind = excluded.kind, title = excluded.title, made_by = excluded.made_by,
                   year = excluded.year, minutes = excluded.minutes, overview = excluded.overview,
                   added = excluded.added, poster = excluded.poster, backdrop = excluded.backdrop,
                   path = excluded.path, round = 1",
            )?;
            let mut episode = tx.prepare(
                "INSERT OR IGNORE INTO episode (source, id, series, season, number, title, overview, minutes, still, path)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            let mut local = tx.prepare("INSERT OR REPLACE INTO local VALUES (?1, ?2, ?3)")?;
            let mut done = HashSet::new();
            for file in files {
                let key = known.key(file);
                let whole = file.path.to_str();
                let path = whole.filter(|_| !file.absent);
                let of_series = file.kind == Kind::Series;
                if done.insert(key.clone()) {
                    copy.execute(params![
                        PC,
                        key,
                        file.kind as u8,
                        file.title,
                        file.by,
                        file.year,
                        file.minutes,
                        file.overview,
                        file.added,
                        file.poster,
                        file.backdrop,
                        path.filter(|_| !of_series),
                    ])?;
                }
                let part = file.episode.as_ref().filter(|_| of_series);
                let id = part.map(|e| format!("{key}:s{}e{}", e.season, e.number));
                if let (Some(e), Some(id)) = (part, &id) {
                    episode.execute(params![
                        PC,
                        id,
                        key,
                        e.season,
                        e.number,
                        e.title,
                        e.overview,
                        file.minutes,
                        e.still,
                        path
                    ])?;
                }
                local.execute(params![whole, key, id])?;
                match (whole.and_then(|path| before.get(path)), id) {
                    (Some((title, None)), None) if *title != key => _ = titles.insert((title.clone(), key)),
                    (Some((title, Some(old))), Some(id)) if *old != id => {
                        episodes.insert((old.clone(), id));
                        if *title != key {
                            titles.insert((title.clone(), key));
                        }
                    }
                    _ => {}
                }
            }
            follow(tx, &titles, &episodes)?;
            tx.execute("DELETE FROM copy WHERE source = ?1 AND round = 0", [PC])?;
            settle(tx)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Mark;
    use silo::types::CatalogItem;

    fn file(path: &str, kind: Kind, title: &str, year: u32) -> Local {
        Local {
            path: path.into(),
            size: 1,
            absent: false,
            kind,
            title: title.into(),
            year,
            tmdb: None,
            imdb: None,
            minutes: 90.,
            by: String::new(),
            overview: String::new(),
            poster: None,
            backdrop: None,
            added: "2026-01-01T00:00:00Z".into(),
            episode: None,
        }
    }

    fn part(path: &str, title: &str, season: u32, number: u32) -> Local {
        let episode = LocalEpisode { season, number, title: String::new(), overview: String::new(), still: None };
        Local { episode: Some(episode), ..file(path, Kind::Series, title, 2020) }
    }

    fn card(id: &str, kind: &str, title: &str, year: u32) -> CatalogItem {
        let year = Some(year);
        CatalogItem { content_id: id.into(), r#type: kind.into(), title: title.into(), year, ..Default::default() }
    }

    #[test]
    fn what_only_the_pc_has_keeps_its_marks() {
        let db = Db::in_memory().unwrap();
        db.put_cards(&[card("s1", "series", "Vagues", 2020)], 1).unwrap();
        let episodes: Vec<silo::types::Episode> = serde_json::from_value(serde_json::json!([
            {"content_id": "e1", "season_number": 1, "episode_number": 1, "title": "Un", "runtime": 40}
        ]))
        .unwrap();
        db.put_seasons("s1", &[], &episodes).unwrap();
        db.put_local(&[part("/v/Vagues/1x02.mkv", "Vagues", 1, 2)]).unwrap();
        let sheet = |db: &Db| {
            let library = db.read().unwrap();
            db.sheet(&library.titles[library.on_silo("s1").unwrap()]).unwrap().episodes
        };
        let ids: Vec<String> = sheet(&db).into_iter().map(|e| e.id).collect();
        assert_eq!((ids.len(), db.on_server(&ids).unwrap()), (2, vec!["e1".to_owned()]));
        db.mark_episodes(&ids, true, "2026-12-30T12:00:00Z").unwrap();
        assert!(db.unsent().unwrap().is_empty(), "the server was told of its own, and does not know the other");
        db.put_progress(&[]).unwrap();
        let seen: Vec<bool> = sheet(&db).iter().map(|e| e.seen).collect();
        assert_eq!(seen, [false, true], "the server forgot its own, the file stays seen");
    }

    #[test]
    fn a_file_joins_the_title_of_the_server() {
        let db = Db::in_memory().unwrap();
        db.put_cards(&[card("m1", "movie", "Le Fil", 2009), card("s1", "series", "Vagues", 2020)], 1).unwrap();
        let episodes: Vec<silo::types::Episode> = serde_json::from_value(serde_json::json!([
            {"content_id": "e1", "season_number": 1, "episode_number": 1, "title": "Un", "runtime": 40}
        ]))
        .unwrap();
        db.put_seasons("s1", &[], &episodes).unwrap();
        let large = Local { size: 9, ..file("/v/le fil 4k.mkv", Kind::Film, "Le fil", 2009) };
        let files = [
            file("/v/le fil.mkv", Kind::Film, "Le fil", 2009),
            large,
            part("/v/Vagues/1x01.mkv", "Vagues", 1, 1),
            part("/v/Vagues/1x02.mkv", "Vagues", 1, 2),
            file("/v/VID_1.mp4", Kind::Video, "VID_1.mp4", 0),
        ];
        db.put_local(&files).unwrap();
        let library = db.read().unwrap();
        assert_eq!(library.titles.len(), 3);
        let film = &library.titles[library.on_silo("m1").unwrap()];
        assert_eq!(film.file.as_deref(), Some(std::path::Path::new("/v/le fil 4k.mkv")));
        assert!(film.here);
        // Both files lead to it.
        assert_eq!(library.paths[std::path::Path::new("/v/le fil.mkv")], film.id);
        // The first episode is played as the one of the server, the second one only exists here.
        let series = library.titles[library.on_silo("s1").unwrap()].clone();
        assert!(series.here && series.file.is_none());
        assert_eq!(library.files["e1"], std::path::Path::new("/v/Vagues/1x01.mkv"));
        let sheet = db.sheet(&series).unwrap();
        assert_eq!(sheet.episodes.iter().map(|e| (e.season, e.number)).collect::<Vec<_>>(), [(1, 1), (1, 2)]);
        assert_eq!(library.files[&sheet.episodes[1].id], std::path::Path::new("/v/Vagues/1x02.mkv"));
        // What nobody knows is in no wall.
        assert_eq!(library.wall(crate::Section::Films, "", &Default::default(), Default::default()).len(), 1);
    }

    #[test]
    fn a_file_with_another_name_keeps_what_was_said_of_it() {
        let db = Db::in_memory().unwrap();
        let guess = file("/v/a.mkv", Kind::Film, "A", 2001);
        let show = [part("/v/s1.mkv", "Vague", 1, 1), part("/v/s2.mkv", "Vague", 1, 2)];
        db.put_local(&[vec![guess.clone()], show.to_vec()].concat()).unwrap();
        db.mark("pc:movie:a:2001", Mark::Liked, true).unwrap();
        db.rate("pc:movie:a:2001", 8).unwrap();
        db.leave_at("pc:movie:a:2001", 600., 5400., "2026-01-02T00:00:00Z").unwrap();
        db.leave_at("pc:tv:vague:2020:s1e2", 300., 2400., "2026-01-03T00:00:00Z").unwrap();
        // The server says what they are.
        let film = Local { tmdb: Some(603), title: "Le Fil".into(), ..guess };
        let show = show.map(|e| Local { tmdb: Some(7), title: "Vagues".into(), ..e });
        let files = [vec![film], show.to_vec()].concat();
        db.put_local(&files).unwrap();
        assert_eq!(db.place("tmdb:movie:603").unwrap(), 600.);
        assert_eq!(db.place("tmdb:tv:7:s1e2").unwrap(), 300.);
        let library = db.read().unwrap();
        let film = &library.titles[library.find("tmdb:movie:603").unwrap()];
        assert!(film.liked && film.rated == 8 && film.progress > 0.1);
        let series = &library.titles[library.find("tmdb:tv:7").unwrap()];
        assert_eq!(series.next.as_ref().map(|n| n.id.as_str()), Some("tmdb:tv:7:s1e2"));
        assert_eq!(library.resume.len(), 2);

        // The server gets the film, then the series: they play as its own.
        let mut cards = [card("m1", "movie", "Le Fil", 2001), card("s1", "series", "Vagues", 2020)];
        cards[0].tmdb_id = Some("603".into());
        cards[1].tmdb_id = Some("7".into());
        db.put_cards(&cards, 1).unwrap();
        db.put_local(&files).unwrap();
        assert_eq!(db.place("m1").unwrap(), 600.);
        assert_eq!(db.place("tmdb:tv:7:s1e2").unwrap(), 300., "the episodes of the server are not known yet");
        let episodes: Vec<silo::types::Episode> = serde_json::from_value(serde_json::json!([
            {"content_id": "e2", "season_number": 1, "episode_number": 2, "title": "Deux", "runtime": 40}
        ]))
        .unwrap();
        db.put_seasons("s1", &[], &episodes).unwrap();
        assert_eq!(db.place("e2").unwrap(), 300.);
        let library = db.read().unwrap();
        assert_eq!((library.titles.len(), library.resume.len()), (2, 2));
        let series = &library.titles[library.on_silo("s1").unwrap()];
        assert_eq!(series.next.as_ref().map(|n| n.id.as_str()), Some("e2"));
        // The server learns it, and what was said of the file can be taken back.
        assert_eq!(db.unsent().unwrap().len(), 2);
        db.mark("m1", Mark::Liked, false).unwrap();
        db.rate("m1", 6).unwrap();
        let library = db.read().unwrap();
        let film = &library.titles[library.on_silo("m1").unwrap()];
        assert!(!film.liked && film.rated == 6);
    }

    #[test]
    fn what_the_user_said_of_a_file_stays() {
        let db = Db::in_memory().unwrap();
        let mut files = vec![file("/v/a.mkv", Kind::Film, "A", 2001), file("/v/b.mkv", Kind::Film, "B", 2002)];
        db.put_local(&files).unwrap();
        db.mark("pc:movie:a:2001", Mark::Liked, true).unwrap();
        db.leave_at("pc:movie:a:2001", 600., 5400., "2026-01-02T00:00:00Z").unwrap();
        // The server lists what it knows: the place in this file is not its business.
        db.put_resume(&[]).unwrap();
        assert!(db.unsent().unwrap().is_empty());
        files.pop();
        files[0].absent = true;
        db.put_local(&files).unwrap();
        let library = db.read().unwrap();
        assert_eq!(library.titles.len(), 1);
        let film = &library.titles[0];
        assert!(film.liked && film.progress > 0.1 && film.file.is_none() && !film.here);
        assert_eq!(library.resume, [0]);
    }
}
