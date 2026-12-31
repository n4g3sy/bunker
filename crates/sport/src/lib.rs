//! Which channels show a match, and why we think so. Fixtures come from elsewhere: this crate
//! only compares them with channels and programmes.

mod dates;

use std::collections::{HashMap, HashSet};

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use tv::guide::Programme;
use tv::words::words;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Team {
    /// "Sydney Sixers". Some leagues only say "Roosters": then it is among the nicknames too, and is
    /// trusted no more than they are.
    pub name: String,
    /// Other names that stand for this team alone in its sport: "Notre Dame".
    pub aliases: Vec<String>,
    /// "Sixers", "Eagles". Teams of other leagues have the same, so it needs the league beside it.
    pub nicknames: Vec<String>,
    /// "SIX". Only trusted next to the other team's.
    pub code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fixture {
    pub id: String,
    /// ESPN's number of the match. Some playlists carry it.
    pub espn: Option<u64>,
    /// The league and its other names: "Big Bash League", "BBL".
    pub league: Vec<String>,
    pub home: Team,
    pub away: Team,
    pub start: Timestamp,
    pub length: SignedDuration,
}

/// A channel, as far as matches are concerned.
#[derive(Debug, Clone, Copy, Default)]
pub struct Listing<'a> {
    pub channel: &'a str,
    pub groups: &'a [String],
    /// `tvg-id`.
    pub guide_id: Option<&'a str>,
    /// ISO code. See [`tv::country::country`].
    pub country: Option<&'a str>,
    /// Its place in the stations given to [`Index::new`].
    pub station: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence {
    Likely,
    Sure,
}

/// Said to the user next to the channel. From the weakest to the strongest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// One team and the league, at the right time.
    GuideNamesOneAndLeague,
    ChannelNamesBoth,
    GuideNamesBoth,
    /// The playlist gives the number of this very match.
    SameNumber,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    /// Place in the listings that were given.
    pub listing: usize,
    pub confidence: Confidence,
    pub why: Why,
    /// The programme that named the match, or `None` when the channel did.
    programme: Option<usize>,
}

/// Channels that show the same thing: copies of one station, or the local stations of a network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Show {
    /// The best one first. Never empty.
    pub channels: Vec<Hit>,
}

impl Show {
    pub fn best(&self) -> &Hit {
        &self.channels[0]
    }
}

/// Coverage starts before the match does.
const BEFORE: SignedDuration = SignedDuration::from_mins(90);
/// A channel can join late.
const AFTER: SignedDuration = SignedDuration::from_mins(45);
/// Past this a match is played over several days, and each one has its programmes.
const DAYS: SignedDuration = SignedDuration::from_hours(24);

const NOT_LIVE: &[&str] = &[
    "replay",
    "replays",
    "highlights",
    "classic",
    "classics",
    "rewind",
    "encore",
    "repeat",
    "preview",
    "recap",
    "ended",
];

/// Teams that share a name with another team of the same club.
const SQUADS: &[&[&str]] = &[&WOMEN, &["u17", "u18", "u19", "u20", "u21", "u23", "youth", "academy"], &["reserves"]];
const WOMEN: [&str; 14] = [
    "women", "womens", "ladies", "girls", "wbbl", "wnba", "wsl", "aflw", "nrlw", "wpl", "nwsl", "ncaaw", "wbb", "wncl",
];
const WOMEN_BIT: u8 = 1;

/// Next to the name of a place, these make the name of another team: "Texas" is not "Texas State",
/// and "Carolina" is not "South Carolina". `a` is for "Texas A&M".
const AFTER_NAME: &[&str] = &[
    "a",
    "am",
    "tech",
    "state",
    "st",
    "southern",
    "northern",
    "eastern",
    "western",
    "central",
    "christian",
    "international",
    "atlantic",
    "gulf",
    "wesleyan",
    "college",
    "city",
    "oh",
    "valley",
    "baptist",
    "poly",
];
const BEFORE_NAME: &[&str] = &[
    "north", "south", "east", "west", "northern", "southern", "eastern", "western", "central", "middle", "new", "se",
    "upper", "coastal",
];

type Word = u32;

#[derive(Default)]
struct Dictionary(HashMap<String, Word>);

