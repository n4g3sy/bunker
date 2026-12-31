//! The invented library: read from the fixtures, indexed, and padded with generated films.

use std::collections::HashMap;

use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;

const FIXTURES: &str = include_str!("../fixtures/library.json");

/// Fixed so that the catalog is the same on every run.
const ADDED_UNTIL: &str = "2026-12-24T18:00:00Z";

/// Between the id of a file and the one of the smaller version of the same film.
const SMALL: u32 = 5_000_000;

pub(crate) fn is_small(file_id: &str) -> bool {
    file_id.parse::<u32>().is_ok_and(|id| (SMALL..10_000_000).contains(&id))
}

pub(crate) const FILM_LIBRARY: &str = "1";
pub(crate) const SERIES_LIBRARY: &str = "2";

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Library {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub primary: bool,
    #[serde(default)]
    pub child: bool,
    pub pin: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Person {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub bio: String,
    pub born: Option<String>,
    pub died: Option<String>,
    pub place: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Film {
    id: String,
    title: String,
    original_title: Option<String>,
    year: Option<u16>,
    minutes: u32,
    genres: Vec<String>,
    rating: Option<f64>,
    age: Option<String>,
    director: Option<String>,
    #[serde(default)]
    cast: Vec<(String, String)>,
    tagline: Option<String>,
    #[serde(default)]
    overview: String,
    media: Option<String>,
    art: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct Series {
    id: String,
    title: String,
    year: u16,
    show_status: String,
    minutes: u32,
    genres: Vec<String>,
    rating: f64,
    age: String,
    #[serde(default)]
    cast: Vec<(String, String)>,
    overview: String,
    seasons: Vec<Vec<String>>,
    #[serde(default)]
    missing: Vec<u32>,
    /// Seasons still airing, of which the server has only the episodes listed.
    #[serde(default)]
    partial: Vec<u32>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Requestable {
    #[serde(rename = "type")]
    pub kind: String,
    pub tmdb_id: u32,
    pub title: String,
    pub year: Option<u16>,
    #[serde(default)]
    pub overview: String,
    /// Episode count of each season, for a series.
    #[serde(default)]
    pub seasons: Vec<u32>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Collection {
    pub id: String,
    pub title: String,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct BoxSet {
    pub id: String,
    pub name: String,
    pub overview: String,
    pub items: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Seed {
    pub progress: Vec<SeedProgress>,
    pub watched: Vec<String>,
    pub watchlist: Vec<String>,
    pub favorites: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SeedProgress {
    pub item: String,
    pub fraction: f64,
    pub hours_ago: i64,
}

#[derive(Debug, Deserialize)]
struct Fixtures {
    libraries: Vec<Library>,
    profiles: Vec<Profile>,
    people: Vec<Person>,
    films: Vec<Film>,
    series: Vec<Series>,
    requestable: Vec<Requestable>,
    collections: Vec<Collection>,
    box_sets: Vec<BoxSet>,
    seed: Seed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Movie,
    Series,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Movie => "movie",
            Kind::Series => "series",
        }
    }
}

#[derive(Debug)]
pub(crate) struct Season {
    pub number: u32,
    pub episodes: Vec<String>,
    /// False for a season the server does not have yet, and offers to request.
    pub on_server: bool,
    /// True while more episodes have aired than the server holds.
    pub partial: bool,
}

/// A film or a series.
#[derive(Debug)]
pub(crate) struct Title {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub original_title: Option<String>,
    /// Folded title and original title, for search.
    pub search: String,
    /// Folded title without its leading article, for sorting.
    pub sort: String,
    pub year: Option<u16>,
    pub minutes: u32,
    pub genres: Vec<String>,
    pub rating: Option<f64>,
    pub age: Option<String>,
    pub director: Option<String>,
    pub cast: Vec<(String, String)>,
    pub tagline: Option<String>,
    pub overview: String,
    pub media: String,
    pub art: bool,
    pub seasons: Vec<Season>,
    pub show_status: Option<String>,
    pub added_at: Timestamp,
    pub tmdb_id: u32,
    /// Position in the catalog, from which numeric file ids are derived.
    pub index: u32,
}

impl Title {
    pub fn library_id(&self) -> &'static str {
        match self.kind {
            Kind::Movie => FILM_LIBRARY,
            Kind::Series => SERIES_LIBRARY,
        }
    }

    pub fn season(&self, number: u32) -> Option<&Season> {
        self.seasons.iter().find(|s| s.number == number && s.on_server)
    }

    pub fn server_seasons(&self) -> impl Iterator<Item = &Season> {
        self.seasons.iter().filter(|s| s.on_server)
    }

    /// Season and episode numbers of everything on the server, in order.
    pub fn episodes(&self) -> impl Iterator<Item = (&Season, u32)> {
        self.server_seasons().flat_map(|s| (1..).zip(&s.episodes).map(move |(n, _)| (s, n)))
    }
}

/// What a content id can name.
#[derive(Clone, Copy)]
pub(crate) enum Node<'a> {
    Title(&'a Title),
    Season(&'a Title, &'a Season),
    Episode(&'a Title, &'a Season, u32),
}

impl<'a> Node<'a> {
    pub fn title(self) -> &'a Title {
        match self {
            Node::Title(t) | Node::Season(t, _) | Node::Episode(t, _, _) => t,
        }
    }

    pub fn id(self) -> String {
        match self {
            Node::Title(t) => t.id.clone(),
            Node::Season(t, s) => season_id(t, s.number),
            Node::Episode(t, s, n) => episode_id(t, s.number, n),
        }
    }

    pub fn kind(self) -> &'static str {
        match self {
            Node::Title(t) => t.kind.as_str(),
            Node::Season(..) => "season",
            Node::Episode(..) => "episode",
        }
    }

    pub fn minutes(self) -> u32 {
        self.title().minutes
    }

    /// Name of the file that plays this.
    pub fn media_name(self) -> &'a str {
        match self {
            Node::Episode(_, _, n) if n % 2 == 0 => "hevc10-4k24.mkv",
            Node::Episode(..) => "h264-4k24.mkv",
            _ => &self.title().media,
        }
    }

    /// Every other film also has a smaller version.
    pub fn small_file_id(self) -> Option<String> {
        let film = matches!(self, Node::Title(t) if t.index.is_multiple_of(2));
        self.file_id().filter(|_| film)?.parse::<u32>().ok().map(|id| (id + SMALL).to_string())
    }

    /// The id of the first file behind a film or an episode.
    pub fn file_id(self) -> Option<String> {
        match self {
            Node::Title(t) if t.kind == Kind::Movie => Some((1000 + t.index).to_string()),
            Node::Episode(t, s, n) => Some((10_000_000 + t.index * 10_000 + s.number * 100 + n).to_string()),
            _ => None,
        }
    }
}

pub(crate) fn season_id(series: &Title, season: u32) -> String {
    format!("{}:{season}", series.id)
}

pub(crate) fn episode_id(series: &Title, season: u32, episode: u32) -> String {
    format!("{}:{season}:{episode}", series.id)
}

/// Lower case without Latin accents, so that "ete" finds "Été".
pub(crate) fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            '’' => '\'',
            other => other,
        })
        .collect()
}

