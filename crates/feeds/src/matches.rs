//! The local copy of matches, the leagues and teams to choose from, and the ones the user follows.
//! It is a database of its own: unlike the one of playlists, it holds nothing secret.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use jiff::civil::Date;
use jiff::tz::Offset;
use jiff::{SignedDuration, Timestamp, ToSpan};
use reqwest::Client;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};
use sport::Fixture;
use tv::guide::Window;

use crate::espn::{self, BOARDS, Board, CATALOGUES, Day};
use crate::refresh::blocking;
use crate::store::{json, list};
use crate::{Error, Result};

const STEPS: [&str; 1] = [include_str!("matches.sql")];
/// Matches stay this long after they end.
const KEPT: SignedDuration = SignedDuration::from_hours(24 * 30);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct League {
    pub id: String,
    /// "soccer", "cricket": see [`Board::sport`].
    pub sport: String,
    pub name: String,
    /// "NBA", and what guides call it.
    pub names: Vec<String>,
    pub logo: Option<String>,
    pub logo_dark: Option<String>,
    pub(crate) path: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Team {
    pub id: String,
    pub name: String,
    pub aliases: Vec<String>,
    pub nicknames: Vec<String>,
    pub code: Option<String>,
    /// Six hexadecimal digits.
    pub color: Option<String>,
    pub logo: Option<String>,
    pub logo_dark: Option<String>,
}

impl Team {
    pub(crate) fn names(&self) -> sport::Team {
        sport::Team {
            name: self.name.clone(),
            aliases: self.aliases.clone(),
            nicknames: self.nicknames.clone(),
            code: self.code.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Planned,
    Live,
    Over,
    /// Postponed or cancelled.
    Off,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    /// What [`sport::Index`] looks for.
    pub fixture: Fixture,
    pub league: League,
    pub home: Team,
    pub away: Team,
    /// False when only the day is known: the hour in `fixture.start` means nothing.
    pub timed: bool,
    /// "Round of 64".
    pub stage: Option<String>,
    pub state: State,
    /// "FT", "67'", "Postponed".
    pub detail: Option<String>,
    pub home_score: Option<String>,
    pub away_score: Option<String>,
}

/// What can be followed, by its `id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Favourite {
    League(String),
    Team(String),
}

/// What is followed, and whether each is switched on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Followed {
    pub leagues: Vec<(League, bool)>,
    pub teams: Vec<(Team, bool)>,
}

/// What is followed, as a backup keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub leagues: Vec<(League, bool)>,
    pub teams: Vec<KeptTeam>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeptTeam {
    pub team: Team,
    /// The ones it plays in: its matches are looked for there.
    pub leagues: Vec<League>,
    pub on: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    All,
    /// Of a league or a team that is followed and switched on.
    Followed,
    /// Of a team that is followed and switched on.
    Teams,
}

/// What a refresh did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Asked {
    pub answered: usize,
    pub failed: usize,
}

/// One connection. Open another on the same file to read while this one writes.
pub struct Matches(Connection);

