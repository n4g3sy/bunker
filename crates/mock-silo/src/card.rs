//! The JSON shapes of titles, episodes and people, with the field names of the contract.

use serde_json::{Value, json};

use crate::art::{self, ArtKind};
use crate::data::{Kind, Node, Season, Title, episode_id, season_id};
use crate::page::Params;
use crate::problem::Problem;
use crate::state::{App, ProfileData, stamp};

/// Removes `null` members: the server leaves absent values out.
pub(crate) fn compact(mut value: Value) -> Value {
    match &mut value {
        Value::Object(map) => {
            map.retain(|_, v| !v.is_null());
            for v in map.values_mut() {
                *v = compact(v.take());
            }
        }
        Value::Array(items) => {
            for v in items {
                *v = compact(v.take());
            }
        }
        _ => {}
    }
    value
}

/// The artwork widths a request asked for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sizes {
    poster: u32,
    backdrop: u32,
    logo: u32,
    still: u32,
    photo: u32,
}

impl Sizes {
    pub fn from_params(params: &Params) -> Result<Self, Problem> {
        let named = params.get("image_size");
        if named.is_some_and(|s| !["small", "medium", "large", "original"].contains(&s)) {
            return Err(Problem::validation(
                "query.image_size",
                "invalid",
                "image_size must be small, medium, large or original.",
            ));
        }
        let slot = |name: &str, kind: ArtKind| -> Result<u32, Problem> {
            match params.number(name)? {
                None => Ok(kind.named(named.unwrap_or("medium"))),
                Some(w @ 1..=7680) => Ok(kind.rung(u32::try_from(w).unwrap_or(7680))),
                Some(_) => {
                    Err(Problem::validation(&format!("query.{name}"), "out_of_range", "A width runs from 1 to 7680."))
                }
            }
        };
        Ok(Self {
            poster: slot("poster_width", ArtKind::Poster)?,
            backdrop: slot("backdrop_width", ArtKind::Backdrop)?,
            logo: slot("logo_width", ArtKind::Logo)?,
            still: slot("still_width", ArtKind::Still)?,
            photo: slot("photo_width", ArtKind::Photo)?,
        })
    }

    pub fn poster(&self) -> u32 {
        self.poster
    }

    pub fn backdrop(&self) -> u32 {
        self.backdrop
    }
}

/// Writes `{prefix}_url` and `{prefix}_thumbhash` into an object.
fn picture(app: &App, into: &mut Value, prefix: &str, kind: ArtKind, id: &str, width: u32) {
    into[format!("{prefix}_url")] = json!(art::url(kind, id, width));
    if kind != ArtKind::Logo {
        into[format!("{prefix}_thumbhash")] = json!(app.art.thumbhash(kind, id));
    }
}

fn release_date(title: &Title) -> Option<String> {
    let seed = art::hash(&title.id);
    title.year.map(|y| format!("{y}-{:02}-{:02}", 1 + seed % 12, 1 + (seed >> 8) % 28))
}

/// `(watched, total)` episodes of a series or one of its seasons.
fn watched_count(data: &ProfileData, title: &Title, only: Option<u32>) -> (usize, usize) {
    title.episodes().filter(|(s, _)| only.is_none_or(|n| n == s.number)).fold((0, 0), |(watched, total), (s, n)| {
        let done = data.progress.get(&episode_id(title, s.number, n)).is_some_and(|p| p.completed);
        (watched + usize::from(done), total + 1)
    })
}

/// `WatchRollup`: the watch state of a title, season or episode.
fn rollup(data: &ProfileData, node: Node<'_>) -> Value {
    let progress = data.progress.get(&node.id());
    let (watched, total) = match node {
        Node::Title(t) if t.kind == Kind::Series => watched_count(data, t, None),
        Node::Season(t, s) => watched_count(data, t, Some(s.number)),
        _ => (usize::from(progress.is_some_and(|p| p.completed)), 1),
    };
    let position = progress.filter(|p| !p.completed && p.position > 0.0);
    compact(json!({
        "in_progress_count": usize::from(position.is_some()),
        "is_in_progress": position.is_some(),
        "played": total > 0 && watched == total,
        "watched_count": watched,
        "unplayed_count": total - watched,
        "position_seconds": position.map(|p| p.position),
        "duration_seconds": position.map(|p| p.duration),
    }))
}

fn user_state(data: &ProfileData, node: Node<'_>) -> Value {
    let id = node.id();
    let state = rollup(data, node);
    let mut out = json!({
        "in_watchlist": data.watchlist.contains_key(&id),
        "is_favorite": data.favorites.contains_key(&id),
        "not_interested": false,
        "played": state["played"],
    });
    if matches!(node.kind(), "series" | "season") {
        out["watched_count"] = state["watched_count"].clone();
        out["unplayed_count"] = state["unplayed_count"].clone();
    }
    out
}

