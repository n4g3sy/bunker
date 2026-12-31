use std::collections::HashMap;
use std::path::PathBuf;

use silo::types::WatchTrickplay;

use crate::folder::{Folder, Section};
use crate::offline::Kept;
use crate::sheet::{Person, Sheet};
use crate::text::fold;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    Film,
    Series,
    /// A file of this PC that nobody knows: a video of a holiday, or a name that says nothing. In no wall.
    Video,
}

/// Where an image is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Art {
    File(PathBuf),
    /// An address on the Silo server, fetched and kept on disk.
    Silo(Remote),
    /// An address anywhere else, the logo of a channel: Silo and its session have nothing to do with it.
    Web(String),
    /// A rectangle of an image of the server: x, y, width, height.
    Part(Remote, [u32; 4]),
    /// Shown before there is anything else to show.
    Welcome,
}

/// A signed address. The signature changes, the picture does not: two addresses with the same path are the same picture.
#[derive(Clone, Debug)]
pub struct Remote(pub String);

impl Remote {
    pub fn path(&self) -> &str {
        self.0.split('?').next().unwrap_or_default()
    }
}

impl PartialEq for Remote {
    fn eq(&self, other: &Self) -> bool {
        self.path() == other.path()
    }
}

impl Eq for Remote {}

impl std::hash::Hash for Remote {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.path().hash(state);
    }
}

#[derive(Clone, Debug)]
pub struct Scene {
    pub image: Art,
    /// Position in the film, from 0 to 1.
    pub at: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Title {
    /// Stable across launches: `tmdb:movie:603`, or the identifier of its only copy.
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// Director, or creators of a series.
    pub by: String,
    pub year: u32,
    /// Length of the film, or of an episode.
    pub minutes: f32,
    /// How much was watched, from 0 to 1. 0 is never started.
    pub progress: f32,
    pub overview: String,
    pub poster: Option<Art>,
    pub backdrop: Option<Art>,
    pub logo: Option<Art>,
    pub scenes: Vec<Scene>,
    /// A video file on this PC.
    pub file: Option<PathBuf>,
    /// Something of it plays without the server: the film, or an episode at least.
    pub here: bool,
    /// Its identifier on the Silo server.
    pub silo: Option<String>,
    /// The episode to go on with, for a series.
    pub next: Option<Next>,
    /// Added by the user to what they want to see.
    pub wanted: bool,
    pub liked: bool,
    pub seen: bool,
    /// In the language of the server.
    pub genres: Vec<String>,
    /// What people think of it, out of 10. 0 when nobody said.
    pub rating: f32,
    /// From which age, as it is written: `12`, `PG-13`.
    pub age: String,
    /// What the user thinks of it, from 1 to 10. 0 when they did not say.
    pub rated: u8,
    /// RFC 3339, UTC.
    pub added: String,
    /// Title and director without case nor accents, for the live filter.
    pub folded: String,
}

/// Where a series was left.
#[derive(Clone, Debug, PartialEq)]
pub struct Next {
    pub id: String,
    pub season: u32,
    pub number: u32,
    /// 0 when nobody said.
    pub minutes: f32,
}

impl Title {
    pub fn is_series(&self) -> bool {
        self.kind == Kind::Series
    }

    /// Directors or creators, one by one.
    pub fn makers(&self) -> impl Iterator<Item = &str> {
        self.by.split(", ").filter(|name| !name.is_empty())
    }

    pub fn fold(title: &str, by: &str) -> String {
        fold(&format!("{title} {by}"))
    }
}

/// Everything the screens show, read from the database in one go. Titles are named by their index in it.
#[derive(Default)]
pub struct Library {
    pub titles: Vec<Title>,
    /// Pages by key. Only the sample content has them here: the others are read when they are opened.
    pub sheets: HashMap<String, Sheet>,
    /// Images for seeking, by key: same.
    pub tiles: HashMap<String, WatchTrickplay>,
    /// Started and not finished, last watched first.
    pub resume: Vec<usize>,
    /// The copies kept on this PC, whole or on their way.
    pub kept: Vec<Kept>,
    /// The files of the films and episodes that are on this PC, by the identifier they are played under.
    pub files: HashMap<String, PathBuf>,
    /// The title of each video file of this PC, by key.
    pub paths: HashMap<PathBuf, String>,
    /// The libraries of the server.
    pub folders: Vec<Folder>,
    /// The section of each title, and the sections there are. See [`Library::arrange`].
    pub sections: Vec<Section>,
    pub shown: Vec<Section>,
    index: HashMap<String, usize>,
    copies: HashMap<String, usize>,
}

/// Order of a wall.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Recent,
    Name,
    Year,
    Rating,
}

