//! What the home page shows, computed from the library.

use library::sheet::{Facts, Job};
use library::{Kind, Library, Title, sync};
use silo::events::Notice;

use crate::asked::{self, Request};
use crate::backend::Asked;
use crate::i18n::{length, tr};

#[derive(Default)]
pub struct Home {
    /// Started and not finished, last watched first.
    pub resume: Vec<usize>,
    pub recent: Vec<usize>,
    pub collections: Vec<Collection>,
    /// What is on its way or in trouble, then what just arrived.
    pub requests: Vec<Request>,
    /// Requests that the user took off the list.
    pub hidden: usize,
}

pub struct Collection {
    /// Stable when the library is read again.
    pub key: String,
    pub name: String,
    pub titles: Vec<usize>,
    /// Made on the server, and not here.
    pub server: bool,
}

/// Longest film of the "short films" line, in minutes.
const SHORT: f32 = 105.;

impl Home {
    pub fn new(library: &Library, shelves: &[sync::Collection], asked: &Asked) -> Self {
        let all = || library.titles.iter().enumerate().filter(|(i, t)| t.kind != Kind::Video && !library.left_out(*i));
        let pick = |test: &dyn Fn(&Title) -> bool, n: usize| {
            all().filter(|(_, t)| test(t)).map(|(i, _)| i).take(n).collect::<Vec<_>>()
        };
        let (requests, hidden) = read_requests(library, asked);
        Self {
            resume: library.resume.iter().copied().filter(|i| !library.left_out(*i)).take(24).collect(),
            recent: pick(&|t| t.progress == 0., 24),
            collections: collections(library, shelves),
            requests,
            hidden,
        }
    }

    /// The requests moved, and nothing else.
    pub fn hear_requests(&mut self, library: &Library, asked: &Asked) {
        (self.requests, self.hidden) = read_requests(library, asked);
    }

    /// The titles of the row at the bottom: what is started, then what is new.
    pub fn row(&self) -> Vec<usize> {
        // A series whose next episode was not started is in both: one poster cannot be in two places.
        let new = self.recent.iter().filter(|t| !self.resume.contains(t));
        self.resume.iter().chain(new).copied().collect()
    }
}

fn read_requests(library: &Library, asked: &Asked) -> (Vec<Request>, usize) {
    asked::requests(library, asked, jiff::Timestamp::now(), &jiff::tz::TimeZone::system())
}

/// The key of the collection of what was saved.
pub const LATER: &str = "wanted";

/// Those of the server, then what can be told from the library: what the user saved for later, directors, short films.
fn collections(library: &Library, shelves: &[sync::Collection]) -> Vec<Collection> {
    let mut all: Vec<Collection> = shelves
        .iter()
        .map(|c| Collection {
            key: format!("{:?}:{}", c.shelf, c.id),
            name: c.name.clone(),
            titles: c.titles.iter().filter_map(|id| library.on_silo(id)).collect(),
            server: true,
        })
        .collect();
    let pick = |key: &str, name: &str, test: &dyn Fn(&Title) -> bool| Collection {
        key: key.to_owned(),
        name: name.to_owned(),
        titles: library.titles.iter().enumerate().filter(|(_, t)| test(t)).map(|(i, _)| i).collect(),
        server: false,
    };
    let short = |t: &Title| t.kind == Kind::Film && t.minutes > 40. && t.minutes <= SHORT;
    all.push(pick(LATER, tr("À voir plus tard", "Watch later"), &|t| t.wanted));
    all.extend(directors(library));
    all.push(pick("short", tr("Moins de 1 h 45", "Under 1h 45m"), &short));
    // What is saved has its place before anything is.
    all.retain(|c| !c.titles.is_empty() || c.key == LATER);
    all
}

/// The directors with the most films.
fn directors(library: &Library) -> Vec<Collection> {
    let mut found: Vec<Collection> = Vec::new();
    for (i, t) in library.titles.iter().enumerate().take(2000).filter(|(_, t)| !t.is_series() && !t.by.is_empty()) {
        match found.iter_mut().find(|c| c.name == t.by) {
            Some(c) => c.titles.push(i),
            None => found.push(Collection {
                key: format!("by:{}", t.by),
                name: t.by.clone(),
                titles: vec![i],
                server: false,
            }),
        }
    }
    found.retain(|c| c.titles.len() > 1);
    found.sort_by_key(|c| std::cmp::Reverse(c.titles.len()));
    found.truncate(6);
    found
}

