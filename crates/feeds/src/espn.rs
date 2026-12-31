//! Matches from ESPN's scoreboard. It is not a public service: ask rarely, keep the answers, and
//! keep it replaceable. See `docs/match-data.md`.

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;
use sport::Fixture;
use url::Url;

use crate::matches::{League, Match, State, Team};
use crate::xtream::ask;
use crate::{Error, Result};

const HOST: &str = "https://site.api.espn.com/apis/site/v2/";

/// What can be asked in one request, by its path at ESPN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Board {
    path: &'static str,
    /// Without it, college boards only give the best teams.
    group: Option<&'static str>,
    /// What guides call it, when ESPN's name is not enough.
    also: &'static [&'static str],
    hours: i64,
}

impl Board {
    /// "soccer", "cricket".
    pub fn sport(&self) -> &'static str {
        self.path.split_once('/').map_or(self.path, |(sport, _)| sport)
    }

    pub(crate) fn key(&self) -> &'static str {
        self.path
    }
}

/// What a board said about a day.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Day {
    pub leagues: Vec<League>,
    pub matches: Vec<Match>,
}

const fn board(path: &'static str, also: &'static [&'static str], hours: i64) -> Board {
    Board { path, group: None, also, hours }
}

/// Whole sports where ESPN allows it, so that any league can be followed.
pub const BOARDS: &[Board] = &[
    board("soccer/all/scoreboard", &[], 2),
    board("cricket/scorepanel", &[], 8),
    board("rugby/scorepanel", &["Rugby", "Rugby Union"], 2),
    board("rugby-league/3/scoreboard", &["NRL", "Rugby League"], 2),
    board("australian-football/afl/scoreboard", &["AFL"], 3),
    board("football/nfl/scoreboard", &["NFL Football"], 4),
    Board {
        group: Some("80"),
        ..board("football/college-football/scoreboard", &["College Football", "NCAAF", "CFB"], 4)
    },
    board("basketball/nba/scoreboard", &["NBA Basketball"], 3),
    board("basketball/wnba/scoreboard", &["WNBA Basketball"], 3),
    board("basketball/nbl/scoreboard", &[], 3),
    Board {
        group: Some("50"),
        ..board("basketball/mens-college-basketball/scoreboard", &["College Basketball", "NCAAB", "NCAA Basketball"], 3)
    },
    Board {
        group: Some("50"),
        ..board(
            "basketball/womens-college-basketball/scoreboard",
            &["College Basketball", "NCAAW", "NCAA Basketball"],
            3,
        )
    },
    board("hockey/nhl/scoreboard", &["NHL Hockey"], 3),
    board("baseball/mlb/scoreboard", &["MLB Baseball"], 4),
];

/// Sports with many leagues, and a list of them.
pub const CATALOGUES: &[&str] = &["soccer", "rugby", "cricket"];

/// The matches of a day, as ESPN counts days: in New York.
pub async fn day(client: &Client, board: &Board, day: Date) -> Result<Day> {
    let mut url = page(&["sports", board.path])?;
    url.query_pairs_mut().append_pair("dates", &day.strftime("%Y%m%d").to_string()).append_pair("limit", "1000");
    if let Some(group) = board.group {
        url.query_pairs_mut().append_pair("groups", group);
    }
    Ok(ask::<Answer>(client, url).await?.day(board))
}

/// The matches of a league during the month of `day`.
pub async fn month(client: &Client, league: &League, day: Date) -> Result<Day> {
    // Cricket gives no path, but has one: `cricket/8044`.
    let cricket = || league.id.strip_prefix("s:200~l:").map(|number| format!("cricket/{number}"));
    let Some(path) = league.path.clone().or_else(cricket) else { return Ok(Day::default()) };
    let sport = path.split_once('/').map_or(path.as_str(), |(sport, _)| sport);
    let own = |b: &&Board| b.path.strip_prefix(&path).is_some_and(|rest| rest.starts_with('/'));
    let board = BOARDS.iter().find(own).or_else(|| BOARDS.iter().find(|b| b.sport() == sport));
    let Some(board) = board else { return Ok(Day::default()) };
    let mut url = page(&["sports", &path, "scoreboard"])?;
    url.query_pairs_mut().append_pair("dates", &day.strftime("%Y%m").to_string()).append_pair("limit", "1000");
    if let Some(group) = board.group {
        url.query_pairs_mut().append_pair("groups", group);
    }
    Ok(ask::<Answer>(client, url).await?.day(board))
}

/// The leagues of one of [`CATALOGUES`], without the seasons that were over before `now`.
pub async fn leagues(client: &Client, sport: &str, now: Timestamp) -> Result<Vec<League>> {
    let mut url = page(&["leagues/dropdown"])?;
    url.query_pairs_mut().append_pair("sport", sport).append_pair("limit", "1000");
    Ok(ask::<Catalogue>(client, url).await?.leagues(sport, now))
}

/// The teams of a league. Not every league has a list: then its teams come with its matches.
pub async fn teams(client: &Client, league: &League) -> Result<Vec<Team>> {
    let Some(path) = &league.path else { return Ok(Vec::new()) };
    let mut url = page(&["sports", path, "teams"])?;
    url.query_pairs_mut().append_pair("limit", "1000");
    Ok(ask::<Teams>(client, url).await?.teams(&league.sport))
}

fn page(parts: &[&str]) -> Result<Url> {
    Url::parse(HOST).and_then(|u| u.join(&parts.join("/"))).map_err(|_| Error::BadAddress)
}

/// One league at the top, or several under `scores`.
#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    scores: Vec<Answer>,
    #[serde(default)]
    leagues: Vec<LeagueSaid>,
    #[serde(default)]
    events: Vec<Value>,
}