/// `CatalogItem`, the card of walls, rows and lists.
pub(crate) fn item(app: &App, data: &ProfileData, node: Node<'_>, sizes: Sizes) -> Value {
    let title = node.title();
    let id = node.id();
    let progress = data.progress.get(&id);
    let is_episode = matches!(node, Node::Episode(..));
    let has_file = node.file_id().is_some();
    let mut card = json!({
        "content_id": id,
        "type": node.kind(),
        "title": title.title,
        "genres": title.genres,
        "status": "matched",
        "year": title.year,
        "overview": (!title.overview.is_empty()).then_some(&title.overview),
        "runtime": title.minutes,
        "duration_seconds": has_file.then(|| app.duration_of(node)),
        "rating_imdb": title.rating,
        "rating_tmdb": title.rating,
        "content_rating": title.age,
        "added_at": stamp(title.added_at),
        "release_date": release_date(title),
        "tmdb_id": title.tmdb_id.to_string(),
        "imdb_id": format!("tt{:07}", title.tmdb_id),
        "show_status": title.show_status,
        "position_seconds": progress.filter(|p| !p.completed).map(|p| p.position),
        "progress_updated_at": progress.map(|p| stamp(p.updated_at)),
        "user_state": user_state(data, node),
    });
    if title.art {
        picture(app, &mut card, "poster", ArtKind::Poster, &title.id, sizes.poster);
        picture(app, &mut card, "backdrop", ArtKind::Backdrop, &title.id, sizes.backdrop);
        card["logo_url"] = json!(art::url(ArtKind::Logo, &title.id, sizes.logo));
    }
    if let Node::Episode(_, season, number) = node {
        card["title"] = json!(season.episodes[number as usize - 1]);
        card["series_id"] = json!(title.id);
        card["series_title"] = json!(title.title);
        card["season_number"] = json!(season.number);
        card["episode_number"] = json!(number);
        card["overview"] = json!(episode_overview(&id));
    }
    if is_episode && title.art {
        card["poster_is_episode_still"] = json!(false);
        card["backdrop_is_episode_still"] = json!(false);
        picture(app, &mut card, "series_poster", ArtKind::Poster, &title.id, sizes.poster);
        picture(app, &mut card, "series_backdrop", ArtKind::Backdrop, &title.id, sizes.backdrop);
        let season = season_id(title, card["season_number"].as_u64().unwrap_or(1) as u32);
        picture(app, &mut card, "season_poster", ArtKind::Poster, &season, sizes.poster);
    }
    compact(card)
}

const OPENINGS: [&str; 6] = [
    "Une découverte oblige l'équipe à revoir tout ce qu'elle tenait pour acquis.",
    "Un visiteur inattendu arrive au plus mauvais moment.",
    "Une vieille promesse refait surface.",
    "La nuit s'annonce longue et les nerfs lâchent.",
    "Il manque une page au registre, et quelqu'un sait laquelle.",
    "Ce qui devait être une formalité tourne à l'affrontement.",
];
const ENDINGS: [&str; 5] = [
    "",
    " Personne ne sortira indemne de la discussion.",
    " Pendant ce temps, à l'arrière, on règle des comptes plus anciens.",
    " La réponse se trouvait sous leurs yeux depuis le début.",
    " Au matin, rien n'est à sa place : ni les objets, ni les alliances, ni même les souvenirs que chacun croyait partager avec les autres depuis des années.",
];

fn episode_overview(id: &str) -> String {
    let seed = art::hash(id);
    format!("{}{}", OPENINGS[(seed % 6) as usize], ENDINGS[((seed >> 8) % 5) as usize])
}

/// Subtitle files the mock offers for every video, one per language.
pub(crate) const SUBTITLE_LANGUAGES: [(&str, &str); 2] = [("fre", "Français"), ("eng", "English")];

fn markers(duration: f64) -> (Value, Value) {
    // Short, so that the two test files of two minutes have both.
    (
        json!({ "start": 5.0, "end": 20.0f64.min(duration) }),
        json!({ "start": (duration - 15.0).max(0.0), "end": duration }),
    )
}

