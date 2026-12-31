//! Sample content for working on the screens: the titles of a folder, or thousands of invented ones.
//! Keep that folder out of git unless its artwork may be shared.

use std::io;
use std::path::Path;

use serde::Deserialize;
use silo::types::{WatchTrickplay, WatchTrickplaySheet};

use crate::model::{Art, Kind, Library, Next, Scene, Title};
use crate::sheet::{Episode, Member, Season, SeasonState, Sheet};

#[derive(Deserialize)]
struct Sample {
    titles: Vec<SampleTitle>,
    cast: Vec<SampleCast>,
    episodes: Vec<SampleEpisode>,
}

#[derive(Deserialize)]
struct SampleTitle {
    id: String,
    series: bool,
    title: String,
    by: String,
    year: u32,
    minutes: f32,
    progress: f32,
    overview: String,
    logo_width: u32,
    clip: Option<String>,
    scenes: Vec<SampleScene>,
    #[serde(default)]
    genres: Vec<String>,
}

#[derive(Deserialize)]
struct SampleScene {
    image: String,
    at: f32,
}

#[derive(Deserialize)]
struct SampleCast {
    title: String,
    person: String,
    name: String,
    role: String,
}

#[derive(Deserialize)]
struct SampleEpisode {
    title: String,
    season: u32,
    number: u32,
    name: String,
    image: String,
}

/// Reads `img/sample.json` under `root`.
pub fn load(root: &Path) -> io::Result<Library> {
    let sample: Sample = serde_json::from_slice(&std::fs::read(root.join("img/sample.json"))?)?;
    let file = |name: String| Some(Art::File(root.join(name)));
    let titles = sample.titles.into_iter().map(|t| Title {
        kind: if t.series { Kind::Series } else { Kind::Film },
        folded: Title::fold(&t.title, &t.by),
        poster: file(format!("img/p-{}.jpg", t.id)),
        backdrop: file(format!("img/f-{}.jpg", t.id)),
        logo: (t.logo_width > 0).then(|| Art::File(root.join(format!("img/l-{}.png", t.id)))),
        scenes: t.scenes.into_iter().map(|s| Scene { image: Art::File(root.join(s.image)), at: s.at }).collect(),
        here: t.clip.is_some(),
        file: t.clip.map(|c| root.join(c)),
        silo: None,
        next: None,
        wanted: false,
        liked: false,
        seen: false,
        genres: t.genres,
        rating: 0.,
        age: String::new(),
        rated: 0,
        added: String::new(),
        id: t.id,
        title: t.title,
        by: t.by,
        year: t.year,
        minutes: t.minutes,
        progress: t.progress,
        overview: t.overview,
    });
    let mut library = Library::new(titles.collect());
    library.resume = library.started();
    let tiles = root.join("img/tos-sprite.jpg");
    if let Some(film) = library.titles.iter().find(|t| t.id == "tos" && tiles.exists()) {
        let count = 120;
        let trickplay = WatchTrickplay {
            interval_ms: (film.minutes * 60_000.) as u32 / count,
            sheets: vec![WatchTrickplaySheet { index: 0, url: tiles.to_string_lossy().into_owned() }],
            thumbnail_count: count,
            thumbnail_width: 240,
            thumbnail_height: 100,
            tile_columns: 12,
            tile_rows: 10,
        };
        library.tiles.insert(film.id.clone(), trickplay);
    }
    for t in &library.titles {
        let mut sheet = Sheet { id: t.id.clone(), scenes: t.scenes.clone(), read: true, ..Default::default() };
        sheet.facts.resolution = "1080p".into();
        for language in ["fr", "en"] {
            sheet.facts.sound.push(language.into());
            sheet.facts.subtitles.push(language.into());
        }
        library.sheets.insert(t.id.clone(), sheet);
    }
    for c in sample.cast {
        let photo = file(format!("img/c/{}.jpg", c.person));
        if let Some(sheet) = library.sheets.get_mut(&c.title) {
            sheet.cast.push(Member {
                id: c.person,
                name: c.name,
                role: c.role,
                photo,
                tmdb: String::new(),
                imdb: String::new(),
            });
        }
    }
    for e in sample.episodes {
        let image = file(e.image);
        if e.number == 4
            && let Some(title) = library.titles.iter_mut().find(|t| t.id == e.title && t.progress > 0.)
        {
            title.next = Some(Next { id: format!("{}-4", e.title), season: e.season, number: 4, minutes: 0. });
        }
        let Some(sheet) = library.sheets.get_mut(&e.title) else { continue };
        if sheet.seasons.is_empty() {
            let state = |n| if n == e.season { SeasonState::Here } else { SeasonState::Missing };
            sheet.seasons = (1..=3).map(|number| Season { number, state: state(number) }).collect();
        }
        sheet.episodes.push(Episode {
            id: format!("{}-{}", e.title, e.number),
            season: e.season,
            number: e.number,
            name: e.name,
            image,
            minutes: 60.,
            progress: 0.,
            seen: false,
        });
    }
    Ok(library)
}

/// Repeats `library` up to `count` titles, to measure scrolling and memory. Each copy reads its artwork through its own
/// link to `root` in `links`, so nothing is shared and every poster is decoded again.
pub fn grow(library: Library, count: usize, root: &Path, links: &Path) -> io::Result<Library> {
    let base = library.titles;
    std::fs::create_dir_all(links)?;
    let mut titles = Vec::with_capacity(count);
    for (i, title) in base.iter().cycle().take(count).enumerate() {
        let mut title = title.clone();
        let copy = i / base.len().max(1);
        if copy > 0 {
            let link = links.join(copy.to_string());
            if i % base.len() == 0 && !link.exists() {
                std::os::unix::fs::symlink(root, &link)?;
            }
            let moved = |art: &mut Art| {
                if let Art::File(path) = art
                    && let Ok(rest) = path.strip_prefix(root)
                {
                    *path = link.join(rest);
                }
            };
            title.poster.iter_mut().chain(&mut title.backdrop).chain(&mut title.logo).for_each(moved);
            title.id = format!("{}-{i}", title.id);
            title.title = format!("{} {i}", title.title);
            title.folded = Title::fold(&title.title, &title.by);
            title.progress = 0.;
        }
        titles.push(title);
    }
    let mut grown = Library::new(titles);
    grown.resume = grown.started();
    grown.sheets = library.sheets;
    Ok(grown)
}