impl Dictionary {
    fn learn(&mut self, text: &str) -> Vec<Word> {
        // "#4 Houston": a ranking is not a name.
        let text = if text.contains('#') { unranked(text) } else { text.to_owned() };
        words(&text)
            .into_iter()
            .map(|w| {
                let next = self.0.len() as Word;
                *self.0.entry(w).or_insert(next)
            })
            .collect()
    }

    fn some(&self, list: &[&str]) -> HashSet<Word> {
        list.iter().filter_map(|w| self.0.get(*w).copied()).collect()
    }

    /// None when a word was never seen: then the name is nowhere either.
    fn known(&self, text: &str) -> Option<Vec<Word>> {
        let found: Option<Vec<_>> = words(text).iter().map(|w| self.0.get(w).copied()).collect();
        found.filter(|f| !f.is_empty())
    }
}

fn unranked(text: &str) -> String {
    let mut parts = text.split('#');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        out.push(' ');
        out.push_str(part.trim_start_matches(|c: char| c.is_ascii_digit()));
    }
    out
}

/// The words that change what a text is about.
struct Marks {
    not_live: HashSet<Word>,
    squads: Vec<HashSet<Word>>,
    /// "v", "vs", and "at", which also means a place.
    versus: HashSet<Word>,
    at: HashSet<Word>,
    places: HashSet<Word>,
    after: HashSet<Word>,
    before: HashSet<Word>,
}

impl Marks {
    fn squads(&self, text: &[Word]) -> u8 {
        let has = |set: &HashSet<Word>| text.iter().any(|w| set.contains(w));
        self.squads.iter().enumerate().filter(|(_, set)| has(set)).fold(0, |all, (i, _)| all | 1 << i)
    }

    fn not_live(&self, text: &[Word]) -> bool {
        text.iter().any(|w| self.not_live.contains(w))
    }
}

struct Named {
    name: Vec<Word>,
    groups: Vec<Word>,
    squads: u8,
    not_live: bool,
    dates: Vec<dates::Day>,
    espn: Option<u64>,
    country: Option<String>,
    station: Option<usize>,
    group: Option<String>,
}

struct Shown {
    station: usize,
    /// Its place in the programmes of the station.
    place: usize,
    start: Timestamp,
    stop: Timestamp,
    title: Vec<Word>,
    about: Vec<Word>,
    categories: Vec<Word>,
    squads: u8,
    not_live: bool,
    about_not_live: bool,
}

/// Channels and programmes, cut into words once and then asked about many matches.
pub struct Index {
    words: Dictionary,
    marks: Marks,
    channels: Vec<Named>,
    /// In the order they start.
    programmes: Vec<Shown>,
    /// The channels of each station.
    on: Vec<Vec<usize>>,
    longest: SignedDuration,
}