/// Chapters for most films, half of them with pictures: clients must handle all three cases.
fn chapters(app: &App, node: Node<'_>, duration: f64) -> Vec<Value> {
    let title = node.title();
    let pictured = title.index.is_multiple_of(2);
    if node.kind() != "movie" || title.index % 4 == 3 {
        return Vec::new();
    }
    let step = duration / 8.0;
    (0..8_u32)
        .map(|i| {
            let mut chapter = json!({
                "index": i,
                "title": format!("Chapitre {}", i + 1),
                "source": "embedded",
                "start_seconds": f64::from(i) * step,
                "end_seconds": f64::from(i + 1) * step,
            });
            if pictured {
                let id = format!("{}:chapter:{i}", title.id);
                picture(app, &mut chapter, "thumbnail", ArtKind::Still, &id, 500);
            }
            chapter
        })
        .collect()
}

/// `FileVersion`: the one file of a film or an episode.
pub(crate) fn version(app: &App, node: Node<'_>) -> Option<Value> {
    let file_id = node.file_id()?;
    let name = node.media_name();
    let duration = app.duration_of(node);
    let size = app.media.size(name);
    let hevc = name.contains("hevc");
    let (intro, credits) = markers(duration);
    let is_episode = matches!(node, Node::Episode(..));
    let subtitles: Vec<Value> = (0..)
        .zip(SUBTITLE_LANGUAGES)
        .map(|(index, (language, label)): (u32, _)| {
            json!({
                "index": index,
                "codec": "subrip",
                "language": language,
                "title": label,
                "file_name": format!("{}.{language}.srt", node.id().replace(':', "-")),
                "external": true,
                "default": false,
                "forced": false,
                "hearing_impaired": false,
            })
        })
        .collect();
    let sounds: Vec<Value> = ["en", "fr"]
        .iter()
        .take(app.media.sounds(name))
        .enumerate()
        .map(|(index, language)| {
            json!({ "codec": "aac", "language": language, "channels": 2, "layout": "stereo", "default": index == 0 })
        })
        .collect();
    let bitrate = (size as f64 * 8.0 / duration.max(1.0) / 1000.0) as u64;
    Some(compact(json!({
        "file_id": file_id,
        "file_name": format!("{}.mkv", node.id().replace(':', "-")),
        "container": "mkv",
        "codec_video": if hevc { "hevc" } else { "h264" },
        "codec_audio": if sounds.is_empty() { "" } else { "aac" },
        "resolution": "2160p",
        "hdr": false,
        "duration": duration.round() as u64,
        "bitrate": bitrate,
        "file_size": size,
        "added_at": stamp(node.title().added_at),
        "audio_tracks": sounds,
        "video_tracks": [{
            "codec": if hevc { "hevc" } else { "h264" },
            "profile": if hevc { "Main 10" } else { "High" },
            "bit_depth": if hevc { 10 } else { 8 },
            "width": 3840,
            "height": 2160,
            "frame_rate": "24/1",
            "pixel_format": if hevc { "yuv420p10le" } else { "yuv420p" },
            "interlaced": false,
            "dv_bl_compat_id_present": false,
            "dv_config_present": false,
        }],
        "subtitle_tracks": subtitles,
        "chapters": chapters(app, node, duration),
        "intro": is_episode.then_some(intro),
        "credits": credits,
    })))
}

fn cast(app: &App, title: &Title, sizes: Sizes) -> Vec<Value> {
    (0_u32..)
        .zip(&title.cast)
        .filter_map(|(order, (person, character))| {
            let person = app.catalog.person(person)?;
            let mut credit = json!({
                "person_id": person.id,
                "name": person.name,
                "character": character,
                "order": order,
            });
            picture(app, &mut credit, "photo", ArtKind::Photo, &person.id, sizes.photo);
            Some(credit)
        })
        .collect()
}

const STUDIOS: [&str; 5] =
    ["Atelier du Môle", "Films de la Digue", "Trois Lampions", "Studio Boréal", "Canal des Dames"];

/// `CatalogRating`: what each site says, around the one of the fixtures.
fn ratings(title: &Title, score: f64) -> Vec<Value> {
    let seed = art::hash(&title.id);
    let near = |shift: u32| (score * 10.0 + ((seed >> shift) % 17) as f64 - 8.0).clamp(5.0, 99.0).round();
    let share = |source: &str, name: &str, score: f64| json!({ "source": source, "name": name, "score": score, "display": format!("{score}%") });
    vec![
        json!({ "source": "imdb", "name": "IMDb", "score": score * 10.0, "display": format!("{score:.1}") }),
        share("tmdb", "TMDB", near(8)),
        share("rt_critic", "Rotten Tomatoes", near(16)),
    ]
}

