//! The matches of a day, and the channels that show them.

use std::collections::{HashMap, HashSet};

use feeds::matches::{League, Match, State};
use feeds::{Result, Store};
use gpui::SharedString;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use sport::{Confidence, Index, Listing, Why};
use tv::country::country;
use tv::guide::{Programme, Window as Hours};
use tv::playlist::Role;

use super::list::List;

/// More copies of one station than this help nobody.
const COPIES: usize = 24;
/// Programmes around the day belong to matches that begin or end it.
const AROUND: SignedDuration = SignedDuration::from_hours(3);

/// A channel that shows a match.
#[derive(Debug, Clone, PartialEq)]
pub struct Where {
    /// Its place in the [`List`] that was searched.
    pub channel: usize,
    pub sure: bool,
    pub why: SharedString,
}

/// The channels of a match. Those that show the same thing are together, the best one first.
pub type Shows = Vec<Vec<Where>>;

/// The hours of a day, where the user is.
pub fn hours(day: Date, zone: &TimeZone) -> Option<Hours> {
    let from = day.to_zoned(zone.clone()).ok()?;
    let to = day.tomorrow().ok()?.to_zoned(zone.clone()).ok()?;
    Some(Hours { from: from.timestamp(), to: to.timestamp() })
}

/// Searches the channels of a playlist for `games`. `None` when the playlist is no longer the one of `list`.
pub fn find(
    store: &Store,
    playlist: i64,
    list: &List,
    games: &[Match],
    day: Hours,
    home: Option<&str>,
) -> Result<Option<Vec<Shows>>> {
    let day = Hours { from: day.from - AROUND, to: day.to + AROUND };
    let channels: Vec<_> = store.channels(playlist)?.into_iter().filter(|c| c.role() == Role::Station).collect();
    let same = channels.len() == list.channels.len()
        && channels.iter().zip(&list.channels).all(|(a, b)| a.address == b.address);
    if !same {
        return Ok(None);
    }
    let mut places = HashMap::new();
    let mut stations: Vec<Vec<Programme>> = Vec::new();
    let mut listings = Vec::with_capacity(channels.len());
    let countries: Vec<_> = channels.iter().map(country).collect();
    for ((channel, known), country) in channels.iter().zip(&list.channels).zip(&countries) {
        let station = match &known.station {
            Some(key) => Some(match places.get(key) {
                Some(place) => *place,
                None => {
                    stations.push(store.programmes(key.0, &key.1, day)?);
                    places.insert(key, stations.len() - 1);
                    stations.len() - 1
                }
            }),
            None => None,
        };
        listings.push(Listing {
            channel: &channel.name,
            groups: &channel.groups,
            guide_id: channel.guide_id.as_deref(),
            country: country.as_deref(),
            station,
        });
    }
    let slices: Vec<_> = stations.iter().map(Vec::as_slice).collect();
    let index = Index::new(&listings, &slices);
    let why = |hit: &sport::Hit| -> SharedString {
        let title =
            index.programme(hit).and_then(|(station, place)| stations.get(station)?.get(place)).map(|p| {
                match p.subtitle.as_deref().filter(|s| !p.title.contains(s)) {
                    Some(subtitle) => format!("Guide: {}, {subtitle}", p.title),
                    None => format!("Guide: {}", p.title),
                }
            });
        match (hit.why, title) {
            (Why::SameNumber, _) => "Your playlist lists this match".into(),
            (Why::ChannelNamesBoth, _) => "The channel is named after this match".into(),
            (_, Some(title)) => title.into(),
            (_, None) => "Your guide names this match".into(),
        }
    };
    let shows = games.iter().map(|game| {
        let mut fixture = game.fixture.clone();
        fixture.league.extend(also(&game.league.id).iter().map(|&name| name.to_owned()));
        let shows = index.shows(&fixture, home);
        shows
            .iter()
            .map(|show| {
                let hits = show.channels.iter().take(COPIES);
                let sure = |hit: &sport::Hit| hit.confidence == Confidence::Sure;
                hits.map(|hit| Where { channel: hit.listing, sure: sure(hit), why: why(hit) }).collect()
            })
            .collect()
    });
    Ok(Some(shows.collect()))
}

