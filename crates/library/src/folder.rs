//! The libraries of the server, and the sections of the app their titles go in.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::model::{Kind, Library};
use crate::text::fold;

/// Where a title shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Section {
    #[default]
    Films,
    Series,
    Anime,
    /// In no section.
    Apart,
}

impl Section {
    pub fn of(kind: Kind) -> Self {
        match kind {
            Kind::Film => Self::Films,
            Kind::Series => Self::Series,
            Kind::Video => Self::Apart,
        }
    }
}

/// What the user wants of a library.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Goes {
    /// Its films with the films, its series with the series.
    #[default]
    ByKind,
    Anime,
    Nowhere,
}

impl Goes {
    pub const ALL: [Self; 3] = [Self::ByKind, Self::Anime, Self::Nowhere];
}

/// A library of the server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub id: String,
    pub name: String,
    /// `movies`, `series`, or something that may hold both.
    pub kind: String,
    /// Its titles, by their identifier on the server. Not known when no other library holds the same kind: all the
    /// titles of that kind are in this one.
    pub titles: Vec<String>,
}

impl Folder {
    pub fn holds(&self, kind: Kind) -> bool {
        match (self.kind.as_str(), kind) {
            (_, Kind::Video) => false,
            ("movies" | "movie", kind) => kind == Kind::Film,
            ("series" | "shows" | "tv", kind) => kind == Kind::Series,
            _ => true,
        }
    }

    /// What the user chose, or what its name says.
    pub fn goes(&self, chosen: &HashMap<String, Goes>) -> Goes {
        let guess = if fold(&self.name).contains("anime") { Goes::Anime } else { Goes::ByKind };
        chosen.get(&self.id).copied().unwrap_or(guess)
    }
}

impl Library {
    /// Puts each title in its section.
    pub fn arrange(&mut self, chosen: &HashMap<String, Goes>) {
        let known: Vec<(&Folder, Goes, HashSet<&str>)> =
            self.folders.iter().map(|f| (f, f.goes(chosen), f.titles.iter().map(String::as_str).collect())).collect();
        let sections = self.titles.iter().map(|title| {
            let own = Section::of(title.kind);
            let Some(id) = title.silo.as_deref() else { return own };
            let mut rivals = known.iter().filter(|(f, ..)| f.holds(title.kind));
            let places: Vec<Goes> = match (rivals.next(), rivals.next()) {
                (Some((_, goes, _)), None) => vec![*goes],
                _ => known.iter().filter(|(_, _, titles)| titles.contains(id)).map(|(_, goes, _)| *goes).collect(),
            };
            // Hidden only when all the libraries it is in are.
            if places.contains(&Goes::Anime) {
                Section::Anime
            } else if places.is_empty() || places.contains(&Goes::ByKind) || title.here {
                own
            } else {
                Section::Apart
            }
        });
        let sections: Vec<Section> = sections.collect();
        let holds = |section: Section| {
            let kind = if section == Section::Series { Kind::Series } else { Kind::Film };
            match section {
                Section::Anime => known.iter().any(|(_, goes, _)| *goes == Goes::Anime),
                // A library that may hold both has the section once it has a title for it.
                _ => known.iter().any(|(f, goes, _)| {
                    let both = f.holds(Kind::Film) && f.holds(Kind::Series);
                    *goes == Goes::ByKind && f.holds(kind) && !both
                }),
            }
        };
        let shown = |section| self.folders.is_empty() && section != Section::Anime || holds(section);
        let all = [Section::Films, Section::Series, Section::Anime];
        let shown = all.into_iter().filter(|s| shown(*s) || sections.contains(s)).collect();
        (self.sections, self.shown) = (sections, shown);
    }

    /// The section of a title.
    pub fn section(&self, title: usize) -> Section {
        let own = || self.titles.get(title).map_or(Section::Apart, |t| Section::of(t.kind));
        self.sections.get(title).copied().unwrap_or_else(own)
    }

    /// Whether the user left out the libraries it is in.
    pub fn left_out(&self, title: usize) -> bool {
        self.section(title) == Section::Apart && self.titles.get(title).is_some_and(|t| t.kind != Kind::Video)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Title;

    fn title(id: &str, kind: Kind) -> Title {
        Title { id: id.into(), silo: Some(id.into()), kind, ..Title::default() }
    }

    fn folder(id: &str, kind: &str, titles: &[&str]) -> Folder {
        let titles = titles.iter().map(|t| (*t).to_owned()).collect();
        Folder { id: id.into(), name: id.into(), kind: kind.into(), titles }
    }

    #[test]
    fn sections_follow_the_libraries() {
        let titles = vec![title("film", Kind::Film), title("show", Kind::Series), title("drawn", Kind::Series)];
        let mut library = Library::new(titles);
        library.arrange(&HashMap::new());
        assert_eq!(library.shown, [Section::Films, Section::Series], "before the server said");
        library.folders = vec![folder("Movies", "movies", &[])];
        library.titles.truncate(1);
        library.arrange(&HashMap::new());
        assert_eq!(library.shown, [Section::Films]);

        let titles = vec![title("film", Kind::Film), title("show", Kind::Series), title("drawn", Kind::Series)];
        let mut library = Library::new(titles);
        library.folders = vec![
            folder("Movies", "movies", &[]),
            folder("TV", "series", &["show"]),
            folder("Animé", "series", &["drawn"]),
        ];
        library.arrange(&HashMap::new());
        assert_eq!(library.shown, [Section::Films, Section::Series, Section::Anime]);
        assert_eq!(library.sections, [Section::Films, Section::Series, Section::Anime]);
        // The user knows better.
        let chosen = [("Animé".to_owned(), Goes::ByKind), ("Movies".to_owned(), Goes::Nowhere)];
        library.arrange(&chosen.into());
        assert_eq!(library.shown, [Section::Series]);
        assert_eq!(library.sections, [Section::Apart, Section::Series, Section::Series]);
        assert!(library.left_out(0));
    }
}
