//! Matches from ESPN's scoreboard. It is not a public service: ask rarely, keep the answers, and
//! keep it replaceable. See `docs/match-data.md`.

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use reqwest::Client;
use serde::Deserialize;
use sport::{Fixture, Team};
use url::Url;

use crate::xtream::ask;
use crate::{Error, Result};

const HOST: &str = "https://site.api.espn.com/apis/site/v2/sports/";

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

/// The matches of a day, as ESPN counts days: in New York.
pub async fn day(client: &Client, board: &Board, day: Date) -> Result<Vec<Fixture>> {
    let mut url = Url::parse(HOST).and_then(|u| u.join(board.path)).map_err(|_| Error::BadAddress)?;
    url.query_pairs_mut().append_pair("dates", &day.strftime("%Y%m%d").to_string()).append_pair("limit", "1000");
    if let Some(group) = board.group {
        url.query_pairs_mut().append_pair("groups", group);
    }
    Ok(ask::<Answer>(client, url).await?.fixtures(board))
}

/// Reads an answer that was kept.
pub fn read(board: &Board, answer: &[u8]) -> Result<Vec<Fixture>> {
    serde_json::from_slice::<Answer>(answer).map(|a| a.fixtures(board)).map_err(|_| Error::Unexpected)
}

/// One league at the top, or several under `scores`.
#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    scores: Vec<Answer>,
    #[serde(default)]
    leagues: Vec<League>,
    #[serde(default)]
    events: Vec<Event>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct League {
    name: Option<String>,
    abbreviation: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Event {
    id: String,
    competitions: Vec<Match>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Match {
    date: String,
    /// The league, on the board of all football.
    alt_game_note: Option<String>,
    class: Option<Class>,
    competitors: Vec<Competitor>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Class {
    event_type: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Competitor {
    home_away: String,
    /// Missing in sports of single players.
    team: Option<Side>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Side {
    display_name: String,
    short_display_name: String,
    location: String,
    name: String,
    abbreviation: String,
}

impl Answer {
    fn fixtures(self, board: &Board) -> Vec<Fixture> {
        let league = self.leagues.into_iter().next().unwrap_or_default();
        let league: Vec<String> =
            [league.name, league.abbreviation].into_iter().flatten().filter(|n| !n.is_empty()).collect();
        let inner = self.scores.into_iter().flat_map(|a| a.fixtures(board));
        let own = self.events.into_iter().filter_map(|e| e.fixture(board, &league));
        own.chain(inner).collect()
    }
}

impl Event {
    fn fixture(self, board: &Board, league: &[String]) -> Option<Fixture> {
        let game = self.competitions.into_iter().next()?;
        let (mut home, mut away) = (None, None);
        for c in game.competitors {
            let side = if c.home_away == "home" { &mut home } else { &mut away };
            *side = c.team.map(Side::team);
        }
        let mut league: Vec<String> = game.alt_game_note.into_iter().chain(league.iter().cloned()).collect();
        league.extend(board.also.iter().map(|&n| n.to_owned()));
        league.sort();
        league.dedup();
        let hours = match game.class.as_ref().map(|c| c.event_type.as_str()) {
            Some("Test") => 5 * 24,
            Some("T20") => 4,
            _ => board.hours,
        };
        Some(Fixture {
            espn: self.id.parse().ok(),
            id: format!("espn:{}", self.id),
            league,
            home: home?,
            away: away?,
            // `2026-12-21T08:15Z`: no seconds.
            start: game.date.parse::<Timestamp>().ok()?,
            length: SignedDuration::from_hours(hours),
        })
    }
}

impl Side {
    fn team(self) -> Team {
        // "Hornets" of "Charlotte Hornets". In football the name is the whole name.
        let nickname = Some(self.name).filter(|n| !n.is_empty() && *n != self.display_name);
        let is_nickname = |n: &str| nickname.as_deref() == Some(n);
        let mut aliases = Vec::new();
        // National teams of cricket have a country for location, and so do clubs: only a name that is
        // part of the whole one is a name.
        for name in [self.location, self.short_display_name] {
            let known = name == self.display_name || is_nickname(&name) || aliases.contains(&name);
            if !known && name != self.abbreviation && self.display_name.contains(&name) && !name.is_empty() {
                aliases.push(name);
            }
        }
        Team {
            name: self.display_name,
            aliases,
            nicknames: nickname.into_iter().collect(),
            code: Some(self.abbreviation).filter(|c| !c.is_empty()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"{"scores":[{"leagues":[{"name":"Big Bash League","abbreviation":"BBL"}],"events":[
        {"id":"7","competitions":[{"date":"2026-12-21T08:15Z","class":{"eventType":"T20"},"competitors":[
            {"homeAway":"away","team":{"displayName":"Perth Scorchers","name":"Scorchers","location":"Australia","abbreviation":"SCO","shortDisplayName":"SCO"}},
            {"homeAway":"home","team":{"displayName":"Sydney Sixers","name":"Sixers","location":"Sydney","abbreviation":"SIX","shortDisplayName":"SIX"}}]}]},
        {"id":"8","competitions":[{"date":"2026-12-21T08:15Z","competitors":[{"homeAway":"home"},{"homeAway":"away"}]}]}
    ]}]}"#;

    #[test]
    fn a_board_becomes_fixtures() {
        let found = read(&BOARDS[1], ANSWER.as_bytes()).unwrap();
        let [game] = &found[..] else { panic!("a match without teams is not one: {found:?}") };
        assert_eq!(
            (game.espn, game.home.name.as_str(), game.away.name.as_str()),
            (Some(7), "Sydney Sixers", "Perth Scorchers")
        );
        assert_eq!(game.home.aliases, ["Sydney"]);
        assert!(game.away.aliases.is_empty(), "a country is not a name of a club");
        assert_eq!(game.home.nicknames, ["Sixers"]);
        assert_eq!(game.league, ["BBL", "Big Bash League"]);
        assert_eq!(game.length, SignedDuration::from_hours(4));
        assert!(read(&BOARDS[1], b"<html>").is_err());
    }
}