fn date(iso: &str) -> String {
    iso.parse().map_or_else(|_| iso.to_owned(), day_and_month)
}

/// `21 janvier`.
pub fn day_and_month(date: jiff::civil::Date) -> String {
    const FR: [&str; 12] = [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ];
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let month = (date.month() - 1) as usize;
    match (tr("fr", "en"), date.day()) {
        ("fr", 1) => format!("1er {}", FR[month]),
        ("fr", day) => format!("{day} {}", FR[month]),
        (_, day) => format!("{} {day}", EN[month]),
    }
}

/// What is left of what was started: `Encore 1 h 33`, or `Saison 1, épisode 4`.
pub fn left(t: &Title) -> String {
    if let Some(next) = &t.next {
        return format!("{} {}, {} {}", tr("Saison", "Season"), next.season, tr("épisode", "episode"), next.number);
    }
    let left = length(t.minutes * (1. - t.progress));
    match tr("fr", "en") {
        "fr" => format!("Encore {left}"),
        _ => format!("{left} left"),
    }
}

/// `Denis Villeneuve, 2024, 2 h 46`.
pub fn facts(t: &Title) -> String {
    let long = match t.is_series() {
        // An hour is still said in minutes for an episode.
        true if t.minutes < 1. => String::new(),
        true => format!("{} {:.0} min", tr("épisodes de", "episodes of"), t.minutes),
        false => length(t.minutes),
    };
    [t.by.clone(), if t.year > 0 { t.year.to_string() } else { String::new() }, long]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The name of a genre.
pub fn genre(name: &str) -> &str {
    if crate::i18n::french() { library::text::genre_in_french(name) } else { name }
}

/// Same, for its page: `2024, 2 h 46, drame, mystère`.
pub fn page_facts(t: &Title) -> String {
    let genres =
        t.genres.iter().take(3).map(|g| if crate::i18n::french() { genre(g).to_lowercase() } else { g.clone() });
    std::iter::once(facts(t)).chain(genres).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(", ")
}

/// Under the name of a poster: `2024`, and what people think of it.
pub fn under(t: &Title) -> String {
    let year = if t.year > 0 { t.year.to_string() } else { String::new() };
    let rating = if t.rating > 0. { decimal(t.rating) } else { String::new() };
    match (year.is_empty(), rating.is_empty()) {
        (false, false) => format!("{year}, {} {rating}", tr("noté", "rated")),
        _ => year + &rating,
    }
}

/// `8,4`.
fn decimal(value: f32) -> String {
    let text = format!("{value:.1}");
    if crate::i18n::french() { text.replace('.', ",") } else { text }
}

/// What a site gives, as it is written here: `8.4` is `8,4`, `91%` is `91 %`.
pub fn score(display: &str) -> String {
    if !crate::i18n::french() {
        return display.to_owned();
    }
    display.replace('.', ",").replace('%', "\u{a0}%")
}

/// Who made it and where from, by name.
pub fn about(t: &Title, sheet: &library::Sheet) -> Vec<(&'static str, String)> {
    let mut all: Vec<(&'static str, String)> = Vec::new();
    if t.is_series() {
        all.push((tr("Création", "Created by"), t.by.clone()));
    }
    for (job, who) in &sheet.credits {
        let name = match job {
            Job::Direction => tr("Réalisation", "Director"),
            Job::Writing => tr("Scénario", "Writer"),
            Job::Music => tr("Musique", "Music"),
            Job::Camera => tr("Image", "Camera"),
        };
        all.push((name, who.clone()));
    }
    let facts = &sheet.facts;
    all.extend([
        (
            tr("Genres", "Genres"),
            capital(&t.genres.iter().map(|g| genre(g)).collect::<Vec<_>>().join(", ").to_lowercase()),
        ),
        (tr("Sortie", "Released"), full_date(&facts.released, t.year)),
        (tr("Pays", "Country"), facts.countries.iter().map(|c| country(c)).collect::<Vec<_>>().join(", ")),
        (if t.is_series() { tr("Chaîne", "Network") } else { tr("Studio", "Studio") }, facts.studios.join(", ")),
        (tr("Titre original", "Original title"), facts.original_title.clone()),
        (tr("Âge", "Age"), t.age.clone()),
    ]);
    all.retain(|(_, value)| !value.is_empty());
    all
}

/// `21 janvier 2024`, or the year when nothing better is known.
fn full_date(iso: &str, year: u32) -> String {
    match iso.get(..4) {
        Some(y) if iso.len() == 10 => format!("{} {y}", date(iso)),
        _ if year > 0 => year.to_string(),
        _ => String::new(),
    }
}

/// The countries films come from most. The others keep their code.
fn country(code: &str) -> String {
    let (fr, en) = match code {
        "US" => ("États-Unis", "United States"),
        "GB" => ("Royaume-Uni", "United Kingdom"),
        "FR" => ("France", "France"),
        "DE" => ("Allemagne", "Germany"),
        "IT" => ("Italie", "Italy"),
        "ES" => ("Espagne", "Spain"),
        "JP" => ("Japon", "Japan"),
        "KR" => ("Corée du Sud", "South Korea"),
        "CN" => ("Chine", "China"),
        "HK" => ("Hong Kong", "Hong Kong"),
        "IN" => ("Inde", "India"),
        "CA" => ("Canada", "Canada"),
        "AU" => ("Australie", "Australia"),
        "NZ" => ("Nouvelle-Zélande", "New Zealand"),
        "BE" => ("Belgique", "Belgium"),
        "CH" => ("Suisse", "Switzerland"),
        "NL" => ("Pays-Bas", "Netherlands"),
        "DK" => ("Danemark", "Denmark"),
        "SE" => ("Suède", "Sweden"),
        "NO" => ("Norvège", "Norway"),
        "FI" => ("Finlande", "Finland"),
        "IE" => ("Irlande", "Ireland"),
        "PL" => ("Pologne", "Poland"),
        "RU" => ("Russie", "Russia"),
        "BR" => ("Brésil", "Brazil"),
        "MX" => ("Mexique", "Mexico"),
        "AR" => ("Argentine", "Argentina"),
        _ => return code.to_owned(),
    };
    tr(fr, en).to_owned()
}

/// The file of a film, by name.
pub fn details(t: &Title, facts: &Facts) -> Vec<(&'static str, String)> {
    let unknown = || tr("Inconnu", "Unknown").to_owned();
    let or_unknown = |s: String| if s.is_empty() { unknown() } else { s };
    let resolution = match facts.resolution.as_str() {
        "2160p" | "4k" | "4K" => "4K",
        other => other,
    };
    let image = [resolution, if facts.hdr { "HDR" } else { "" }];
    let image = image.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", ");
    let from = match (&t.silo, &t.file) {
        (Some(_), Some(_)) => format!("Silo, {}", tr("ce PC", "this PC")),
        (None, Some(_)) => tr("Ce PC", "This PC").to_owned(),
        _ => "Silo".to_owned(),
    };
    let none = || tr("Aucun", "None").to_owned();
    let size = if facts.size > 0. { format!("{} {}", decimal(facts.size), tr("Go", "GB")) } else { unknown() };
    let mut all = vec![
        ("Image", or_unknown(image)),
        (tr("Son", "Audio"), or_unknown(languages(&facts.sound))),
        (
            tr("Sous-titres", "Subtitles"),
            Some(languages(&facts.subtitles)).filter(|s| !s.is_empty()).unwrap_or_else(none),
        ),
        (tr("Vient de", "Source"), from),
        (tr("Taille", "Size"), size),
    ];
    if let Some(edition) = &facts.file {
        all.push((tr("Version", "Edition"), edition.clone()));
    }
    all
}

/// `Français, anglais`.
fn languages(codes: &[String]) -> String {
    let mut names: Vec<String> = Vec::new();
    for name in codes.iter().map(|code| language(code)) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    capital(&names.join(", "))
}

pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// The name of a language, from the two or three letters of a file.
pub fn language(code: &str) -> String {
    language_names(code).map_or_else(|| code.to_uppercase(), |(fr, en)| tr(fr, en).to_owned())
}

/// Whether a word in lower case is the name of the language of this code.
pub fn language_named(code: &str, word: &str) -> bool {
    language_names(code).is_some_and(|(fr, en)| fr == word || en.to_lowercase() == word)
}

fn language_names(code: &str) -> Option<(&'static str, &'static str)> {
    let (short, _) = code.split_once(['-', '_']).unwrap_or((code, ""));
    Some(match short.to_ascii_lowercase().as_str() {
        "fr" | "fra" | "fre" => ("français", "French"),
        "en" | "eng" => ("anglais", "English"),
        "es" | "spa" => ("espagnol", "Spanish"),
        "de" | "deu" | "ger" => ("allemand", "German"),
        "it" | "ita" => ("italien", "Italian"),
        "pt" | "por" => ("portugais", "Portuguese"),
        "nl" | "nld" | "dut" => ("néerlandais", "Dutch"),
        "ja" | "jpn" => ("japonais", "Japanese"),
        "ko" | "kor" => ("coréen", "Korean"),
        "zh" | "zho" | "chi" => ("chinois", "Chinese"),
        "ru" | "rus" => ("russe", "Russian"),
        "uk" | "ukr" => ("ukrainien", "Ukrainian"),
        "pl" | "pol" => ("polonais", "Polish"),
        "cs" | "ces" | "cze" => ("tchèque", "Czech"),
        "sv" | "swe" => ("suédois", "Swedish"),
        "no" | "nor" | "nob" => ("norvégien", "Norwegian"),
        "da" | "dan" => ("danois", "Danish"),
        "fi" | "fin" => ("finnois", "Finnish"),
        "is" | "isl" | "ice" => ("islandais", "Icelandic"),
        "tr" | "tur" => ("turc", "Turkish"),
        "ar" | "ara" => ("arabe", "Arabic"),
        "he" | "heb" => ("hébreu", "Hebrew"),
        "hi" | "hin" => ("hindi", "Hindi"),
        "th" | "tha" => ("thaï", "Thai"),
        "vi" | "vie" => ("vietnamien", "Vietnamese"),
        "el" | "ell" | "gre" => ("grec", "Greek"),
        "hu" | "hun" => ("hongrois", "Hungarian"),
        "ro" | "ron" | "rum" => ("roumain", "Romanian"),
        "br" | "bre" => ("breton", "Breton"),
        _ => return None,
    })
}

/// What the desktop says of something that came: a title and a line. None for what the app has no words for.
pub fn notice(notice: &Notice, known: Option<String>) -> Option<(String, String)> {
    let title = known.or_else(|| notice.reason_flags.title.clone()).or_else(|| notice.series_title.clone())?;
    let line = match notice.r#type.as_str() {
        "request.fulfilled" | "watchlist.available" => tr("À voir maintenant", "Ready to watch").to_owned(),
        "request.approved" => tr("Demande acceptée", "Request approved").to_owned(),
        "request.declined" => tr("Demande refusée", "Request declined").to_owned(),
        "episode.available" => {
            let (season, number) = (notice.season_number?, notice.episode_number?);
            let place = format!("{} {season}, {} {number}", tr("Saison", "Season"), tr("épisode", "episode"));
            match notice.episode_title.as_deref().filter(|name| !name.is_empty()) {
                Some(name) => format!("{place}, {name}"),
                None => place,
            }
        }
        _ => return None,
    };
    Some((title, line))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_came_is_said_in_words() {
        let mut came = Notice { r#type: "episode.available".into(), ..Default::default() };
        (came.series_title, came.season_number, came.episode_number) = (Some("Phare".into()), Some(2), Some(3));
        assert_eq!(notice(&came, None).unwrap(), ("Phare".into(), "Saison 2, épisode 3".into()));
        came.r#type = "webhook.auto_disabled".into();
        assert_eq!(notice(&came, None), None);
    }
}