impl Index {
    /// `stations` are the programmes of the days that will be asked about: fewer is faster.
    pub fn new(listings: &[Listing<'_>], stations: &[&[Programme]]) -> Self {
        let mut words = Dictionary::default();
        // Learnt first, so that the marks below find them.
        for list in [NOT_LIVE, AFTER_NAME, BEFORE_NAME, &["v", "vs", "at", "home", "the"]]
            .into_iter()
            .chain(SQUADS.iter().copied())
        {
            for word in list {
                words.learn(word);
            }
        }
        let marks = Marks {
            not_live: words.some(NOT_LIVE),
            squads: SQUADS.iter().map(|s| words.some(s)).collect(),
            versus: words.some(&["v", "vs", "at"]),
            at: words.some(&["at"]),
            places: words.some(&["home", "the"]),
            after: words.some(AFTER_NAME),
            before: words.some(BEFORE_NAME),
        };
        let mut on = vec![Vec::new(); stations.len()];
        let channels = listings
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let name = words.learn(&at_sign(l.channel));
                let groups = words.learn(&l.groups.join(" | "));
                if let Some(on) = l.station.and_then(|s| on.get_mut(s)) {
                    on.push(i);
                }
                Named {
                    squads: marks.squads(&name) | marks.squads(&groups),
                    not_live: marks.not_live(&name) || marks.not_live(&groups),
                    name,
                    groups,
                    dates: dates::days(l.channel),
                    espn: l.guide_id.and_then(number),
                    country: l.country.map(str::to_owned),
                    station: l.station,
                    group: l.groups.first().cloned(),
                }
            })
            .collect();
        let mut programmes: Vec<_> = stations
            .iter()
            .enumerate()
            // What no channel shows cannot be an answer.
            .filter(|(station, _)| !on[*station].is_empty())
            .flat_map(|(station, list)| list.iter().enumerate().map(move |(place, p)| (station, place, p)))
            .map(|(station, place, p)| {
                let title = words.learn(&at_sign(&match &p.subtitle {
                    Some(subtitle) => format!("{} | {subtitle}", p.title),
                    None => p.title.clone(),
                }));
                let about = words.learn(p.about.as_deref().unwrap_or_default());
                let categories = words.learn(&p.categories.join(" | "));
                Shown {
                    station,
                    place,
                    start: p.start,
                    stop: p.stop,
                    squads: marks.squads(&title) | marks.squads(&categories),
                    not_live: marks.not_live(&title),
                    about_not_live: marks.not_live(&about),
                    title,
                    about,
                    categories,
                }
            })
            .collect();
        programmes.sort_by_key(|p| p.start);
        let longest = programmes.iter().map(|p| p.stop.duration_since(p.start)).max().unwrap_or_default();
        Self { words, marks, channels, programmes, on, longest }
    }

    /// The channels that show `fixture`, the surest first, then in the order of the listings.
    pub fn find(&self, fixture: &Fixture) -> Vec<Hit> {
        let matcher = Matcher::new(self, fixture);
        let mut best: HashMap<usize, Hit> = HashMap::new();
        let mut busy = HashSet::new();
        for (i, p) in self.around(fixture) {
            busy.insert(p.station);
            let Some((confidence, why)) = matcher.programme(p) else { continue };
            for &listing in &self.on[p.station] {
                // A women's group shows women's matches, whatever the title forgets to say.
                if self.channels[listing].squads & !matcher.squads == 0 {
                    keep(&mut best, Hit { listing, confidence, why, programme: Some(i) });
                }
            }
        }
        for (listing, c) in self.channels.iter().enumerate() {
            match (c.espn, fixture.espn) {
                (Some(a), Some(b)) if a == b => {
                    let hit = Hit { listing, confidence: Confidence::Sure, why: Why::SameNumber, programme: None };
                    best.insert(listing, hit);
                    continue;
                }
                // It says that it shows another one.
                (Some(_), Some(_)) => {
                    best.remove(&listing);
                    continue;
                }
                _ => {}
            }
            let says_other = c.station.is_some_and(|s| busy.contains(&s));
            if let Some(confidence) = matcher.channel(c, says_other) {
                keep(&mut best, Hit { listing, confidence, why: Why::ChannelNamesBoth, programme: None });
            }
        }
        let mut hits: Vec<_> = best.into_values().collect();
        hits.sort_by_key(|h| (std::cmp::Reverse(rank(h)), h.listing));
        hits
    }

    /// The same, with the channels that show the same thing put together. Within what is equally sure,
    /// channels of `country` come first.
    pub fn shows(&self, fixture: &Fixture, country: Option<&str>) -> Vec<Show> {
        let mut hits = self.find(fixture);
        let away = |h: &Hit| country.is_some() && self.channels[h.listing].country.as_deref() != country;
        hits.sort_by_key(|h| (std::cmp::Reverse(h.confidence), away(h), std::cmp::Reverse(h.why), h.listing));
        let mut shows: Vec<Show> = Vec::new();
        let mut places: HashMap<Same<'_>, usize> = HashMap::new();
        for hit in hits {
            let keys = self.same(&hit);
            let known = keys.iter().find_map(|k| places.get(k).copied());
            let place = known.unwrap_or_else(|| {
                shows.push(Show { channels: Vec::new() });
                shows.len() - 1
            });
            shows[place].channels.push(hit);
            for key in keys {
                places.entry(key).or_insert(place);
            }
        }
        shows
    }

    /// The programme that named the match, when one did: the place of its station in the stations given to
    /// [`Index::new`], and its own place there.
    pub fn programme(&self, hit: &Hit) -> Option<(usize, usize)> {
        let shown = self.programmes.get(hit.programme?)?;
        Some((shown.station, shown.place))
    }

    /// What two channels have in common when they show the same thing.
    fn same(&self, hit: &Hit) -> Vec<Same<'_>> {
        let c = &self.channels[hit.listing];
        let mut keys = Vec::new();
        if hit.why == Why::SameNumber {
            keys.push(Same::Name(c.group.as_deref(), &c.name));
        } else {
            keys.extend(c.station.map(Same::Station));
        }
        if let Some(p) = hit.programme.map(|p| &self.programmes[p]) {
            keys.push(Same::Network(c.group.as_deref(), &p.title, p.start));
        }
        if keys.is_empty() {
            keys.push(Same::Name(c.group.as_deref(), &c.name));
        }
        keys
    }

    /// The programmes that can be this match, going by the time only.
    fn around(&self, fixture: &Fixture) -> impl Iterator<Item = (usize, &Shown)> {
        let start = fixture.start;
        let end = start + fixture.length;
        let last = if fixture.length > DAYS { end } else { start + AFTER };
        let from = self.programmes.partition_point(|p| p.start < start - BEFORE.min(self.longest));
        self.programmes[from..]
            .iter()
            .enumerate()
            .take_while(move |(_, p)| p.start <= last && p.start < end)
            .filter(move |(_, p)| p.stop > start)
            .map(move |(i, p)| (from + i, p))
    }
}