/// The country of the user, by the time zone: a computer in Sydney often speaks American English.
pub fn region() -> Option<String> {
    let zone = TimeZone::system();
    let table = std::fs::read_to_string("/usr/share/zoneinfo/zone.tab").unwrap_or_default();
    let language = || std::env::var("LC_ALL").or_else(|_| std::env::var("LANG")).ok();
    country_of_zone(&table, zone.iana_name().unwrap_or_default())
        .or_else(|| Some(language()?.split_once('_')?.1.get(..2)?.to_owned()))
}

fn country_of_zone(table: &str, zone: &str) -> Option<String> {
    let mut lines = table.lines().filter(|l| !l.starts_with('#')).map(|l| l.split('\t'));
    lines.find_map(|mut line| {
        let country = line.next()?;
        (line.nth(1)? == zone).then(|| country.to_owned())
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Live,
    Next,
    Over,
}

/// Where a match is. What the source says can be late: the clock says the rest.
pub fn phase(game: &Match, now: Timestamp) -> Phase {
    let (start, stop) = (game.fixture.start, game.fixture.start + game.fixture.length);
    match game.state {
        State::Live => Phase::Live,
        State::Over | State::Off => Phase::Over,
        State::Planned if now >= stop + game.fixture.length => Phase::Over,
        State::Planned if game.timed && now >= start => Phase::Live,
        State::Planned => Phase::Next,
    }
}

pub fn is_followed(game: &Match, followed: &HashSet<String>) -> bool {
    [&game.league.id, &game.home.id, &game.away.id].into_iter().any(|id| followed.contains(id))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    All,
    Followed,
    League(String),
    Team(String),
}

impl Filter {
    fn holds(&self, game: &Match, followed: &HashSet<String>) -> bool {
        match self {
            Self::All => true,
            Self::Followed => is_followed(game, followed),
            Self::League(id) => game.league.id == *id,
            Self::Team(id) => [&game.home.id, &game.away.id].contains(&id),
        }
    }
}

/// A line of the page. The numbers are places in the matches of the day.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Title(&'static str),
    /// Two cards, or one.
    Live(usize, Option<usize>),
    Game(usize),
}

/// What the page shows, from top to bottom: what is on, what comes, what is over. What is followed comes first.
/// The first `of_day` matches are those of the day on screen, the others come later.
pub fn rows(
    games: &[Match],
    of_day: usize,
    filter: &Filter,
    followed: &HashSet<String>,
    now: Timestamp,
    today: bool,
) -> Vec<Row> {
    let (of_day, ahead) = games.split_at(of_day.min(games.len()));
    let mut phases = [Vec::new(), Vec::new(), Vec::new()];
    for (k, game) in of_day.iter().enumerate().filter(|(_, game)| filter.holds(game, followed)) {
        phases[phase(game, now) as usize].push(k);
    }
    for some in &mut phases {
        some.sort_by_key(|k| (!is_followed(&games[*k], followed), games[*k].fixture.start));
    }
    // Those that come are in the order of the clock, those that are on by how many people look for them.
    phases[0].sort_by_key(|k| (!is_followed(&games[*k], followed), known(&games[*k].league.id)));
    phases[2].reverse();
    phases[2].sort_by_key(|k| (!is_followed(&games[*k], followed), known(&games[*k].league.id) == KNOWN.len()));
    let [live, next, over] = phases;
    let coming = ahead.iter().enumerate().filter(|(_, game)| *filter != Filter::All && filter.holds(game, followed));
    let coming: Vec<_> = coming.map(|(k, _)| of_day.len() + k).collect();
    let mut rows = Vec::new();
    if !live.is_empty() {
        rows.push(Row::Title("Live now"));
        rows.extend(live.chunks(2).map(|pair| Row::Live(pair[0], pair.get(1).copied())));
    }
    let next_title = if today { "Later today" } else { "Matches" };
    for (title, some) in [(next_title, next), ("Coming up", coming), ("Finished", over)] {
        if !some.is_empty() {
            rows.push(Row::Title(title));
            rows.extend(some.into_iter().map(Row::Game));
        }
    }
    rows
}

/// Leagues that many people look for: they are offered before the hundreds of others.
pub const KNOWN: [&str; 22] = [
    "s:8088~l:8370", // NRL
    "s:34~l:35",     // AFL
    "s:200~l:8044",  // Big Bash
    "s:600~l:700",   // Premier League
    "s:600~l:775",   // Champions League
    "s:600~l:3906",  // A-League
    "s:40~l:55",     // NBL
    "s:40~l:46",     // NBA
    "s:20~l:28",     // NFL
    "s:300~l:8326",  // Super Rugby
    "s:600~l:740",   // LaLiga
    "s:600~l:730",   // Serie A
    "s:600~l:720",   // Bundesliga
    "s:600~l:710",   // Ligue 1
    "s:600~l:770",   // MLS
    "s:600~l:3914",  // Championship
    "s:600~l:3918",  // FA Cup
    "s:600~l:606",   // World Cup
    "s:70~l:90",     // NHL
    "s:1~l:10",      // MLB
    "s:40~l:59",     // WNBA
    "s:20~l:23",     // College football
];

/// What guides call a league, when the source does not know it.
fn also(league: &str) -> &'static [&'static str] {
    match league {
        "s:600~l:700" => &["Premier League", "EPL", "PL"],
        "s:600~l:775" => &["Champions League", "UCL"],
        "s:600~l:3906" => &["A-League", "ALM"],
        "s:600~l:740" => &["LaLiga", "La Liga"],
        "s:600~l:730" => &["Serie A"],
        "s:600~l:720" => &["Bundesliga"],
        "s:600~l:710" => &["Ligue 1"],
        "s:600~l:3918" => &["FA Cup"],
        _ => &[],
    }
}