/// `CatalogItemDetail`, the title page.
pub(crate) fn detail(app: &App, data: &ProfileData, node: Node<'_>, sizes: Sizes) -> Value {
    let title = node.title();
    let mut out = item(app, data, node, sizes);
    let version = version(app, node);
    let crew: Vec<Value> = title
        .director
        .as_deref()
        .and_then(|id| app.catalog.person(id))
        .map(|p| {
            let mut credit = json!({ "person_id": p.id, "name": p.name, "job": "Director" });
            picture(app, &mut credit, "photo", ArtKind::Photo, &p.id, sizes.photo);
            credit
        })
        .into_iter()
        .collect();
    let subtitles: Vec<Value> = version
        .iter()
        .flat_map(|_| SUBTITLE_LANGUAGES)
        .map(|(language, label)| {
            json!({
                "language": language,
                "title": label,
                "codec": "subrip",
                "source": "external",
                "forced": false,
                "hearing_impaired": false,
            })
        })
        .collect();
    let ratings: Vec<Value> = title.rating.map(|score| ratings(title, score)).unwrap_or_default();
    out["cast"] = Value::Array(cast(app, title, sizes));
    out["crew"] = Value::Array(crew);
    out["ratings"] = Value::Array(ratings);
    out["subtitles"] = Value::Array(subtitles);
    out["user_rating"] = json!(data.ratings.get(&title.id).map(|r| r.0));
    let seed = art::hash(&title.id);
    if title.kind == Kind::Series {
        out["networks"] = json!([STUDIOS[seed as usize % STUDIOS.len()]]);
    } else {
        out["studios"] = json!([STUDIOS[seed as usize % STUDIOS.len()]]);
    }
    out["countries"] = json!(["FR"]);
    if !seed.is_multiple_of(3) {
        out["videos"] =
            json!([{ "kind": "Trailer", "site": "YouTube", "site_key": "R6MlUcmOul8", "is_official": true }]);
    }
    if let Some(version) = &version {
        out["intro"] = version["intro"].clone();
        out["credits"] = version["credits"].clone();
    }
    out["versions"] = Value::Array(version.into_iter().collect());
    out["user_data"] = rollup(data, node);
    if let Some(original) = &title.original_title {
        out["original_title"] = json!(original);
    }
    if let Some(tagline) = &title.tagline {
        out["tagline"] = json!(tagline);
    }
    if let Node::Title(t) = node
        && t.kind == Kind::Series
    {
        out["season_count"] = json!(t.server_seasons().count());
        out["episode_count"] = json!(t.episodes().count());
    }
    compact(out)
}

/// `Season`, a row of `/catalog/series/{id}/seasons`.
pub(crate) fn season(app: &App, data: &ProfileData, title: &Title, season: &Season, sizes: Sizes) -> Value {
    let id = season_id(title, season.number);
    let count = season.episodes.len();
    let mut out = json!({
        "content_id": id,
        "season_number": season.number,
        "title": format!("Saison {}", season.number),
        "episode_count": count,
        "availability": { "have": count, "total": count },
        "user_data": rollup(data, Node::Season(title, season)),
    });
    if title.art {
        picture(app, &mut out, "poster", ArtKind::Poster, &id, sizes.poster);
    }
    compact(out)
}

/// `Episode`, a row of `/catalog/items/{id}/episodes`.
pub(crate) fn episode(app: &App, data: &ProfileData, node: Node<'_>, sizes: Sizes) -> Option<Value> {
    let Node::Episode(title, season, number) = node else {
        return None;
    };
    let id = node.id();
    let version = version(app, node)?;
    let year = title.year.unwrap_or(2020) + season.number as u16 - 1;
    let mut out = json!({
        "content_id": id,
        "season_number": season.number,
        "episode_number": number,
        "title": season.episodes[number as usize - 1],
        "overview": episode_overview(&id),
        "runtime": title.minutes,
        "air_date": format!("{year}-{:02}-{:02}", 1 + number / 4, 1 + (number * 7) % 28),
        "files": [{
            "file_id": version["file_id"],
            "file_size": version["file_size"],
            "hdr": false,
            "codec_video": version["codec_video"],
            "container": "mkv",
            "resolution": "2160p",
        }],
        "user_data": rollup(data, node),
    });
    if title.art {
        picture(app, &mut out, "still", ArtKind::Still, &id, sizes.still);
        out["still_is_episode_still"] = json!(true);
    }
    Some(compact(out))
}

/// `Person`.
pub(crate) fn person(app: &App, id: &str) -> Option<Value> {
    let person = app.catalog.person(id)?;
    let mut out = json!({
        "id": person.id,
        "name": person.name,
        "bio": (!person.bio.is_empty()).then_some(&person.bio),
        "birth_date": person.born,
        "death_date": person.died,
        "birthplace": person.place,
    });
    picture(app, &mut out, "photo", ArtKind::Photo, &person.id, 500);
    Some(compact(out))
}