#[derive(PartialEq, Eq, Hash)]
enum Same<'a> {
    Station(usize),
    Network(Option<&'a str>, &'a [Word], Timestamp),
    Name(Option<&'a str>, &'a [Word]),
}

fn rank(hit: &Hit) -> (Confidence, Why) {
    (hit.confidence, hit.why)
}

fn keep(best: &mut HashMap<usize, Hit>, hit: Hit) {
    let old = best.entry(hit.listing).or_insert(hit);
    if rank(&hit) > rank(old) {
        *old = hit;
    }
}

/// `teamarr-event-401878739` carries the number of its match.
fn number(guide_id: &str) -> Option<u64> {
    let (before, number) = guide_id.rsplit_once('-')?;
    (before == "event" || before.ends_with("-event")).then(|| number.parse().ok()).flatten()
}

/// "SIX @ THU" is "SIX at THU".
fn at_sign(text: &str) -> String {
    text.replace(" @ ", " at ")
}

struct Side {
    names: Vec<Vec<Word>>,
    nicknames: Vec<Vec<Word>>,
    code: Option<Word>,
}

/// "Central Coast Mariners FC" as guides write it. A single word is left alone: it is often a city.
fn without_club(name: &str) -> Option<&str> {
    let short = [" FC", " AFC", " CF", " SC"].iter().find_map(|end| name.strip_suffix(end))?;
    short.contains(' ').then_some(short)
}

/// How a text names a team.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Naming {
    Nickname,
    Name,
}

struct Matcher<'a> {
    marks: &'a Marks,
    home: Side,
    away: Side,
    league: Vec<Vec<Word>>,
    squads: u8,
    first: Date,
    last: Date,
}

impl<'a> Matcher<'a> {
    fn new(index: &'a Index, fixture: &Fixture) -> Self {
        let (words, marks) = (&index.words, &index.marks);
        let all = |names: &[String]| names.iter().filter_map(|n| words.known(n)).collect::<Vec<_>>();
        let side = |team: &Team, other: &Team| Side {
            names: std::iter::once(&team.name)
                .chain(&team.aliases)
                // Both teams of a derby are from the same place.
                .filter(|n| !other.aliases.contains(n) && !team.nicknames.contains(n))
                .flat_map(|n| [Some(n.as_str()), without_club(n)])
                .filter_map(|n| words.known(n?))
                .collect(),
            nicknames: all(&team.nicknames),
            code: team.code.as_ref().and_then(|c| words.known(c)).filter(|c| c.len() == 1).map(|c| c[0]),
        };
        let league = all(&fixture.league);
        let names = [&fixture.home, &fixture.away].into_iter().flat_map(|t| std::iter::once(&t.name).chain(&t.aliases));
        let squads = names.chain(&fixture.league).fold(0, |all, name| {
            let known: Vec<_> = tv::words::words(name).iter().filter_map(|w| words.0.get(w).copied()).collect();
            all | marks.squads(&known)
        });
        let day = |at: Timestamp| at.to_zoned(jiff::tz::TimeZone::UTC).date();
        Self {
            marks,
            home: side(&fixture.home, &fixture.away),
            away: side(&fixture.away, &fixture.home),
            league,
            squads,
            // Names give the date of some time zone or other.
            first: day(fixture.start - SignedDuration::from_hours(12)),
            last: day(fixture.start.max(fixture.start + fixture.length - DAYS) + SignedDuration::from_hours(14)),
        }
    }