fn sort_key(title: &str) -> String {
    let folded = fold(title);
    ["le ", "la ", "les ", "l'", "un ", "une ", "the "]
        .iter()
        .find_map(|article| folded.strip_prefix(article))
        .unwrap_or(&folded)
        .to_owned()
}

/// Additions spread over the past, out of catalog order.
fn added_at(index: u32) -> Timestamp {
    let until: Timestamp = ADDED_UNTIL.parse().unwrap_or(Timestamp::UNIX_EPOCH);
    let hours = i64::from((index.wrapping_mul(37)) % 997) * 7 + i64::from(index / 997);
    until.checked_sub(SignedDuration::from_hours(hours)).unwrap_or(until)
}

pub(crate) struct Catalog {
    pub libraries: Vec<Library>,
    pub profiles: Vec<Profile>,
    pub people: Vec<Person>,
    pub titles: Vec<Title>,
    pub requestable: Vec<Requestable>,
    pub collections: Vec<Collection>,
    pub box_sets: Vec<BoxSet>,
    pub seed: Seed,
    by_id: HashMap<String, usize>,
}

impl Catalog {
    pub fn load(extra: usize) -> Result<Self, serde_json::Error> {
        let fixtures: Fixtures = serde_json::from_str(FIXTURES)?;
        let mut titles = Vec::with_capacity(fixtures.films.len() + fixtures.series.len() + extra);
        for (index, film) in (0_u32..).zip(fixtures.films) {
            let shared = if index % 2 == 0 { "h264-4k24.mkv" } else { "hevc10-4k24.mkv" };
            titles.push(Title {
                search: fold(&format!("{} {}", film.title, film.original_title.as_deref().unwrap_or_default())),
                sort: sort_key(&film.title),
                id: film.id,
                kind: Kind::Movie,
                title: film.title,
                original_title: film.original_title,
                year: film.year,
                minutes: film.minutes,
                genres: film.genres,
                rating: film.rating,
                age: film.age,
                director: film.director,
                cast: film.cast,
                tagline: film.tagline,
                overview: film.overview,
                media: film.media.unwrap_or_else(|| shared.to_owned()),
                art: film.art.unwrap_or(true),
                seasons: Vec::new(),
                show_status: None,
                added_at: added_at(index),
                tmdb_id: 800_000 + index,
                index,
            });
        }
        for series in fixtures.series {
            let index = u32::try_from(titles.len()).unwrap_or(u32::MAX);
            let (missing, partial) = (series.missing, series.partial);
            titles.push(Title {
                search: fold(&series.title),
                sort: sort_key(&series.title),
                id: series.id,
                kind: Kind::Series,
                title: series.title,
                original_title: None,
                year: Some(series.year),
                minutes: series.minutes,
                genres: series.genres,
                rating: Some(series.rating),
                age: Some(series.age),
                director: None,
                cast: series.cast,
                tagline: None,
                overview: series.overview,
                media: "h264-4k24.mkv".to_owned(),
                art: true,
                seasons: (1..)
                    .zip(series.seasons)
                    .map(|(number, episodes)| Season {
                        number,
                        episodes,
                        on_server: !missing.contains(&number),
                        partial: partial.contains(&number),
                    })
                    .collect(),
                show_status: Some(series.show_status),
                added_at: added_at(index),
                tmdb_id: 850_000 + index,
                index,
            });
        }
        for n in 0..extra {
            let index = u32::try_from(titles.len()).unwrap_or(u32::MAX);
            titles.push(generated(n, index));
        }
        let by_id = titles.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect();
        Ok(Self {
            libraries: fixtures.libraries,
            profiles: fixtures.profiles,
            people: fixtures.people,
            titles,
            requestable: fixtures.requestable,
            collections: fixtures.collections,
            box_sets: fixtures.box_sets,
            seed: fixtures.seed,
            by_id,
        })
    }

