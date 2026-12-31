//! Which channels show a match, and why we think so. Fixtures come from elsewhere: this crate
//! only compares them with channels and programmes.

use jiff::{SignedDuration, Timestamp};
use tv::guide::Programme;
use tv::words::{contains, words};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Team {
    pub name: String,
    /// Other names in use: "Sixers" for "Sydney Sixers". Not one that another team of the same
    /// city shares.
    pub aliases: Vec<String>,
    /// "SIX". Only trusted in the name of a channel, next to the other team's.
    pub code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fixture {
    pub id: String,
    /// The league and its other names: "Big Bash League", "BBL".
    pub league: Vec<String>,
    pub home: Team,
    pub away: Team,
    pub start: Timestamp,
    pub length: SignedDuration,
}

/// A channel and what its guide says, if it has one.
#[derive(Debug, Clone, Copy)]
pub struct Listing<'a> {
    pub channel: &'a str,
    pub programmes: &'a [Programme],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence {
    Likely,
    Sure,
}

/// Said to the user next to the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    GuideNamesBoth,
    ChannelNamesBoth,
    /// One team and the league, at the right time.
    GuideNamesOneAndLeague,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// Place in the listings that were given.
    pub listing: usize,
    pub confidence: Confidence,
    pub why: Why,
}

/// Coverage starts before the match does.
const BEFORE: SignedDuration = SignedDuration::from_mins(90);
/// A channel can join late.
const AFTER: SignedDuration = SignedDuration::from_mins(45);

const NOT_LIVE: &[&str] = &[
    "replay",
    "highlights",
    "classic",
    "classics",
    "rewind",
    "encore",
    "repeat",
    "preview",
    "recap",
];

/// Teams that share a name with another team of the same club.
const SQUADS: &[(&str, &[&str])] = &[
    (
        "women",
        &[
            "women", "womens", "ladies", "wbbl", "wnba", "wsl", "aflw", "nrlw", "wpl",
        ],
    ),
    (
        "youth",
        &["u17", "u18", "u19", "u20", "u21", "u23", "youth", "academy"],
    ),
    ("reserves", &["reserves"]),
];

/// The channels that show `fixture`, the surest first.
pub fn find(fixture: &Fixture, listings: &[Listing<'_>]) -> Vec<Hit> {
    let matcher = Matcher::new(fixture);
    let mut hits: Vec<Hit> = listings
        .iter()
        .enumerate()
        .filter_map(|(listing, l)| {
            matcher.listing(l).map(|(confidence, why)| Hit {
                listing,
                confidence,
                why,
            })
        })
        .collect();
    // The sort is stable: channels keep the order of the user's list.
    hits.sort_by_key(|h| std::cmp::Reverse(h.confidence));
    hits
}

struct Matcher<'a> {
    fixture: &'a Fixture,
    home: Vec<Vec<String>>,
    away: Vec<Vec<String>>,
    codes: Option<(String, String)>,
    league: Vec<Vec<String>>,
    squads: Vec<&'static str>,
}

impl<'a> Matcher<'a> {
    fn new(fixture: &'a Fixture) -> Self {
        let names = |t: &Team| {
            std::iter::once(&t.name)
                .chain(&t.aliases)
                .map(|n| words(n))
                .collect::<Vec<_>>()
        };
        let (home, away) = (names(&fixture.home), names(&fixture.away));
        let league: Vec<_> = fixture.league.iter().map(|n| words(n)).collect();
        let all: Vec<String> = home
            .iter()
            .chain(&away)
            .chain(&league)
            .flatten()
            .cloned()
            .collect();
        let code = |t: &Team| t.code.as_ref().map(|c| c.to_lowercase());
        let codes = code(&fixture.home).zip(code(&fixture.away));
        Self {
            fixture,
            home,
            away,
            codes,
            league,
            squads: squads(&all),
        }
    }