pub fn known(league: &str) -> usize {
    KNOWN.iter().position(|k| *k == league).unwrap_or(KNOWN.len())
}

/// "NBA" for a long name, when that is what people call it.
pub fn short(league: &League) -> &str {
    let letters = |n: &&String| (2..=5).contains(&n.len()) && n.chars().all(|c| c.is_ascii_uppercase());
    let short = league.names.iter().find(letters).filter(|_| league.name.len() > 18);
    short.unwrap_or(&league.name)
}

/// "soccer" as it is said.
pub fn sport_name(sport: &str) -> &'static str {
    match sport {
        "soccer" => "Football",
        "cricket" => "Cricket",
        "rugby" => "Rugby union",
        "rugby-league" => "Rugby league",
        "australian-football" => "Australian rules",
        "football" => "American football",
        "basketball" => "Basketball",
        "hockey" => "Ice hockey",
        "baseball" => "Baseball",
        _ => "Sport",
    }
}

/// Whose score: of one team, or both on one line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Home,
    Away,
    Both,
}

/// The scores of matches that run which are not in `after` what they were in `before`.
pub fn new_scores(before: &[Match], after: &[Match]) -> Vec<((String, Side), String)> {
    let known: HashMap<_, _> =
        before.iter().filter(|m| m.state == State::Live).map(|m| (m.fixture.id.as_str(), m)).collect();
    let mut all = Vec::new();
    for game in after {
        let Some(old) = known.get(game.fixture.id.as_str()) else { continue };
        let sides = [
            (Side::Home, old.home_score.clone(), game.home_score.clone()),
            (Side::Away, old.away_score.clone(), game.away_score.clone()),
            (Side::Both, both_scores(old), both_scores(game)),
        ];
        for (side, was, is) in sides {
            let was = was.filter(|s| !s.is_empty());
            if let (Some(was), Some(is)) = (was, is)
                && was != is
                && !is.is_empty()
            {
                all.push(((game.fixture.id.clone(), side), was));
            }
        }
    }
    all
}