    pub fn title(&self, id: &str) -> Option<&Title> {
        self.by_id.get(id).map(|&i| &self.titles[i])
    }

    /// Resolves `series`, `series:2` and `series:2:5` as well as film ids.
    pub fn find(&self, id: &str) -> Option<Node<'_>> {
        let mut parts = id.split(':');
        let title = self.title(parts.next()?)?;
        let Some(season) = parts.next() else {
            return Some(Node::Title(title));
        };
        let season = title.season(season.parse().ok()?)?;
        let Some(episode) = parts.next() else {
            return Some(Node::Season(title, season));
        };
        let episode: u32 = episode.parse().ok()?;
        let exists = episode >= 1 && episode as usize <= season.episodes.len();
        (exists && parts.next().is_none()).then_some(Node::Episode(title, season, episode))
    }

    /// The film or episode behind a numeric file id.
    pub fn find_file(&self, file_id: &str) -> Option<Node<'_>> {
        let number: u32 = file_id.parse().ok()?;
        if number >= 10_000_000 {
            let rest = number - 10_000_000;
            let title = self.titles.get((rest / 10_000) as usize)?;
            let season = title.season(rest / 100 % 100)?;
            let episode = rest % 100;
            let exists = episode >= 1 && episode as usize <= season.episodes.len();
            exists.then_some(Node::Episode(title, season, episode))
        } else {
            let small = number >= SMALL;
            let title = self.titles.get(number.checked_sub(if small { SMALL + 1000 } else { 1000 })? as usize)?;
            (title.kind == Kind::Movie).then_some(Node::Title(title))
        }
    }

    pub fn person(&self, id: &str) -> Option<&Person> {
        self.people.iter().find(|p| p.id == id)
    }

    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }
}