#[derive(Deserialize)]
struct Catalogue {
    leagues: Vec<LeagueSaid>,
}

#[derive(Deserialize)]
struct Teams {
    sports: Vec<TeamsOfSport>,
}

#[derive(Deserialize)]
struct TeamsOfSport {
    leagues: Vec<TeamsOfLeague>,
}

#[derive(Deserialize)]
struct TeamsOfLeague {
    #[serde(default)]
    teams: Vec<TeamsEntry>,
}

#[derive(Deserialize)]
struct TeamsEntry {
    team: TeamSaid,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LeagueSaid {
    id: String,
    /// `s:600~l:700`.
    uid: String,
    name: String,
    abbreviation: String,
    slug: String,
    logos: Vec<Logo>,
    season: Season,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Season {
    end_date: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Logo {
    href: String,
    rel: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Event {
    id: String,
    /// `s:600~l:700~e:401878739`.
    uid: String,
    status: Option<Status>,
    competitions: Vec<Game>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Game {
    date: String,
    time_valid: Option<bool>,
    /// The league, on the board of all football: "Coupe de France, Round of 64".
    alt_game_note: Option<String>,
    class: Option<Class>,
    status: Option<Status>,
    competitors: Vec<Competitor>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Class {
    event_type: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Status {
    r#type: StatusType,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct StatusType {
    name: String,
    state: String,
    short_detail: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Competitor {
    home_away: String,
    score: Option<Value>,
    /// Missing in sports of single players.
    team: Option<TeamSaid>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TeamSaid {
    uid: String,
    display_name: String,
    short_display_name: Option<String>,
    location: Option<String>,
    name: Option<String>,
    nickname: Option<String>,
    abbreviation: Option<String>,
    color: Option<String>,
    logo: Option<String>,
    logo_dark: Option<String>,
    logos: Vec<Logo>,
}

fn some(text: impl Into<Option<String>>) -> Option<String> {
    text.into().filter(|t| !t.is_empty())
}

fn logo(logos: &[Logo], kind: &str) -> Option<String> {
    let of = |l: &&Logo| l.rel.iter().any(|r| r == kind);
    logos.iter().find(of).and_then(|l| some(l.href.clone()))
}

/// `l:700` of `s:600~l:700~e:401878739`.
fn part<'a>(uid: &'a str, kind: &str) -> Option<&'a str> {
    uid.split('~').find(|p| p.strip_prefix(kind).is_some_and(|rest| rest.starts_with(':')))
}

impl Answer {
    fn day(self, board: &Board) -> Day {
        let mut day = Day::default();
        let said = self.leagues.into_iter().next().filter(|l| !l.uid.is_empty());
        let own = said.and_then(|l| l.league(board.sport(), board.also));
        for event in self.events {
            // One at a time: a match that makes no sense must not hide the others.
            let Ok(event) = serde_json::from_value::<Event>(event) else { continue };
            let Some((league, game)) = event.read(board, own.as_ref()) else { continue };
            if !day.leagues.iter().any(|l| l.id == league.id) {
                day.leagues.push(league);
            }
            day.matches.push(game);
        }
        if let Some(own) = own.filter(|own| !day.leagues.iter().any(|l| l.id == own.id)) {
            day.leagues.push(own);
        }
        for inner in self.scores {
            let inner = inner.day(board);
            day.leagues.extend(inner.leagues);
            day.matches.extend(inner.matches);
        }
        day
    }
}

impl Catalogue {
    fn leagues(self, sport: &str, now: Timestamp) -> Vec<League> {
        let number = match sport {
            "soccer" => "600",
            "rugby" => "300",
            "cricket" => "200",
            _ => return Vec::new(),
        };
        let running = |l: &LeagueSaid| l.season.end_date.parse::<Timestamp>().map_or(true, |end| end >= now);
        self.leagues
            .into_iter()
            .filter(running)
            .filter_map(|mut l| {
                l.uid = format!("s:{number}~l:{}", some(l.id.clone())?);
                l.league(sport, &[])
            })
            .collect()
    }
}

impl Teams {
    fn teams(self, sport: &str) -> Vec<Team> {
        let entries = self.sports.into_iter().flat_map(|s| s.leagues).flat_map(|l| l.teams);
        entries.filter_map(|t| t.team.team(sport)).collect()
    }
}

impl LeagueSaid {
    fn league(self, sport: &str, also: &[&str]) -> Option<League> {
        // ESPN calls the NRL "Rugby League".
        let short = some(self.abbreviation.clone()).filter(|_| sport == "rugby-league");
        let name = short.or_else(|| some(self.name))?;
        let mut names = Vec::new();
        for other in some(self.abbreviation.clone()).into_iter().chain(also.iter().map(|&n| n.to_owned())) {
            if other != name && !names.contains(&other) {
                names.push(other);
            }
        }
        Some(League {
            id: some(self.uid)?,
            sport: sport.to_owned(),
            names,
            logo: logo(&self.logos, "default").or_else(|| some(self.logos.first()?.href.clone())),
            logo_dark: logo(&self.logos, "dark"),
            // Cricket has no list of teams.
            path: some(self.slug).filter(|_| sport != "cricket").map(|slug| format!("{sport}/{slug}")),
            name,
        })
    }
}

impl Event {
    fn read(self, board: &Board, own: Option<&League>) -> Option<(League, Match)> {
        let game = self.competitions.into_iter().next()?;
        let (mut home, mut away) = (None, None);
        for c in game.competitors {
            let side = if c.home_away == "home" { &mut home } else { &mut away };
            let score = c.score.and_then(|s| match s {
                Value::String(s) => some(s),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            });
            *side = c.team.and_then(|t| t.team(board.sport())).map(|t| (t, score));
        }
        let ((home, home_score), (away, away_score)) = (home?, away?);
        // Only the board of all football has no league of its own: "Coupe de France, Round of 64".
        let note = some(game.alt_game_note);
        let (league, stage) = match own {
            Some(own) => (own.clone(), None),
            None => {
                let note = note?;
                let (name, stage) = match note.split_once(", ") {
                    Some((name, stage)) => (name, Some(stage.to_owned())),
                    None => (note.as_str(), None),
                };
                let id = format!("{}~{}", part(&self.uid, "s")?, part(&self.uid, "l")?);
                (League { id, sport: board.sport().to_owned(), name: name.to_owned(), ..League::default() }, stage)
            }
        };
        let status = game.status.or(self.status).unwrap_or_default().r#type;
        let off = ["POSTPONED", "CANCELED", "CANCELLED", "ABANDONED"].iter().any(|w| status.name.contains(w));
        let state = match status.state.as_str() {
            _ if off => State::Off,
            "in" => State::Live,
            "post" => State::Over,
            _ => State::Planned,
        };
        let begun = matches!(state, State::Live | State::Over);
        let hours = match game.class.as_ref().map(|c| c.event_type.as_str()) {
            Some("Test") => 5 * 24,
            Some("T20") => 4,
            _ => board.hours,
        };
        let names = std::iter::once(&league.name).chain(&league.names).cloned().collect();
        Some((
            league.clone(),
            Match {
                fixture: Fixture {
                    espn: self.id.parse().ok(),
                    id: format!("espn:{}", some(self.id)?),
                    league: names,
                    home: home.names(),
                    away: away.names(),
                    // `2026-12-21T08:15Z`: no seconds.
                    start: game.date.parse::<Timestamp>().ok()?,
                    length: SignedDuration::from_hours(hours),
                },
                timed: game.time_valid.unwrap_or(true),
                stage,
                state,
                // Before a match it is the time in New York.
                detail: some(status.short_detail).filter(|_| state != State::Planned),
                // A match that has not begun is 0 to 0 at ESPN.
                home_score: home_score.filter(|_| begun),
                away_score: away_score.filter(|_| begun),
                league,
                home,
                away,
            },
        ))
    }
}

/// ESPN says "Raiders", and people "Canberra Raiders".
const CLUBS: [(&str, &str); 17] = [
    ("Broncos", "Brisbane Broncos"),
    ("Bulldogs", "Canterbury Bulldogs"),
    ("Cowboys", "North Queensland Cowboys"),
    ("Dolphins", "Redcliffe Dolphins"),
    ("Dragons", "St George Illawarra Dragons"),
    ("Eels", "Parramatta Eels"),
    ("Knights", "Newcastle Knights"),
    ("Panthers", "Penrith Panthers"),
    ("Rabbitohs", "South Sydney Rabbitohs"),
    ("Raiders", "Canberra Raiders"),
    ("Roosters", "Sydney Roosters"),
    ("Sea Eagles", "Manly Sea Eagles"),
    ("Sharks", "Cronulla Sharks"),
    ("Storm", "Melbourne Storm"),
    ("Titans", "Gold Coast Titans"),
    ("Warriors", "New Zealand Warriors"),
    ("Wests Tigers", "Wests Tigers"),
];

impl TeamSaid {
    fn team(self, sport: &str) -> Option<Team> {
        let mut name = some(self.display_name)?;
        let code = some(self.abbreviation);
        let mut nicknames: Vec<String> = Vec::new();
        // "Hornets" of "Charlotte Hornets". In football the name is the whole name.
        nicknames.extend(some(self.name).filter(|n| *n != name));
        // Lists of teams have more: "Gunners", but also "Aston Villa".
        nicknames.extend(some(self.nickname).filter(|n| *n != name && !name.starts_with(n.as_str())));
        match sport {
            // Only "Roosters" and "Blues", which other sports have too.
            "rugby-league" | "rugby" if !name.contains(' ') => nicknames.push(name.clone()),
            // "Sydney Swans" and "Sydney Sixers Women", in one piece.
            "australian-football" | "cricket" => {
                let club = name.trim_end_matches(" Women");
                nicknames.extend(club.rsplit_once(' ').map(|(_, last)| last.to_owned()));
            }
            _ => {}
        }
        if sport == "rugby-league"
            && let Some((short, club)) = CLUBS.iter().find(|(short, _)| *short == name)
        {
            if short != club {
                nicknames.push((*short).to_owned());
            }
            name = (*club).to_owned();
        }
        nicknames.dedup();
        let mut aliases = Vec::new();
        // Clubs of cricket have a country for location: only a part of the whole name is a name.
        for part in [some(self.location), some(self.short_display_name)].into_iter().flatten() {
            let known = part == name || nicknames.contains(&part) || aliases.contains(&part);
            if !known && code.as_ref() != Some(&part) && name.contains(&part) {
                aliases.push(part);
            }
        }
        Some(Team {
            id: some(self.uid)?,
            name,
            aliases,
            nicknames,
            code,
            color: some(self.color).map(|c| c.trim_start_matches('#').to_lowercase()),
            logo: some(self.logo).or_else(|| logo(&self.logos, "default")),
            logo_dark: some(self.logo_dark).or_else(|| logo(&self.logos, "dark")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(board: &str, answer: &str) -> Day {
        let board = BOARDS.iter().find(|b| b.path.starts_with(board)).unwrap();
        serde_json::from_str::<Answer>(answer).unwrap().day(board)
    }

    const CRICKET: &str = r##"{"scores":[{"leagues":[{"id":"8044","uid":"s:200~l:8044","name":"Big Bash League","abbreviation":"BBL","slug":"8044"}],"events":[
        {"id":"7","uid":"s:200~e:7","competitions":[{"date":"2026-12-21T08:15Z","class":{"eventType":"T20"},
          "status":{"type":{"state":"post","shortDetail":"Final"}},"competitors":[
            {"homeAway":"away","score":"149","team":{"uid":"s:200~t:2","displayName":"Perth Scorchers","name":"Perth Scorchers","location":"Australia","abbreviation":"SCO","shortDisplayName":"SCO","color":"#10D55C","logoDark":""}},
            {"homeAway":"home","score":"150/5 (18 ov)","team":{"uid":"s:200~t:1","displayName":"Sydney Sixers","name":"Sydney Sixers","location":"Sydney","abbreviation":"SIX","shortDisplayName":"SIX","logo":"https://i.example/1.png"}}]}]},
        {"id":"8","uid":"s:200~e:8","competitions":[{"date":"2026-12-21T08:15Z","competitors":[{"homeAway":"home"},{"homeAway":"away"}]}]},
        {"id":9}
    ]}]}"##;

    #[test]
    fn a_board_becomes_matches() {
        let day = read("cricket", CRICKET);
        let [game] = &day.matches[..] else { panic!("a match without teams is not one: {day:?}") };
        assert_eq!((game.fixture.espn, game.home.name.as_str()), (Some(7), "Sydney Sixers"));
        assert_eq!(game.home.aliases, ["Sydney"]);
        assert!(game.away.aliases.is_empty(), "a country is not a name of a club");
        assert_eq!(game.home.nicknames, ["Sixers"]);
        assert_eq!(game.fixture.league, ["Big Bash League", "BBL"]);
        assert_eq!(game.fixture.length, SignedDuration::from_hours(4));
        assert_eq!((game.state, game.home_score.as_deref()), (State::Over, Some("150/5 (18 ov)")));
        assert_eq!((game.away.color.as_deref(), &game.away.logo_dark), (Some("10d55c"), &None));
        assert_eq!(day.leagues[0].path, None);
    }

    #[test]
    fn the_board_of_all_football_names_the_league_in_a_note() {
        let day = read(
            "soccer",
            r#"{"leagues":[{"calendar":[]}],"events":[{"id":"9","uid":"s:600~l:3952~e:9","competitions":[{"date":"2026-12-20T14:00Z","timeValid":false,
              "altGameNote":"Coupe de France, Round of 64","status":{"type":{"name":"STATUS_POSTPONED","state":"post","shortDetail":"Postponed"}},"competitors":[
              {"homeAway":"home","score":"0","team":{"uid":"s:600~t:1","displayName":"Angers","name":"Angers"}},
              {"homeAway":"away","score":"0","team":{"uid":"s:600~t:2","displayName":"Le Havre AC","shortDisplayName":"Le Havre","name":"Le Havre AC"}}]}]}]}"#,
        );
        let game = &day.matches[0];
        assert_eq!((game.league.id.as_str(), game.league.name.as_str()), ("s:600~l:3952", "Coupe de France"));
        assert_eq!((game.stage.as_deref(), game.state, game.timed), (Some("Round of 64"), State::Off, false));
        assert_eq!(game.home_score, None);
        assert_eq!(game.away.aliases, ["Le Havre"]);
    }

    #[test]
    fn a_name_that_other_sports_have_is_a_nickname() {
        let said = TeamSaid { uid: "s:8088~t:1".into(), display_name: "Broncos".into(), ..Default::default() };
        assert_eq!(said.team("rugby-league").unwrap().nicknames, ["Broncos"]);
    }
}