    /// `None`: another squad. Otherwise the most that a text with these marks can prove.
    fn squad(&self, text: u8) -> Option<Confidence> {
        if text & !self.squads != 0 || (self.squads & !text) & !WOMEN_BIT != 0 {
            return None;
        }
        // Many names of women's matches do not say so.
        Some(if text == self.squads { Confidence::Sure } else { Confidence::Likely })
    }

    fn programme(&self, p: &Shown) -> Option<(Confidence, Why)> {
        if p.not_live {
            return None;
        }
        let most = self.squad(p.squads)?;
        let league = self.names_league(&p.title) || self.names_league(&p.categories);
        if self.both(&p.title, league) {
            return Some((most, Why::GuideNamesBoth));
        }
        // "Live: Big Bash" with the teams in the description.
        if league && !p.about_not_live && !self.versus(&p.title) && self.both(&p.about, true) {
            return Some((Confidence::Likely, Why::GuideNamesBoth));
        }
        let one = self.named(&p.title, &self.home).or(self.named(&p.title, &self.away)).is_some();
        // "NBL: 36ers vs. JJumpers" shortens one team as nobody else does, and the description has both.
        if league && one && !p.about_not_live && self.both(&p.about, false) {
            return Some((Confidence::Likely, Why::GuideNamesBoth));
        }
        // A title that names a pair names its match: one known team in it is then another match.
        (league && one && !self.versus(&p.title)).then_some((Confidence::Likely, Why::GuideNamesOneAndLeague))
    }

    /// Event channels carry the match in their name: "BBL 02: Sixers v Thunder". The name may be left
    /// from another day, so only a date makes it sure.
    fn channel(&self, c: &Named, guide_says_other: bool) -> Option<Confidence> {
        if c.not_live {
            return None;
        }
        let dated = c.dates.iter().any(|d| d.within(self.first, self.last));
        if !c.dates.is_empty() && !dated {
            return None;
        }
        let most = self.squad(c.squads)?;
        let league = self.names_league(&c.name) || self.names_league(&c.groups);
        if !self.both(&c.name, league) {
            return None;
        }
        Some(if dated && !guide_says_other { most } else { Confidence::Likely })
    }

    fn both(&self, text: &[Word], league: bool) -> bool {
        self.codes(text, league)
            || match (self.named(text, &self.home), self.named(text, &self.away)) {
                (Some(a), Some(b)) => league || a.min(b) == Naming::Name,
                _ => false,
            }
    }

    fn codes(&self, text: &[Word], league: bool) -> bool {
        let (Some(home), Some(away)) = (self.home.code, self.away.code) else { return false };
        let pair = |a, b| (a, b) == (home, away) || (a, b) == (away, home);
        text.windows(3).any(|w| self.marks.versus.contains(&w[1]) && pair(w[0], w[2]))
            || league && text.windows(2).any(|w| pair(w[0], w[1]))
    }

    fn names_league(&self, text: &[Word]) -> bool {
        self.league.iter().any(|l| text.windows(l.len()).any(|w| w == l))
    }

    /// Whether a pair is named. "Sixers at home" is not one.
    fn versus(&self, text: &[Word]) -> bool {
        text.iter().enumerate().any(|(i, w)| {
            let place = || text.get(i + 1).is_some_and(|next| self.marks.places.contains(next));
            self.marks.versus.contains(w) && !(self.marks.at.contains(w) && place())
        })
    }

    fn named(&self, text: &[Word], side: &Side) -> Option<Naming> {
        if side.names.iter().any(|n| self.alone(text, n)) {
            return Some(Naming::Name);
        }
        side.nicknames.iter().any(|n| text.windows(n.len()).any(|w| w == n)).then_some(Naming::Nickname)
    }

    /// Whether `name` is in `text`, and not as a part of the longer name of another team.
    fn alone(&self, text: &[Word], name: &[Word]) -> bool {
        text.windows(name.len()).enumerate().any(|(at, w)| {
            w == name
                && !text.get(at + name.len()).is_some_and(|w| self.marks.after.contains(w))
                && !(at > 0 && self.marks.before.contains(&text[at - 1]))
        })
    }
}