impl Matches {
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
        sql.busy_timeout(Duration::from_secs(30))?;
        sql.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")?;
        let tx = sql.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: u32 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version as usize > STEPS.len() {
            return Err(Error::TooNew);
        }
        for step in &STEPS[version as usize..] {
            tx.execute_batch(step)?;
        }
        // It is opened again and again: what is up to date is not written to.
        if (version as usize) < STEPS.len() {
            tx.pragma_update(None, "user_version", STEPS.len() as u32)?;
        }
        tx.commit()?;
        Ok(Self(sql))
    }

    // ---- what the source says ------------------------------------------------------------

    /// Puts what a board says about a day in the place of what it said before.
    pub fn put_day(&mut self, board: &Board, day: Date, said: &Day, now: Timestamp) -> Result<()> {
        let tx = self.0.transaction()?;
        let day = day.to_string();
        tx.execute("DELETE FROM match WHERE board = ?1 AND day = ?2", params![board.key(), day])?;
        tx.execute("DELETE FROM match WHERE stop < ?1", [(now - KEPT).as_second()])?;
        for league in &said.leagues {
            put_league(&tx, league)?;
        }
        for m in &said.matches {
            put_team(&tx, &m.home, &m.league)?;
            put_team(&tx, &m.away, &m.league)?;
            tx.prepare_cached(
                "INSERT OR REPLACE INTO match
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            )?
            .execute(params![
                m.fixture.id,
                m.fixture.espn.and_then(|n| i64::try_from(n).ok()),
                board.key(),
                day,
                m.league.id,
                m.home.id,
                m.away.id,
                m.fixture.start.as_second(),
                (m.fixture.start + m.fixture.length).as_second(),
                m.timed,
                m.stage,
                m.state as u8,
                m.detail,
                m.home_score,
                m.away_score,
            ])?;
        }
        note(&tx, &about(board, &day), now, true)?;
        tx.commit()?;
        Ok(())
    }

    /// Keeps the coming matches of a league, months ahead. What a board says about a day stays that board's.
    fn put_ahead(&mut self, league: &League, coming: &[Match], now: Timestamp) -> Result<()> {
        let tx = self.0.transaction()?;
        let key = ahead(league);
        tx.execute("DELETE FROM match WHERE board = ?1", [&key])?;
        for m in coming {
            put_league(&tx, &m.league)?;
            put_team(&tx, &m.home, &m.league)?;
            put_team(&tx, &m.away, &m.league)?;
            tx.prepare_cached(
                "INSERT INTO match VALUES (?1, ?2, ?3, '', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, NULL)
                 ON CONFLICT DO UPDATE SET start = excluded.start, stop = excluded.stop, timed = excluded.timed,
                   state = excluded.state, detail = excluded.detail",
            )?
            .execute(params![
                m.fixture.id,
                m.fixture.espn.and_then(|n| i64::try_from(n).ok()),
                key,
                m.league.id,
                m.home.id,
                m.away.id,
                m.fixture.start.as_second(),
                (m.fixture.start + m.fixture.length).as_second(),
                m.timed,
                m.stage,
                m.state as u8,
                m.detail,
            ])?;
        }
        note(&tx, &key, now, true)?;
        tx.commit()?;
        Ok(())
    }

    pub fn put_leagues(&mut self, leagues: &[League]) -> Result<()> {
        let tx = self.0.transaction()?;
        for league in leagues {
            put_league(&tx, league)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// `league` must be known already.
    pub fn put_teams(&mut self, league: &League, teams: &[Team]) -> Result<()> {
        let tx = self.0.transaction()?;
        for team in teams {
            put_team(&tx, team, league)?;
        }
        tx.commit()?;
        Ok(())
    }

    // ---- what there is -------------------------------------------------------------------

    pub fn leagues(&self) -> Result<Vec<League>> {
        let sql = format!("SELECT {LEAGUE} FROM league l ORDER BY l.sport, l.name");
        let mut all = self.0.prepare_cached(&sql)?;
        let rows = all.query_map([], |row| league(row, 0))?;
        rows.collect::<rusqlite::Result<_>>().map_err(Error::from)
    }

    /// The teams of a league, as far as they are known: see [`refresh_teams`].
    pub fn teams(&self, league: &str) -> Result<Vec<Team>> {
        let sql = format!(
            "SELECT {TEAM} FROM team t JOIN member ON member.team = t.id WHERE member.league = ?1 ORDER BY t.name"
        );
        let mut all = self.0.prepare_cached(&sql)?;
        let rows = all.query_map([league], |row| team(row, 0))?;
        rows.collect::<rusqlite::Result<_>>().map_err(Error::from)
    }

    /// The matches that are on at some moment of `window`, in the order they start.
    pub fn between(&self, window: Window, which: Which) -> Result<Vec<Match>> {
        let followed = match which {
            Which::All => "",
            Which::Followed => {
                "AND EXISTS (SELECT 1 FROM followed f WHERE f.active AND f.id IN (m.league, m.home, m.away))"
            }
            Which::Teams => {
                "AND EXISTS (SELECT 1 FROM followed f WHERE f.active AND f.team AND f.id IN (m.home, m.away))"
            }
        };
        let sql = format!("{} WHERE m.start < ?2 AND m.stop > ?1 {followed} ORDER BY m.start, l.name, h.name", games());
        let mut all = self.0.prepare_cached(&sql)?;
        let rows = all.query_map(params![window.from.as_second(), window.to.as_second()], game)?;
        rows.collect::<rusqlite::Result<_>>().map_err(Error::from)
    }

    /// The next matches after `now` of every league and team that is switched on: at most `each` of one.
    pub fn next(&self, now: Timestamp, each: usize) -> Result<Vec<Match>> {
        let sql = format!(
            "{} WHERE m.start > ?1 AND m.state = 0 AND ?2 IN (m.league, m.home, m.away)
             ORDER BY m.start, l.name, h.name LIMIT ?3",
            games()
        );
        let mut some = self.0.prepare_cached(&sql)?;
        let mut all: Vec<Match> = Vec::new();
        for (Favourite::League(id) | Favourite::Team(id), on) in self.favourites()? {
            if on {
                for found in some.query_map(params![now.as_second(), id, each as i64], game)? {
                    all.push(found?);
                }
            }
        }
        all.sort_by(|a, b| (a.fixture.start, &a.fixture.id).cmp(&(b.fixture.start, &b.fixture.id)));
        all.dedup_by(|a, b| a.fixture.id == b.fixture.id);
        Ok(all)
    }

    /// The sports of the teams that are switched on.
    pub fn sports(&self) -> Result<Vec<String>> {
        let mut all = self.0.prepare_cached(
            "SELECT DISTINCT t.sport FROM followed f JOIN team t ON t.id = f.id WHERE f.active AND f.team ORDER BY 1",
        )?;
        let rows = all.query_map([], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<_>>().map_err(Error::from)
    }

    /// The leagues that are switched on, and those where a team that is switched on plays.
    pub fn leagues_ahead(&self) -> Result<Vec<League>> {
        let sql = format!(
            "SELECT {LEAGUE} FROM league l WHERE EXISTS (SELECT 1 FROM followed f WHERE f.active AND f.id = l.id)
             OR EXISTS (SELECT 1 FROM followed f JOIN member ON member.team = f.id
                        WHERE f.active AND member.league = l.id)"
        );
        let mut all = self.0.prepare_cached(&sql)?;
        let rows = all.query_map([], |row| league(row, 0))?;
        rows.collect::<rusqlite::Result<_>>().map_err(Error::from)
    }

    /// Every team that is known, with the leagues it plays in.
    pub fn everyone(&self) -> Result<Vec<(Team, Vec<String>)>> {
        let sql =
            format!("SELECT {TEAM}, member.league FROM team t JOIN member ON member.team = t.id ORDER BY t.name, t.id");
        let mut some = self.0.prepare_cached(&sql)?;
        let mut all: Vec<(Team, Vec<String>)> = Vec::new();
        for row in some.query_map([], |row| Ok((team(row, 0)?, row.get(8)?)))? {
            let (team, league) = row?;
            match all.last_mut().filter(|(last, _)| last.id == team.id) {
                Some((_, leagues)) => leagues.push(league),
                None => all.push((team, vec![league])),
            }
        }
        Ok(all)
    }

    // ---- favourites ----------------------------------------------------------------------

    /// Follows a league or a team, or switches one that is followed on or off.
    pub fn follow(&self, what: &Favourite, active: bool) -> Result<()> {
        let (id, team) = match what {
            Favourite::League(id) => (id, false),
            Favourite::Team(id) => (id, true),
        };
        self.0.execute(
            "INSERT INTO followed VALUES (?1, ?2, ?3) ON CONFLICT DO UPDATE SET active = excluded.active",
            params![id, team, active],
        )?;
        Ok(())
    }

    pub fn unfollow(&self, what: &Favourite) -> Result<()> {
        let (Favourite::League(id) | Favourite::Team(id)) = what;
        self.0.execute("DELETE FROM followed WHERE id = ?1", [id])?;
        Ok(())
    }

    /// What is followed, and whether it is switched on.
    pub fn favourites(&self) -> Result<Vec<(Favourite, bool)>> {
        let mut all = self.0.prepare_cached("SELECT id, team, active FROM followed ORDER BY team, id")?;
        let rows = all.query_map([], |row| {
            let id = row.get(0)?;
            Ok((if row.get(1)? { Favourite::Team(id) } else { Favourite::League(id) }, row.get(2)?))
        })?;
        rows.collect::<rusqlite::Result<_>>().map_err(Error::from)
    }

    /// The same with their names and logos, switched on or not.
    pub fn followed(&self) -> Result<Followed> {
        let sql = format!("SELECT {LEAGUE}, f.active FROM followed f JOIN league l ON l.id = f.id ORDER BY l.name");
        let mut all = self.0.prepare_cached(&sql)?;
        let leagues = all.query_map([], |row| Ok((league(row, 0)?, row.get(7)?)))?.collect::<rusqlite::Result<_>>()?;
        let sql = format!("SELECT {TEAM}, f.active FROM followed f JOIN team t ON t.id = f.id ORDER BY t.name");
        let mut all = self.0.prepare_cached(&sql)?;
        let teams = all.query_map([], |row| Ok((team(row, 0)?, row.get(8)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(Followed { leagues, teams })
    }

    /// The same with what a new database needs to show it, for a backup.
    pub fn keep(&self) -> Result<Kept> {
        let Followed { leagues, teams } = self.followed()?;
        let known: HashMap<String, League> = self.leagues()?.into_iter().map(|l| (l.id.clone(), l)).collect();
        let mut plays: HashMap<String, Vec<String>> =
            self.everyone()?.into_iter().map(|(team, leagues)| (team.id, leagues)).collect();
        let teams = teams.into_iter().map(|(team, on)| {
            let leagues = plays.remove(&team.id).unwrap_or_default();
            KeptTeam { leagues: leagues.iter().filter_map(|id| known.get(id).cloned()).collect(), team, on }
        });
        Ok(Kept { teams: teams.collect(), leagues })
    }

    /// Follows what a backup kept, and nothing else.
    pub fn replace(&mut self, kept: &Kept) -> Result<()> {
        let tx = self.0.transaction()?;
        tx.execute("DELETE FROM followed", [])?;
        let follow = |id: &str, team: bool, on: bool| {
            tx.execute("INSERT OR REPLACE INTO followed VALUES (?1, ?2, ?3)", params![id, team, on])
        };
        for (league, on) in &kept.leagues {
            put_league(&tx, league)?;
            follow(&league.id, false, *on)?;
        }
        for KeptTeam { team, leagues, on } in &kept.teams {
            for league in leagues {
                put_league(&tx, league)?;
                put_team(&tx, team, league)?;
            }
            follow(&team.id, true, *on)?;
        }
        tx.commit()?;
        Ok(())
    }

    // ---- when to ask ---------------------------------------------------------------------

    /// Whether it is time to ask a board about a day again. The source is not a public service, so
    /// only what can have changed is asked.
    fn due(&self, board: &Board, day: Date, now: Timestamp) -> Result<bool> {
        let key = about(board, &day.to_string());
        let (Some(begins), Some(ends)) = (instant(day, -4), day.tomorrow().ok().and_then(|d| instant(d, -5))) else {
            return Ok(false);
        };
        let hour = SignedDuration::from_hours(1);
        // The board of a day that ended keeps moving while its last matches are played.
        if self.answered(&key)?.is_some_and(|at| at > ends + hour * 12) {
            return Ok(false);
        }
        let live: Option<i64> = self.0.query_row(
            "SELECT min(stop - start) FROM match
             WHERE board = ?1 AND day = ?2 AND state IN (0, 1) AND start <= ?3 AND stop + 7200 > ?3",
            params![board.key(), day.to_string(), now.as_second()],
            |row| row.get(0),
        )?;
        let every = match live {
            Some(length) if length <= 24 * 3600 => SignedDuration::from_mins(1),
            // Played over days: nobody watches it by the minute.
            Some(_) => SignedDuration::from_mins(15),
            None if now > begins - hour * 24 && now < ends + hour * 24 => SignedDuration::from_mins(30),
            None => hour * 12,
        };
        self.waited(&key, every, now)
    }

    fn answered(&self, what: &str) -> Result<Option<Timestamp>> {
        let at: Option<Option<i64>> =
            self.0.query_row("SELECT answered FROM asked WHERE what = ?1", [what], |row| row.get(0)).optional()?;
        Ok(at.flatten().and_then(|s| Timestamp::from_second(s).ok()))
    }

    /// Whether `every` has passed since the last answer, and five minutes since a failure.
    fn waited(&self, what: &str, every: SignedDuration, now: Timestamp) -> Result<bool> {
        let row: Option<(Option<i64>, i64)> = self
            .0
            .query_row("SELECT answered, tried FROM asked WHERE what = ?1", [what], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        let Some((answered, tried)) = row else { return Ok(true) };
        let since = |at: i64| now.as_second() - at;
        // A clock that was set back must not stop everything.
        let passed = |at: i64, wait: i64| since(at) >= wait || since(at) < 0;
        let failed = answered.is_none_or(|a| tried > a);
        Ok(answered.is_none_or(|a| passed(a, every.as_secs())) && (!failed || passed(tried, 300)))
    }

    fn note(&self, what: &str, now: Timestamp, answered: bool) -> Result<()> {
        note(&self.0, what, now, answered)
    }
}

/// Asks for the matches of `window` that can have changed, of the given sports: see
/// [`Board::sport`]. A board that fails keeps its last answer. Fails when there is no network.
pub async fn refresh_matches(
    client: &Client,
    store: &Path,
    sports: &[&str],
    window: Window,
    now: Timestamp,
) -> Result<Asked> {
    let boards: Vec<&'static Board> = BOARDS.iter().filter(|b| sports.contains(&b.sport())).collect();
    let days = days(window);
    let path = store.to_owned();
    let due = blocking(move || {
        let store = Matches::open(&path)?;
        let mut due = Vec::new();
        for day in days {
            for board in &boards {
                if store.due(board, day, now)? {
                    due.push((*board, day));
                }
            }
        }
        Ok(due)
    })
    .await?;
    let mut asked = Asked::default();
    // One after the other, on one connection: gentle, and fast enough.
    for (board, day) in due {
        let said = espn::day(client, board, day).await;
        let path = store.to_owned();
        let offline = matches!(said, Err(Error::Offline));
        let good = blocking(move || match said {
            Ok(said) => Matches::open(&path)?.put_day(board, day, &said, now).map(|()| true),
            Err(Error::Offline) => Ok(false),
            Err(error) => {
                log::warn!("no matches from {} on {day}: {error}", board.key());
                Matches::open(&path)?.note(&about(board, &day.to_string()), now, false).map(|()| false)
            }
        })
        .await?;
        if offline {
            return Err(Error::Offline);
        }
        *(if good { &mut asked.answered } else { &mut asked.failed }) += 1;
    }
    Ok(asked)
}

/// Months to look into for the next match of a league: a season can be that far.
const AHEAD: i32 = 5;

/// Brings the coming matches of what is followed, twice a day.
pub async fn refresh_ahead(client: &Client, store: &Path, now: Timestamp) -> Result<Asked> {
    let path = store.to_owned();
    let leagues = blocking(move || {
        let store = Matches::open(&path)?;
        let mut due = Vec::new();
        for league in store.leagues_ahead()? {
            if store.waited(&ahead(&league), SignedDuration::from_hours(12), now)? {
                due.push(league);
            }
        }
        Ok(due)
    })
    .await?;
    let mut asked = Asked::default();
    for league in leagues {
        let said = coming(client, &league, now).await;
        if matches!(said, Err(Error::Offline)) {
            return Err(Error::Offline);
        }
        *(if said.is_ok() { &mut asked.answered } else { &mut asked.failed }) += 1;
        let path = store.to_owned();
        blocking(move || {
            let mut store = Matches::open(&path)?;
            match said {
                Ok(coming) => store.put_ahead(&league, &coming, now),
                Err(error) => {
                    log::warn!("no coming matches of {}: {error}", league.name);
                    store.note(&ahead(&league), now, false)
                }
            }
        })
        .await?;
    }
    Ok(asked)
}

/// This month and the next one, then on until there is a round or two: a season is often announced by a
/// few friendlies, long before its first match.
async fn coming(client: &Client, league: &League, now: Timestamp) -> Result<Vec<Match>> {
    let first = Offset::constant(-5).to_datetime(now).date().first_of_month();
    let mut coming = Vec::new();
    for k in 0..AHEAD {
        if k > 1 && coming.len() >= 16 {
            break;
        }
        let Ok(month) = first.checked_add(k.months()) else { break };
        let said = espn::month(client, league, month).await?;
        coming.extend(said.matches.into_iter().filter(|m| m.fixture.start > now));
    }
    Ok(coming)
}

/// Fills the list of leagues to choose from, once a week. The leagues of today's matches are in it
/// without this.
pub async fn refresh_leagues(client: &Client, store: &Path, now: Timestamp) -> Result<()> {
    for sport in CATALOGUES {
        ask_weekly(store, format!("leagues:{sport}"), now, espn::leagues(client, sport, now), |store, leagues| {
            store.put_leagues(&leagues)
        })
        .await?;
    }
    Ok(())
}

/// Fills the list of teams of a league, once a week.
pub async fn refresh_teams(client: &Client, store: &Path, league: &League, now: Timestamp) -> Result<()> {
    let of = league.clone();
    ask_weekly(store, format!("squad:{}", league.id), now, espn::teams(client, league), move |store, teams| {
        store.put_teams(&of, &teams)
    })
    .await
}

async fn ask_weekly<T: Send + 'static>(
    store: &Path,
    what: String,
    now: Timestamp,
    ask: impl Future<Output = Result<T>>,
    keep: impl FnOnce(&mut Matches, T) -> Result<()> + Send + 'static,
) -> Result<()> {
    let (path, key) = (store.to_owned(), what.clone());
    let week = SignedDuration::from_hours(24 * 7);
    if !blocking(move || Matches::open(&path)?.waited(&key, week, now)).await? {
        return Ok(());
    }
    let said = ask.await;
    let path = store.to_owned();
    blocking(move || {
        let mut store = Matches::open(&path)?;
        match said {
            Ok(said) => keep(&mut store, said).and_then(|()| store.note(&what, now, true)),
            Err(error) => {
                if !matches!(error, Error::Offline) {
                    store.note(&what, now, false)?;
                }
                Err(error)
            }
        }
    })
    .await
}

fn ahead(league: &League) -> String {
    format!("ahead:{}", league.id)
}

fn about(board: &Board, day: &str) -> String {
    format!("{}:{day}", board.key())
}

/// Midnight, `hours` from UTC.
fn instant(day: Date, hours: i8) -> Option<Timestamp> {
    Offset::constant(hours).to_timestamp(day.at(0, 0, 0, 0)).ok()
}

/// The days of New York that `window` touches, in winter or in summer time.
fn days(window: Window) -> Vec<Date> {
    let first = Offset::constant(-5).to_datetime(window.from).date();
    let last = Offset::constant(-4).to_datetime(window.to).date();
    first.series(1.day()).take_while(|d| *d <= last).collect()
}

fn note(sql: &Connection, what: &str, now: Timestamp, answered: bool) -> Result<()> {
    sql.execute(
        "INSERT INTO asked VALUES (?1, ?2, ?3)
         ON CONFLICT DO UPDATE SET answered = coalesce(excluded.answered, answered), tried = excluded.tried",
        params![what, answered.then(|| now.as_second()), now.as_second()],
    )?;
    Ok(())
}

/// A board of all football knows only the name of a league: it must not erase the rest.
fn put_league(tx: &Transaction, league: &League) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO league VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT DO UPDATE SET
           name = CASE WHEN excluded.path IS NULL AND path IS NOT NULL THEN name ELSE excluded.name END,
           names = CASE excluded.names WHEN '[]' THEN names ELSE excluded.names END,
           logo = coalesce(excluded.logo, logo), logo_dark = coalesce(excluded.logo_dark, logo_dark),
           path = coalesce(excluded.path, path)",
    )?
    .execute(params![
        league.id,
        league.sport,
        league.name,
        json(&league.names)?,
        league.logo,
        league.logo_dark,
        league.path
    ])?;
    Ok(())
}

/// Lists of teams know more names than boards do, so names are only added.
fn put_team(tx: &Transaction, team: &Team, league: &League) -> Result<()> {
    let known: Option<(Vec<String>, Vec<String>)> = tx
        .prepare_cached("SELECT aliases, nicknames FROM team WHERE id = ?1")?
        .query_row([&team.id], |row| Ok((list(row, 0)?, list(row, 1)?)))
        .optional()?;
    let (mut aliases, mut nicknames) = known.unwrap_or_default();
    for (all, new) in [(&mut aliases, &team.aliases), (&mut nicknames, &team.nicknames)] {
        for name in new {
            if !all.contains(name) {
                all.push(name.clone());
            }
        }
    }
    tx.prepare_cached(
        "INSERT INTO team VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) ON CONFLICT DO UPDATE SET
           name = excluded.name, aliases = excluded.aliases, nicknames = excluded.nicknames,
           code = coalesce(excluded.code, code), color = coalesce(excluded.color, color),
           logo = coalesce(excluded.logo, logo), logo_dark = coalesce(excluded.logo_dark, logo_dark)",
    )?
    .execute(params![
        team.id,
        league.sport,
        team.name,
        json(&aliases)?,
        json(&nicknames)?,
        team.code,
        team.color,
        team.logo,
        team.logo_dark
    ])?;
    tx.prepare_cached("INSERT OR IGNORE INTO member VALUES (?1, ?2)")?.execute(params![league.id, team.id])?;
    Ok(())
}

const LEAGUE: &str = "l.id, l.sport, l.name, l.names, l.logo, l.logo_dark, l.path";
const TEAM: &str = "t.id, t.name, t.aliases, t.nicknames, t.code, t.color, t.logo, t.logo_dark";

/// The columns that [`game`] reads.
fn games() -> String {
    let (home, away) = (TEAM.replace("t.", "h."), TEAM.replace("t.", "a."));
    format!(
        "SELECT {LEAGUE}, {home}, {away}, m.id, m.espn, m.start, m.stop, m.timed, m.stage, m.state, m.detail,
                m.home_score, m.away_score
         FROM match m JOIN league l ON l.id = m.league JOIN team h ON h.id = m.home JOIN team a ON a.id = m.away"
    )
}

fn league(row: &Row, at: usize) -> rusqlite::Result<League> {
    Ok(League {
        id: row.get(at)?,
        sport: row.get(at + 1)?,
        name: row.get(at + 2)?,
        names: list(row, at + 3)?,
        logo: row.get(at + 4)?,
        logo_dark: row.get(at + 5)?,
        path: row.get(at + 6)?,
    })
}

fn team(row: &Row, at: usize) -> rusqlite::Result<Team> {
    Ok(Team {
        id: row.get(at)?,
        name: row.get(at + 1)?,
        aliases: list(row, at + 2)?,
        nicknames: list(row, at + 3)?,
        code: row.get(at + 4)?,
        color: row.get(at + 5)?,
        logo: row.get(at + 6)?,
        logo_dark: row.get(at + 7)?,
    })
}

fn game(row: &Row) -> rusqlite::Result<Match> {
    let (league, home, away) = (league(row, 0)?, team(row, 7)?, team(row, 15)?);
    let start: i64 = row.get(25)?;
    let stop: i64 = row.get(26)?;
    let time = Timestamp::from_second(start)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(25, rusqlite::types::Type::Integer, e.into()))?;
    Ok(Match {
        fixture: Fixture {
            id: row.get(23)?,
            espn: row.get::<_, Option<i64>>(24)?.and_then(|n| u64::try_from(n).ok()),
            league: std::iter::once(&league.name).chain(&league.names).cloned().collect(),
            home: home.names(),
            away: away.names(),
            start: time,
            length: SignedDuration::from_secs(stop - start),
        },
        timed: row.get(27)?,
        stage: row.get(28)?,
        state: match row.get::<_, u8>(29)? {
            0 => State::Planned,
            1 => State::Live,
            2 => State::Over,
            _ => State::Off,
        },
        detail: row.get(30)?,
        home_score: row.get(31)?,
        away_score: row.get(32)?,
        league,
        home,
        away,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn cricket() -> &'static Board {
        BOARDS.iter().find(|b| b.sport() == "cricket").unwrap()
    }

    fn day() -> Date {
        "2026-12-21".parse().unwrap()
    }

    fn side(id: &str, name: &str) -> Team {
        Team { id: id.into(), name: name.into(), ..Default::default() }
    }

    fn game(number: u64, league: &str, start: &str, state: State) -> Match {
        let league = League { id: league.into(), sport: "cricket".into(), name: league.into(), ..Default::default() };
        let (home, away) = (side(&format!("h{number}"), "Home"), side(&format!("a{number}"), "Away"));
        Match {
            fixture: Fixture {
                id: format!("espn:{number}"),
                espn: Some(number),
                league: vec![league.name.clone()],
                home: home.names(),
                away: away.names(),
                start: at(start),
                length: SignedDuration::from_hours(4),
            },
            timed: true,
            stage: Some("Final".into()),
            state,
            detail: None,
            home_score: Some("1".into()),
            away_score: None,
            league,
            home,
            away,
        }
    }

    fn said(matches: Vec<Match>) -> Day {
        Day { leagues: matches.iter().map(|m| m.league.clone()).collect(), matches }
    }

    fn all(store: &Matches, which: Which) -> Vec<Match> {
        let window = Window { from: at("2026-12-21T00:00:00Z"), to: at("2026-12-22T00:00:00Z") };
        store.between(window, which).unwrap()
    }

    const NOW: &str = "2026-12-21T06:00:00Z";

    #[test]
    fn matches_come_back_as_they_went_and_the_last_answer_wins() {
        let mut store = Matches::in_memory().unwrap();
        let one = game(1, "BBL", "2026-12-21T08:15:00Z", State::Planned);
        let two = game(2, "Shield", "2026-12-20T22:00:00Z", State::Live);
        store.put_day(cricket(), day(), &said(vec![one.clone(), two.clone()]), at(NOW)).unwrap();
        assert_eq!(all(&store, Which::All), [two.clone(), one]);
        store.put_day(cricket(), day(), &said(vec![two.clone()]), at(NOW)).unwrap();
        assert_eq!(all(&store, Which::All), [two], "a match that moved away is gone");
    }

    #[test]
    fn favourites_filter_while_they_are_on() {
        let mut store = Matches::in_memory().unwrap();
        let games = vec![
            game(1, "BBL", "2026-12-21T08:15:00Z", State::Planned),
            game(2, "Shield", "2026-12-21T09:00:00Z", State::Planned),
            game(3, "Cup", "2026-12-21T10:00:00Z", State::Planned),
        ];
        store.put_day(cricket(), day(), &said(games), at(NOW)).unwrap();
        let found = |store: &Matches| all(store, Which::Followed).iter().map(|m| m.fixture.espn).collect::<Vec<_>>();
        assert!(found(&store).is_empty());
        let (league, team) = (Favourite::League("BBL".into()), Favourite::Team("a3".into()));
        store.follow(&league, true).unwrap();
        store.follow(&team, true).unwrap();
        assert_eq!(found(&store), [Some(1), Some(3)]);
        assert_eq!(all(&store, Which::Teams).iter().map(|m| m.fixture.espn).collect::<Vec<_>>(), [Some(3)]);
        assert_eq!(store.sports().unwrap(), ["cricket"]);
        store.follow(&league, false).unwrap();
        assert_eq!(found(&store), [Some(3)]);
        assert_eq!(store.favourites().unwrap(), [(league.clone(), false), (team.clone(), true)]);
        let named = store.followed().unwrap();
        assert_eq!((named.leagues[0].0.name.as_str(), named.leagues[0].1), ("BBL", false));
        assert_eq!((named.teams[0].0.name.as_str(), named.teams[0].1), ("Away", true));
        store.unfollow(&league).unwrap();
        assert_eq!(store.favourites().unwrap().len(), 1);
        store.follow(&team, false).unwrap();
        assert!(all(&store, Which::Teams).is_empty() && store.sports().unwrap().is_empty());
    }

    #[test]
    fn what_is_followed_comes_back_from_a_backup() {
        let mut old = Matches::in_memory().unwrap();
        let league = League { id: "l".into(), sport: "soccer".into(), name: "League".into(), ..League::default() };
        old.put_leagues(std::slice::from_ref(&league)).unwrap();
        old.put_teams(&league, &[side("a", "Ants"), side("b", "Bees")]).unwrap();
        old.follow(&Favourite::League("l".into()), false).unwrap();
        old.follow(&Favourite::Team("b".into()), true).unwrap();
        let kept: Kept = serde_json::from_str(&serde_json::to_string(&old.keep().unwrap()).unwrap()).unwrap();
        let mut new = Matches::in_memory().unwrap();
        new.follow(&Favourite::Team("z".into()), true).unwrap();
        new.replace(&kept).unwrap();
        assert_eq!(new.favourites().unwrap(), old.favourites().unwrap());
        assert_eq!(new.followed().unwrap(), old.followed().unwrap(), "with the names, before anything was asked");
        assert_eq!(new.leagues_ahead().unwrap(), [league]);
    }

    #[test]
    fn only_what_can_have_changed_is_asked_again() {
        let mut store = Matches::in_memory().unwrap();
        let due = |store: &Matches, now: &str| store.due(cricket(), day(), at(now)).unwrap();
        assert!(due(&store, NOW));
        let planned = said(vec![game(1, "BBL", "2026-12-21T08:15:00Z", State::Planned)]);
        store.put_day(cricket(), day(), &planned, at(NOW)).unwrap();
        assert!(!due(&store, "2026-12-21T06:20:00Z"));
        assert!(due(&store, "2026-12-21T06:30:00Z"));
        store.put_day(cricket(), day(), &planned, at("2026-12-21T08:14:00Z")).unwrap();
        assert!(due(&store, "2026-12-21T08:16:00Z"), "it may have begun");
        store.note(&about(cricket(), "2026-12-21"), at("2026-12-21T08:16:00Z"), false).unwrap();
        assert!(!due(&store, "2026-12-21T08:20:00Z"), "it just failed");
        assert!(due(&store, "2026-12-21T08:21:00Z"));
        store.put_day(cricket(), day(), &planned, at("2026-12-23T00:00:00Z")).unwrap();
        assert!(!due(&store, "2027-01-20T00:00:00Z"), "a day that is over does not change");
    }

    #[test]
    fn the_next_matches_of_what_is_followed() {
        let mut store = Matches::in_memory().unwrap();
        let today = game(1, "BBL", "2026-12-21T08:15:00Z", State::Planned);
        store.put_day(cricket(), day(), &said(vec![today.clone()]), at(NOW)).unwrap();
        let mut moved = today.clone();
        moved.fixture.start = at("2026-12-21T09:00:00Z");
        let far = game(2, "BBL", "2027-03-04T08:15:00Z", State::Planned);
        let later = game(3, "BBL", "2027-03-05T08:15:00Z", State::Planned);
        store.put_ahead(&today.league, &[moved.clone(), far, later], at(NOW)).unwrap();
        assert!(store.next(at(NOW), 2).unwrap().is_empty());
        store.follow(&Favourite::League("BBL".into()), true).unwrap();
        store.follow(&Favourite::Team("h1".into()), true).unwrap();
        let next = store.next(at(NOW), 2).unwrap();
        assert_eq!(next.iter().map(|m| m.fixture.espn).collect::<Vec<_>>(), [Some(1), Some(2)]);
        assert_eq!(next[0].fixture.start, moved.fixture.start);
        assert_eq!(store.leagues_ahead().unwrap().len(), 1);
        // The board still owns its day.
        store.put_ahead(&today.league, &[], at(NOW)).unwrap();
        assert_eq!(all(&store, Which::All).len(), 1);
        let (team, leagues) = &store.everyone().unwrap()[0];
        assert_eq!((team.name.as_str(), leagues.len()), ("Away", 1));
    }

    #[test]
    fn a_board_does_not_erase_what_a_list_knew() {
        let mut store = Matches::in_memory().unwrap();
        let mut known = game(1, "BBL", "2026-12-21T08:15:00Z", State::Planned);
        known.league.path = Some("cricket/8044".into());
        known.league.names = vec!["Big Bash".into()];
        known.home.nicknames = vec!["Sixers".into()];
        known.home.logo = Some("https://i.example/1.png".into());
        store.put_leagues(std::slice::from_ref(&known.league)).unwrap();
        store.put_teams(&known.league, std::slice::from_ref(&known.home)).unwrap();
        let bare = game(1, "BBL", "2026-12-21T08:15:00Z", State::Planned);
        store.put_day(cricket(), day(), &said(vec![bare]), at(NOW)).unwrap();
        let found = &all(&store, Which::All)[0];
        assert_eq!((&found.league, &found.home), (&known.league, &known.home));
        assert_eq!(found.fixture.home.nicknames, ["Sixers"]);
        assert_eq!(store.teams("BBL").unwrap().len(), 2);
    }

    #[test]
    fn an_evening_in_sydney_is_two_days_in_new_york() {
        let window = Window { from: at("2026-12-21T01:00:00Z"), to: at("2026-12-21T13:00:00Z") };
        assert_eq!(days(window).iter().map(ToString::to_string).collect::<Vec<_>>(), ["2026-12-20", "2026-12-21"]);
    }
}