/// "2 : 1", when both are known.
pub fn both_scores(game: &Match) -> Option<String> {
    // Cricket adds the overs: "384 & 329/8 (88.1 ov)".
    let known = |s: &Option<String>| {
        s.as_deref().and_then(|s| s.split(" (").next()).filter(|s| !s.is_empty()).map(str::to_owned)
    };
    Some(format!("{} : {}", known(&game.home_score)?, known(&game.away_score)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use feeds::fetch::Version;
    use feeds::matches::Team;
    use feeds::{Origin, Place};

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn game(id: u64, league: &str, home: &str, away: &str, start: &str, state: State) -> Match {
        let team = |name: &str| Team { id: name.into(), name: name.into(), ..Team::default() };
        let names =
            |name: &str| sport::Team { name: name.into(), aliases: Vec::new(), nicknames: Vec::new(), code: None };
        let mut of = League::default();
        (of.id, of.name, of.sport) = (league.into(), league.into(), "cricket".into());
        Match {
            fixture: sport::Fixture {
                id: id.to_string(),
                espn: Some(id),
                league: vec![league.into()],
                home: names(home),
                away: names(away),
                start: at(start),
                length: SignedDuration::from_hours(3),
            },
            league: of,
            home: team(home),
            away: team(away),
            timed: true,
            stage: None,
            state,
            detail: None,
            home_score: None,
            away_score: None,
        }
    }

    const LIST: &str = r#"#EXTM3U
#EXTINF:-1 group-title="Sport",##### SPORT #####
http://h/0
#EXTINF:-1 tvg-id="news.uk" group-title="News",UK: News
http://h/1
#EXTINF:-1 tvg-id="cricket.au" group-title="Sport",AU: Cricket One
http://h/2
#EXTINF:-1 tvg-id="cricket.au" group-title="Sport",AU: Cricket One HD
http://h/3
#EXTINF:-1 tvg-id="teamarr-event-7" group-title="Events",Event 1
http://h/4
"#;
    const GUIDE: &str = r#"<tv><channel id="cricket.au"><display-name>Cricket One</display-name></channel>
<programme start="20261221080000 +0000" stop="20261221120000 +0000" channel="cricket.au"><title>Big Bash</title><sub-title>Sydney Sixers v Perth Scorchers</sub-title></programme></tv>"#;

    #[test]
    fn only_a_score_that_changes_during_a_match_is_new() {
        let scored = |id, state, home: &str, away: &str| {
            let mut game = game(id, "a", "x", "y", "2026-12-21T08:00:00Z", state);
            (game.home_score, game.away_score) = (Some(home.into()), Some(away.into()));
            game
        };
        let before =
            [scored(1, State::Live, "1", "0"), scored(2, State::Live, "", "3"), scored(3, State::Over, "1", "1")];
        let after = [
            scored(1, State::Over, "2", "0"),
            scored(2, State::Live, "7", "3"),
            scored(3, State::Over, "2", "1"),
            scored(4, State::Live, "5", "5"),
        ];
        let was = |side, text: &str| (("1".to_owned(), side), text.to_owned());
        assert_eq!(new_scores(&before, &after), [was(Side::Home, "1"), was(Side::Both, "1 : 0")]);
        assert!(new_scores(&[], &after).is_empty() && new_scores(&after, &after).is_empty());
        let cricket = scored(5, State::Live, "384 & 329/8 (88.1 ov)", "250");
        assert_eq!(both_scores(&cricket).as_deref(), Some("384 & 329/8 : 250"));
    }

    #[test]
    fn a_match_is_found_on_the_channels_of_the_list() {
        let mut store = Store::in_memory().unwrap();
        let playlist = store.add("l", &Origin::Playlist(Place::File("l".into()))).unwrap();
        let guide = store.add("g", &Origin::Guide(Place::File("g".into()))).unwrap();
        store.put_channels(playlist, &tv::playlist::parse(LIST), &Version::default()).unwrap();
        let day = hours("2026-12-21".parse().unwrap(), &TimeZone::UTC).unwrap();
        store.put_guide(guide, GUIDE.as_bytes(), day, &Version::default()).unwrap();
        let list = List::read(&store, playlist).unwrap();
        let games = [
            game(6, "Big Bash", "Sydney Sixers", "Perth Scorchers", "2026-12-21T08:15:00Z", State::Planned),
            game(7, "Shield", "Victoria", "Tasmania", "2026-12-21T08:15:00Z", State::Planned),
            game(8, "Shield", "Queensland", "Otago", "2026-12-21T08:15:00Z", State::Planned),
        ];
        let found = find(&store, playlist, &list, &games, day, Some("AU")).unwrap().unwrap();
        let names = |shows: &Shows| -> Vec<Vec<String>> {
            shows.iter().map(|s| s.iter().map(|w| list.channels[w.channel].name.to_string()).collect()).collect()
        };
        assert_eq!(names(&found[0]), [["AU: Cricket One", "AU: Cricket One HD"]]);
        assert_eq!(found[0][0][0].why, "Guide: Big Bash, Sydney Sixers v Perth Scorchers");
        assert!(found[0][0][0].sure);
        assert_eq!(names(&found[1]), [["Event 1"]]);
        assert!(found[2].is_empty());
        // The numbers would point at other channels.
        assert_eq!(find(&store, playlist, &List::default(), &games, day, None).unwrap(), None);
    }

    #[test]
    fn what_is_on_comes_first_and_what_is_followed_before_the_rest() {
        let games = [
            game(1, "A", "a", "b", "2026-12-21T01:00:00Z", State::Over),
            game(2, "A", "c", "d", "2026-12-21T08:00:00Z", State::Live),
            game(3, "A", "e", "f", "2026-12-21T09:00:00Z", State::Planned),
            game(4, "A", "g", "h", "2026-12-21T11:00:00Z", State::Planned),
            game(5, "B", "i", "j", "2026-12-21T12:00:00Z", State::Planned),
        ];
        let now = at("2026-12-21T09:30:00Z");
        let followed = HashSet::from(["B".to_owned(), "f".to_owned()]);
        let all = rows(&games, 5, &Filter::All, &followed, now, true);
        assert_eq!(
            all,
            [
                Row::Title("Live now"),
                Row::Live(2, Some(1)),
                Row::Title("Later today"),
                Row::Game(4),
                Row::Game(3),
                Row::Title("Finished"),
                Row::Game(0)
            ]
        );
        let mine = rows(&games, 5, &Filter::Followed, &followed, now, true);
        assert_eq!(mine, [Row::Title("Live now"), Row::Live(2, None), Row::Title("Later today"), Row::Game(4)]);
        assert_eq!(rows(&games, 5, &Filter::League("B".into()), &followed, now, false).len(), 2);
        // The last one is on another day.
        assert_eq!(rows(&games, 4, &Filter::All, &followed, now, true).len(), 6);
        let team = rows(&games, 4, &Filter::Team("j".into()), &followed, now, true);
        assert_eq!(team, [Row::Title("Coming up"), Row::Game(4)]);
    }

    #[test]
    fn a_day_is_the_one_of_the_user() {
        let sydney = TimeZone::get("Australia/Sydney").unwrap();
        let day = hours("2026-12-21".parse().unwrap(), &sydney).unwrap();
        assert_eq!((day.from, day.to), (at("2026-12-20T13:00:00Z"), at("2026-12-21T13:00:00Z")));
        let table =
            "# comment\nAU\t-3352+15113\tAustralia/Sydney\tNew South Wales\nGB\t+513030-0000731\tEurope/London\n";
        assert_eq!(country_of_zone(table, "Europe/London").as_deref(), Some("GB"));
        assert_eq!(country_of_zone(table, "Mars/Base"), None);
    }
}