    fn listing(&self, l: &Listing<'_>) -> Option<(Confidence, Why)> {
        let around: Vec<_> = l
            .programmes
            .iter()
            .filter(|p| self.at_the_time(p))
            .collect();
        let best = around
            .iter()
            .filter_map(|p| self.programme(p))
            .max_by_key(|(c, _)| *c);
        if matches!(best, Some((Confidence::Sure, _))) {
            return best;
        }
        best.max_by_confidence(self.channel(l.channel, !around.is_empty()))
    }

    fn at_the_time(&self, p: &Programme) -> bool {
        let start = self.fixture.start;
        p.stop > start
            && p.start < start + self.fixture.length
            && p.start >= start - BEFORE
            && p.start <= start + AFTER
    }

    fn programme(&self, p: &Programme) -> Option<(Confidence, Why)> {
        let title = words(&format!(
            "{} | {}",
            p.title,
            p.subtitle.as_deref().unwrap_or_default()
        ));
        let about = words(p.about.as_deref().unwrap_or_default());
        if title.iter().any(|w| NOT_LIVE.contains(&w.as_str())) || squads(&title) != self.squads {
            return None;
        }
        if self.both(&title) {
            return Some((Confidence::Sure, Why::GuideNamesBoth));
        }
        // "Live: Big Bash" with the teams in the description.
        let league = named(&title, &self.league)
            || p.categories.iter().any(|c| named(&words(c), &self.league));
        if league && self.both(&about) && !about.iter().any(|w| NOT_LIVE.contains(&w.as_str())) {
            return Some((Confidence::Likely, Why::GuideNamesBoth));
        }
        let one = named(&title, &self.home) || named(&title, &self.away);
        (league && one && !versus(&title))
            .then_some((Confidence::Likely, Why::GuideNamesOneAndLeague))
    }

    /// Event channels carry the match in their name: "BBL 02: Sixers v Thunder". The name may be
    /// from another day, so it is only sure when a guide does not say something else.
    fn channel(&self, name: &str, guide_says_other: bool) -> Option<(Confidence, Why)> {
        let name = words(name);
        if name.iter().any(|w| NOT_LIVE.contains(&w.as_str())) || squads(&name) != self.squads {
            return None;
        }
        let codes = self.codes.as_ref().is_some_and(|(h, a)| {
            name.windows(3)
                .any(|w| is_versus(&w[1]) && ((&w[0], &w[2]) == (h, a) || (&w[0], &w[2]) == (a, h)))
                || name
                    .windows(2)
                    .any(|w| (&w[0], &w[1]) == (h, a) || (&w[0], &w[1]) == (a, h))
        });
        let confidence = if guide_says_other {
            Confidence::Likely
        } else {
            Confidence::Sure
        };
        (codes || self.both(&name)).then_some((confidence, Why::ChannelNamesBoth))
    }

    fn both(&self, text: &[String]) -> bool {
        named(text, &self.home) && named(text, &self.away)
    }
}

trait Better {
    fn max_by_confidence(self, other: Self) -> Self;
}

impl Better for Option<(Confidence, Why)> {
    fn max_by_confidence(self, other: Self) -> Self {
        match (self, other) {
            (Some(a), Some(b)) => Some(if b.0 > a.0 { b } else { a }),
            (a, b) => a.or(b),
        }
    }
}

fn named(text: &[String], names: &[Vec<String>]) -> bool {
    names.iter().any(|n| contains(text, n))
}

fn is_versus(word: &str) -> bool {
    matches!(word, "v" | "vs" | "at")
}

/// A title that names a pair names its match: one known team in it is then another match.
fn versus(title: &[String]) -> bool {
    title.iter().any(|w| matches!(w.as_str(), "v" | "vs"))
}

fn squads(text: &[String]) -> Vec<&'static str> {
    SQUADS
        .iter()
        .filter(|(_, marks)| text.iter().any(|w| marks.contains(&w.as_str())))
        .map(|(n, _)| *n)
        .collect()
}