/// What a wall is narrowed to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Only {
    pub genre: Option<String>,
    pub maker: Option<String>,
    /// The first of ten years.
    pub decade: Option<u32>,
    pub unseen: bool,
}

impl Only {
    fn keeps(&self, title: &Title) -> bool {
        self.genre.as_ref().is_none_or(|genre| title.genres.contains(genre))
            && self.maker.as_ref().is_none_or(|maker| title.makers().any(|name| name == maker))
            && !(self.unseen && (title.seen || title.progress > 0.))
            && self.decade.is_none_or(|from| (from..from + 10).contains(&title.year))
    }
}

impl Library {
    pub fn new(titles: Vec<Title>) -> Self {
        let index = titles.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect();
        let silo = |(i, t): (usize, &Title)| Some((t.silo.clone()?, i));
        let copies = titles.iter().enumerate().filter_map(silo).collect();
        Self { titles, index, copies, ..Default::default() }
    }

    /// The titles in progress, in the order of the library.
    pub fn started(&self) -> Vec<usize> {
        let started = |t: &Title| t.progress > 0. && t.progress < 0.95;
        self.titles.iter().enumerate().filter(|(_, t)| started(t)).map(|(i, _)| i).collect()
    }

    /// The title that has this identifier on the Silo server.
    pub fn on_silo(&self, id: &str) -> Option<usize> {
        self.copies.get(id).copied()
    }

    pub fn find(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }

    /// The titles of one kind whose title or director contains `query`. Titles are stored most recent first.
    pub fn wall(&self, section: Section, query: &str, only: &Only, sort: Sort) -> Vec<usize> {
        let query = fold(query.trim());
        let mut found: Vec<usize> = (0..self.titles.len())
            .filter(|&i| {
                let title = &self.titles[i];
                self.section(i) == section && title.folded.contains(&query) && only.keeps(title)
            })
            .collect();
        match sort {
            Sort::Recent => {}
            Sort::Name => found.sort_by(|&a, &b| self.titles[a].folded.cmp(&self.titles[b].folded)),
            Sort::Year => found.sort_by_key(|&i| std::cmp::Reverse(self.titles[i].year)),
            Sort::Rating => found.sort_by(|&a, &b| self.titles[b].rating.total_cmp(&self.titles[a].rating)),
        }
        found
    }

    /// The genres of one kind and their titles, those with the most titles first.
    pub fn genres(&self, section: Section) -> Vec<(String, Vec<usize>)> {
        self.gathered(section, |title| title.genres.iter().map(String::as_str).collect())
    }

    /// The directors, or creators, of one kind and their titles. Same order.
    pub fn makers(&self, section: Section) -> Vec<(String, Vec<usize>)> {
        self.gathered(section, |title| title.makers().collect())
    }

    fn gathered<'a>(
        &'a self,
        section: Section,
        names: impl Fn(&'a Title) -> Vec<&'a str>,
    ) -> Vec<(String, Vec<usize>)> {
        let mut places: HashMap<&str, usize> = HashMap::new();
        let mut found: Vec<(String, Vec<usize>)> = Vec::new();
        for (i, title) in self.titles.iter().enumerate().filter(|(i, _)| self.section(*i) == section) {
            for name in names(title) {
                let place = *places.entry(name).or_insert_with(|| {
                    found.push((name.to_owned(), Vec::new()));
                    found.len() - 1
                });
                found[place].1.push(i);
            }
        }
        found.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
        found
    }

    /// Somebody of the sample content.
    pub fn person(&self, id: &str) -> Option<Person> {
        let mut person: Option<Person> = None;
        for title in &self.titles {
            let Some(member) = self.sheets.get(&title.id).and_then(|s| s.cast.iter().find(|m| m.id == id)) else {
                continue;
            };
            let new =
                || Person { id: id.into(), name: member.name.clone(), photo: member.photo.clone(), titles: vec![] };
            person.get_or_insert_with(new).titles.push(title.id.clone());
        }
        person
    }
}