const NOUNS: [&str; 24] = [
    "Phare",
    "Verger",
    "Passage",
    "Registre",
    "Silence",
    "Quai",
    "Refuge",
    "Carnet",
    "Signal",
    "Détroit",
    "Grenier",
    "Sentier",
    "Automne",
    "Miroir",
    "Relais",
    "Belvédère",
    "Hameau",
    "Orage",
    "Métronome",
    "Canal",
    "Balcon",
    "Mirage",
    "Atelier",
    "Glacier",
];
const COMPLEMENTS: [&str; 20] = [
    "des Absents",
    "du Nord",
    "sans Retour",
    "des Hirondelles",
    "de Minuit",
    "des Sœurs",
    "à l'Envers",
    "de la Crue",
    "du Dernier Été",
    "des Veilleurs",
    "en Hiver",
    "de Sel",
    "des Cendres",
    "près des Dunes",
    "du Facteur",
    "sous la Neige",
    "des Oubliés",
    "à Marée Haute",
    "du Vieux Pont",
    "aux Lanternes",
];
const GENRES: [&str; 8] =
    ["Drame", "Comédie", "Thriller", "Aventure", "Mystère", "Romance", "Science-fiction", "Documentaire"];

/// A film made up from its number: cheap, so that 20,000 of them load at once.
fn generated(n: usize, index: u32) -> Title {
    let seed = crate::art::hash(&n.to_string());
    let pick = |shift: u32, len: usize| ((seed >> shift) % len as u64) as usize;
    let article = ["Le", "La", "Les", "Un"][pick(3, 4)];
    let title =
        format!("{article} {} {} {}", NOUNS[pick(8, NOUNS.len())], COMPLEMENTS[pick(16, COMPLEMENTS.len())], n + 1);
    Title {
        id: format!("extra-{n:05}"),
        kind: Kind::Movie,
        search: fold(&title),
        sort: sort_key(&title),
        title,
        original_title: None,
        year: Some(1950 + pick(24, 76) as u16),
        minutes: 75 + pick(32, 70) as u32,
        genres: vec![GENRES[pick(40, GENRES.len())].to_owned()],
        rating: Some(4.0 + pick(44, 50) as f64 / 10.0),
        age: Some("TP".to_owned()),
        director: None,
        cast: Vec::new(),
        tagline: None,
        overview: "Film généré pour éprouver les grandes bibliothèques.".to_owned(),
        media: if n.is_multiple_of(2) { "h264-4k24.mkv".to_owned() } else { "hevc10-4k24.mkv".to_owned() },
        art: true,
        seasons: Vec::new(),
        show_status: None,
        added_at: added_at(index),
        tmdb_id: 800_000 + index,
        index,
    }
}
