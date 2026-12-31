//! What the names of files and folders say.
//!
//! The rule, conservative on purpose (a wrong title is worse than none). A film is recognised when its name has a clean
//! title followed by a year and nothing but release tags; or it is alone in a folder named `Title (Year)`; or its name
//! says where the release comes from (BluRay, WEB-DL…); or it is alone in a folder named like it. Camera, recorder and
//! dated names are never films. An episode needs a number (`S01E02`, `1x02`, or a leading number in a season folder)
//! and a series name, from the file or its folder.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::text::fold;
use crate::{Episode, Kind, Work};

/// Where a file is, as far as names go.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Place<'a> {
    /// The file name without its extension.
    pub stem: &'a str,
    /// Its folder, unless that is one the user chose: that name was not given to say what the files are.
    pub folder: Option<&'a str>,
    /// The folder above, chosen or not: the series, when `folder` is a season.
    pub above: Option<&'a str>,
    /// No other video in the folder.
    pub alone: bool,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Guess {
    /// The title is empty when the name says nothing sure; identifiers may still be there.
    pub work: Work,
    pub episode: Option<Episode>,
}

pub(crate) fn guess(place: Place<'_>) -> Guess {
    let file = Name::read(place.stem);
    let season = place.folder.and_then(season_of);
    if let Some((at, len, marker)) = file.marker() {
        return episode(&place, &file, at, len, marker, season);
    }
    if let Some(season) = season {
        return match leading_number(&file) {
            Some((number, after)) => {
                let marker = Marker { season, first: number, last: None };
                episode(&place, &file, 0, after, marker, Some(season))
            }
            None => Guess { work: Work { kind: Kind::Series, ..Work::default() }, episode: None },
        };
    }
    film(&place, &file)
}

/// The number of a season folder: `Season 01`, `Saison 1`, `S01`, `Specials`.
pub(crate) fn season_of(folder: &str) -> Option<u32> {
    let low = folder.trim().to_lowercase();
    if low == "specials" || low == "special" {
        return Some(0);
    }
    let rest = ["season", "saison", "staffel", "temporada", "series", "s"].iter().find_map(|p| low.strip_prefix(p))?;
    let digits = rest.trim_start_matches([' ', '.', '_', '-']);
    number(digits, 1, 2)
}

/// A film or series folder, as a title and a year.
pub(crate) fn folder_work(folder: &str) -> Work {
    let mut name = Name::read(folder);
    // A season pack is named after its series, up to the season.
    let cut = (1..name.tokens.len()).find(|&i| {
        let low = &name.tokens[i].low;
        season_of(low).is_some() && low != "special"
            || matches!(low.as_str(), "season" | "saison" | "integrale" | "intégrale" | "complete")
    });
    if let Some(cut) = cut {
        name.tokens.truncate(cut);
    }
    let title = Title::read(&name.tokens);
    let mut work = Work { tmdb: name.tmdb, imdb: name.imdb.clone(), ..Work::default() };
    if title.is_clean() && !is_personal(folder) {
        (work.title, work.year) = (title.text, title.year);
    }
    work
}

fn film(place: &Place<'_>, file: &Name) -> Guess {
    let folder = place.folder.filter(|_| place.alone);
    let folder_name = folder.map(Name::read);
    let folder_title = folder_name.as_ref().map(|n| Title::read(&n.tokens)).filter(Title::is_clean);
    let title = Title::read(&file.tokens);
    let personal = is_personal(place.stem);
    let clean = !personal && title.is_clean();
    let same = |other: &Title| fold(&other.text) == fold(&title.text);

    let mut work = Work { tmdb: file.tmdb, imdb: file.imdb.clone(), ..Work::default() };
    if let Some(name) = &folder_name {
        work.tmdb = work.tmdb.or(name.tmdb);
        work.imdb = work.imdb.or_else(|| name.imdb.clone());
    }
    let identified = work.tmdb.is_some() || work.imdb.is_some();

    let found = if clean && title.year.is_some() {
        // The folder's spelling is the one a person chose.
        let spelled = folder_title.as_ref().filter(|f| same(f)).map(|f| f.text.clone());
        Some((spelled.unwrap_or_else(|| title.text.clone()), title.year))
    } else if let Some(f) = folder_title.as_ref().filter(|f| !personal && f.in_brackets) {
        Some((f.text.clone(), f.year))
    } else if clean && (title.from_release || identified) {
        Some((title.text.clone(), None))
    } else {
        folder_title.as_ref().filter(|f| clean && same(f)).map(|f| (f.text.clone(), f.year))
    };
    if let Some((title, year)) = found {
        (work.title, work.year) = (title, year);
    }
    Guess { work, episode: None }
}

fn episode(place: &Place<'_>, file: &Name, at: usize, len: usize, marker: Marker, season: Option<u32>) -> Guess {
    let folder = if season.is_some() { place.above } else { place.folder };
    let from_folder = folder.map(folder_work).unwrap_or_default();
    let before = Title::read(&file.tokens[..at]);
    let prefix = before.is_clean().then_some(before);

    let mut work = Work { kind: Kind::Series, ..Work::default() };
    let folder_known = !from_folder.title.is_empty();
    match prefix {
        // Under a season folder, the series folder is what media managers go by.
        Some(p) if !folder_known || (season.is_none() && fold(&p.text) != fold(&from_folder.title)) => {
            (work.title, work.year) = (p.text, p.year);
        }
        p => {
            work.title = from_folder.title.clone();
            work.year = from_folder.year.or_else(|| p.and_then(|p| p.year));
        }
    }
    work.tmdb = from_folder.tmdb.or(file.tmdb);
    work.imdb = from_folder.imdb.or_else(|| file.imdb.clone());

    let rest = &file.tokens[(at + len).min(file.tokens.len())..];
    let mut end = rest.iter().position(|t| is_release(&t.low)).unwrap_or(rest.len());
    while rest[..end].last().is_some_and(Token::is_noise) {
        end -= 1;
    }
    let title = joined(&rest[..end]);
    let title = if title.chars().any(char::is_alphabetic) { title } else { String::new() };
    let episode =
        Episode { season: marker.season, number: marker.first, last: marker.last, title, overview: String::new() };
    Guess { work, episode: Some(episode) }
}

/// In a season folder: `02`, `02 - Title`, `E02`, `Episode 2`.
fn leading_number(name: &Name) -> Option<(u32, usize)> {
    let first = name.tokens.first()?;
    if matches!(first.low.as_str(), "episode" | "épisode" | "ep" | "e") {
        return Some((number(&name.tokens.get(1)?.low, 1, 3)?, 2));
    }
    let digits = ["ep", "e"].iter().find_map(|p| first.low.strip_prefix(p)).unwrap_or(&first.low);
    Some((number(digits, 1, 3)?, 1))
}

/// Only digits, between `min` and `max` of them.
fn number(text: &str, min: usize, max: usize) -> Option<u32> {
    let fits = (min..=max).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
    fits.then(|| text.parse().ok()).flatten()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Marker {
    season: u32,
    first: u32,
    last: Option<u32>,
}

/// `s01e02`, `s01e01e02`, `s01e01-e02`, `1x02`.
fn marker_in(low: &str) -> Option<Marker> {
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let take = |text: &mut &str, min: usize, max: usize| {
        let n = digits(text);
        let value = number(&text[..n], min, max)?;
        *text = &text[n..];
        Some(value)
    };
    let mut rest = low;
    if let Some(after) = rest.strip_prefix('s') {
        rest = after;
        let season = take(&mut rest, 1, 2)?;
        rest = rest.strip_prefix('e')?;
        let first = take(&mut rest, 1, 3)?;
        let mut last = None;
        while !rest.is_empty() {
            let after = rest.strip_prefix('-').unwrap_or(rest);
            rest = after.strip_prefix('e').unwrap_or(after);
            last = Some(take(&mut rest, 1, 3)?);
        }
        return Some(Marker { season, first, last });
    }
    let season = take(&mut rest, 1, 2)?;
    rest = rest.strip_prefix('x')?;
    let first = take(&mut rest, 2, 3)?;
    let mut last = None;
    if let Some(after) = rest.strip_prefix('-') {
        rest = after.split_once('x').map_or(after, |(_, n)| n);
        last = Some(take(&mut rest, 2, 3)?);
    }
    rest.is_empty().then_some(Marker { season, first, last })
}

#[derive(Clone, Debug)]
struct Token {
    text: String,
    /// Lower case, without the punctuation around.
    low: String,
    /// A year written between brackets.
    bracket_year: Option<u16>,
}

impl Token {
    fn new(text: &str) -> Self {
        let low = text.trim_matches(['(', ')', ',', ';', '!']).to_lowercase();
        Self { text: text.to_owned(), low, bracket_year: None }
    }

    fn is_noise(&self) -> bool {
        is_release(&self.low) || is_tag(&self.low)
    }
}

/// Words that only releases have: they end a title wherever they are.
fn is_release(low: &str) -> bool {
    let resolution = matches!(low, "480p" | "576p" | "720p" | "1080p" | "1080i" | "2160p" | "4320p")
        || low.split_once('x').is_some_and(|(w, h)| number(w, 3, 4).is_some() && number(h, 3, 4).is_some());
    let codec = matches!(low, "x264" | "x265" | "h264" | "h265" | "hevc" | "xvid" | "divx" | "av1");
    resolution || codec || is_origin(low)
}

fn is_origin(low: &str) -> bool {
    matches!(
        low,
        "bluray"
            | "blu-ray"
            | "bdrip"
            | "brrip"
            | "bdremux"
            | "webrip"
            | "web-dl"
            | "webdl"
            | "hdtv"
            | "dvdrip"
            | "dvdscr"
            | "hdrip"
            | "uhdrip"
            | "remux"
            | "camrip"
    )
}

/// Tags that are also words of titles: they only count after a year or an episode number.
fn is_tag(low: &str) -> bool {
    const TAGS: &[&str] = &[
        "multi",
        "vf",
        "vff",
        "vfq",
        "vfi",
        "vo",
        "vost",
        "vostfr",
        "subfrench",
        "french",
        "truefrench",
        "english",
        "eng",
        "fre",
        "fr",
        "en",
        "extended",
        "uncut",
        "unrated",
        "remastered",
        "proper",
        "repack",
        "imax",
        "hdr",
        "hdr10",
        "dv",
        "dual",
        "3d",
        "sbs",
        "aac",
        "ac3",
        "eac3",
        "dts",
        "dts-hd",
        "ddp",
        "dd5",
        "ddp5",
        "atmos",
        "truehd",
        "flac",
        "10bit",
        "8bit",
        "uhd",
        "4k",
        "fullhd",
        "hd",
        "sd",
        "web",
        "edition",
        "theatrical",
        "internal",
        "limited",
        "directors",
        "director's",
        "cd1",
        "cd2",
        "disc1",
        "disc2",
    ];
    TAGS.contains(&low)
}

fn latest_year() -> u16 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    // Films are sometimes dated a year ahead.
    1971 + (since.as_secs() / 31_556_952) as u16
}

fn year_of(low: &str) -> Option<u16> {
    let year = number(low, 4, 4)? as u16;
    (1888..=latest_year()).contains(&year).then_some(year)
}

/// A file or folder name cut into words.
struct Name {
    tokens: Vec<Token>,
    tmdb: Option<u64>,
    imdb: Option<String>,
}

impl Name {
    fn read(name: &str) -> Self {
        let (mut tmdb, mut imdb) = (None, None);
        let mut text = String::with_capacity(name.len());
        // Square and curly brackets hold identifiers, release groups and tags: never a part of the title.
        let mut rest = name;
        while let Some(open) = rest.find(['[', '{']) {
            let Some(len) = rest[open..].find([']', '}']) else { break };
            read_id(&rest[open + 1..open + len], &mut tmdb, &mut imdb);
            text.push_str(&rest[..open]);
            text.push(' ');
            rest = &rest[open + len + 1..];
        }
        text.push_str(rest);

        let mut tokens = Vec::new();
        let mut rest = text.as_str();
        let spaced = text.trim().contains(' ');
        while let Some(open) = rest.find('(') {
            let Some(len) = rest[open..].find(')') else { break };
            let inner = rest[open + 1..open + len].trim();
            // `(2005-2008)` is how long a series ran.
            let first = inner.split(['-', '–']).next().unwrap_or_default().trim();
            words(&rest[..open], spaced, &mut tokens);
            if let Some(year) = year_of(first) {
                tokens.push(Token { bracket_year: Some(year), ..Token::new(&rest[open..=open + len]) });
            } else if !inner.split([' ', '.', '_']).all(|w| Token::new(w).is_noise()) {
                words(&rest[open..=open + len], spaced, &mut tokens);
            }
            rest = &rest[open + len + 1..];
        }
        words(rest, spaced, &mut tokens);
        tokens.retain(|t| {
            let id = t.low.strip_prefix("tt").is_some_and(|d| number(d, 7, 9).is_some());
            if id {
                imdb.get_or_insert_with(|| t.low.clone());
            }
            !id
        });
        Self { tokens, tmdb, imdb }
    }

    /// The first episode number: where it starts, how many words it takes, what it says.
    fn marker(&self) -> Option<(usize, usize, Marker)> {
        (0..self.tokens.len()).find_map(|i| {
            let low = |n: usize| self.tokens.get(i + n).map(|t| t.low.as_str()).unwrap_or_default();
            if let Some(marker) = marker_in(low(0)) {
                return Some((i, 1, marker));
            }
            if let Some(marker) = marker_in(&format!("{}{}", low(0), low(1))).filter(|_| low(1).starts_with('e')) {
                return Some((i, 2, marker));
            }
            if matches!(low(0), "season" | "saison") && matches!(low(2), "episode" | "épisode") {
                let marker = Marker { season: number(low(1), 1, 2)?, first: number(low(3), 1, 3)?, last: None };
                return Some((i, 4, marker));
            }
            None
        })
    }
}

fn read_id(inner: &str, tmdb: &mut Option<u64>, imdb: &mut Option<String>) {
    let low = inner.trim().to_lowercase();
    let value = |prefix: &str| {
        let rest = low.strip_prefix(prefix)?;
        Some(rest.strip_prefix("id").unwrap_or(rest).trim_start_matches(['-', '=', ':', ' ']))
    };
    if let Some(id) = value("tmdb").and_then(|v| v.parse().ok()) {
        *tmdb = Some(id);
    }
    let id = value("imdb").unwrap_or(&low);
    if id.strip_prefix("tt").is_some_and(|d| number(d, 7, 9).is_some()) {
        *imdb = Some(id.to_owned());
    }
}

/// Names with spaces keep their dots (`Mr. Robot`, `E.T.`), except around years and release tags.
fn words(text: &str, spaced: bool, tokens: &mut Vec<Token>) {
    let separators: &[char] = if spaced { &[' ', '_'] } else { &[' ', '_', '.'] };
    let telling = |part: &str| {
        let low = Token::new(part).low;
        is_release(&low) || year_of(&low).is_some() || marker_in(&low).is_some()
    };
    for word in text.split(separators).filter(|w| !w.is_empty()) {
        let dotted = spaced && word.contains('.') && word.split('.').any(telling);
        let pieces: Vec<&str> = if dotted { word.split('.').collect() } else { vec![word] };
        for piece in pieces.into_iter().filter(|p| !p.is_empty()) {
            // `x264-GROUP`, `Show-S01E02`; but not `Spider-Man` nor `WEB-DL`.
            let token = Token::new(piece);
            let joined = !token.is_noise() && marker_in(&token.low).is_none() && piece.split('-').any(telling);
            if joined {
                tokens.extend(piece.split('-').filter(|p| !p.is_empty()).map(Token::new));
            } else {
                tokens.push(token);
            }
        }
    }
}

/// The part of a name that is a title, and the year after it.
struct Title {
    text: String,
    year: Option<u16>,
    in_brackets: bool,
    /// The name says where the release comes from.
    from_release: bool,
}

impl Title {
    fn read(tokens: &[Token]) -> Self {
        let bracketed = tokens.iter().rposition(|t| t.bracket_year.is_some());
        // A bare year is one that only release tags follow. Never the first word: `1917` is a title.
        let bare = || {
            (1..tokens.len()).rev().find(|&i| {
                year_of(&tokens[i].low).is_some()
                    && tokens[i + 1..].iter().find(|t| t.text != "-").is_none_or(Token::is_noise)
            })
        };
        let cut = bracketed.or_else(bare);
        let year = cut.and_then(|i| tokens[i].bracket_year.or_else(|| year_of(&tokens[i].low)));
        let before = &tokens[..cut.unwrap_or(tokens.len())];
        let end = before.iter().position(|t| is_release(&t.low)).unwrap_or(before.len());
        let from_release = tokens.iter().any(|t| is_origin(&t.low));
        Self { text: joined(&before[..end]), year, in_brackets: bracketed.is_some(), from_release }
    }

    /// Whether this reads as something a person would call a film.
    fn is_clean(&self) -> bool {
        const GENERIC: &[&str] = &[
            "video",
            "videos",
            "movie",
            "movies",
            "film",
            "films",
            "media",
            "download",
            "downloads",
            "telechargements",
            "tv",
            "tv shows",
            "shows",
            "series",
            "serie",
            "clip",
            "clips",
            "test",
            "output",
            "untitled",
            "sample",
            "new folder",
            "nouveau dossier",
            "desktop",
            "bureau",
            "home",
        ];
        let folded = fold(&self.text);
        let words = || folded.split(' ');
        let lettered =
            self.text.chars().any(char::is_alphabetic) || (self.year.is_some() && number(&self.text, 1, 4).is_some());
        let digits = words().any(|w| w.len() >= 6 && w.bytes().filter(u8::is_ascii_digit).count() >= 6);
        let hash = words().any(|w| {
            w.len() >= 12 && w.bytes().all(|b| b.is_ascii_hexdigit()) && w.bytes().any(|b| b.is_ascii_digit())
        });
        let generic = self.year.is_none() && (GENERIC.contains(&folded.as_str()) || words().next() == Some("title"));
        lettered && !digits && !hash && !generic && !self.text.contains('\u{fffd}')
    }
}

/// A name given by a camera, a screen recorder or a person dating their own recording.
fn is_personal(name: &str) -> bool {
    let low = name.to_lowercase();
    let first = low.split([' ', '_', '.', '-']).next().unwrap_or_default();
    let base = first.trim_end_matches(|c: char| c.is_ascii_digit());
    let device = matches!(
        base,
        "vid" | "img" | "dsc" | "dscn" | "gopr" | "mvi" | "pxl" | "dji" | "dvd" | "screencast" | "screenshot"
    ) || matches!(base, "screenrecorder" | "whatsapp")
        || (base != first && matches!(base, "gx" | "gh" | "rec" | "mov" | "clip"));
    let screen = low.starts_with("screen record") || low.starts_with("screen_record");
    device || screen || has_date(&low)
}

/// `20261224`, `2026-12-24`, `2026_12_24`.
fn has_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    let digit = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_digit);
    let pair = |i: usize, most: u32| {
        let both = digit(i) && digit(i + 1);
        both && (1..=most).contains(&(u32::from(bytes[i] - b'0') * 10 + u32::from(bytes[i + 1] - b'0')))
    };
    (0..bytes.len()).any(|start| {
        let century = bytes[start..].starts_with(b"19") || bytes[start..].starts_with(b"20");
        if !century || (start > 0 && digit(start - 1)) || !(digit(start + 2) && digit(start + 3)) {
            return false;
        }
        let separator = bytes.get(start + 4).copied().filter(|b| matches!(b, b'-' | b'_' | b'.' | b' '));
        let step = usize::from(separator.is_some());
        let month = start + 4 + step;
        let day = month + 2 + step;
        pair(month, 12) && pair(day, 31) && bytes.get(month + 2).copied().filter(|_| step == 1) == separator
    })
}

/// The words as a title, capitalised when the name had no capitals to go by.
fn joined(tokens: &[Token]) -> String {
    let text = tokens.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" ");
    let text = text.trim_matches([' ', '-', '.', ',', '_']).to_owned();
    let lower = !text.chars().any(char::is_uppercase);
    let shouted = !text.chars().any(char::is_lowercase) && text.chars().filter(|c| c.is_alphabetic()).count() > 4;
    if !lower && !shouted {
        return text;
    }
    const SMALL: &[&str] =
        &["a", "an", "and", "at", "de", "des", "du", "et", "in", "la", "le", "les", "of", "on", "or", "the", "to"];
    let words = text.to_lowercase();
    let capital = |(i, word): (usize, &str)| {
        let mut chars = word.chars();
        match chars.next() {
            Some(first) if i == 0 || !SMALL.contains(&word) => first.to_uppercase().chain(chars).collect(),
            _ => word.to_owned(),
        }
    };
    words.split(' ').enumerate().map(capital).collect::<Vec<String>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `folders/file` below a chosen folder. Every file is alone in its folder unless its path starts with `+`.
    fn read(path: &str) -> String {
        let alone = !path.starts_with('+');
        let mut parts: Vec<&str> = path.trim_start_matches('+').split('/').collect();
        let file = parts.pop().unwrap_or_default();
        let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        let folder = parts.last().copied();
        let above = parts.len().checked_sub(2).map(|i| parts[i]);
        let guess = guess(Place { stem, folder, above, alone });
        let work = guess.work;
        let mut out = work.title.clone();
        if let Some(year) = work.year {
            out += &format!(" ({year})");
        }
        if let Some(e) = guess.episode {
            out += &format!(" S{}E{}", e.season, e.number);
            if let Some(last) = e.last {
                out += &format!("-{last}");
            }
            if !e.title.is_empty() {
                out += &format!(" \"{}\"", e.title);
            }
        }
        if let Some(id) = work.tmdb {
            out += &format!(" tmdb={id}");
        }
        if let Some(id) = work.imdb {
            out += &format!(" imdb={id}");
        }
        out
    }

    #[test]
    fn films() {
        let table = [
            ("Sintel.2010.1080p.mkv", "Sintel (2010)"),
            ("Sintel (2010).mkv", "Sintel (2010)"),
            ("The Matrix (1999)/the.matrix.1999.mkv", "The Matrix (1999)"),
            ("the.matrix.1999.mkv", "The Matrix (1999)"),
            ("tears.of.steel.2012.720p.x264-GROUP.mkv", "Tears of Steel (2012)"),
            ("1917.2019.1080p.BluRay.x264.mkv", "1917 (2019)"),
            ("1917 (2019).mkv", "1917 (2019)"),
            ("2001 A Space Odyssey 1968.mkv", "2001 A Space Odyssey (1968)"),
            ("Blade Runner 2049 (2017).mkv", "Blade Runner 2049 (2017)"),
            ("Blade.Runner.2049.2017.2160p.mkv", "Blade Runner 2049 (2017)"),
            ("2012 (2009).mkv", "2012 (2009)"),
            ("The.French.Connection.1971.FRENCH.mkv", "The French Connection (1971)"),
            ("Spider-Man.2002.mkv", "Spider-Man (2002)"),
            ("E.T. the Extra-Terrestrial (1982).mkv", "E.T. the Extra-Terrestrial (1982)"),
            ("Big Buck Bunny (2008).1080p.mkv", "Big Buck Bunny (2008)"),
            ("[group] Sintel (2010) [1080p].mkv", "Sintel (2010)"),
            ("SINTEL.2010.mkv", "Sintel (2010)"),
            ("Cosmos.Laundromat.1080p.WEB-DL.x264.mkv", "Cosmos Laundromat"),
            ("Sintel/sintel.mkv", "Sintel"),
            ("Big Buck Bunny/Big.Buck.Bunny.1080p.mkv", "Big Buck Bunny"),
            ("Tears of Steel (2012)/tos-final.mkv", "Tears of Steel (2012)"),
            ("The Matrix (1999)/title_t00.mkv", "The Matrix (1999)"),
            ("The Matrix (1999)/The Matrix.mkv", "The Matrix (1999)"),
            ("Sintel {tmdb-45745}.mkv", "Sintel tmdb=45745"),
            ("The Matrix (1999) {tmdb-603}.mkv", "The Matrix (1999) tmdb=603"),
            ("The Matrix [tmdbid=603].mkv", "The Matrix tmdb=603"),
            ("The Matrix (1999) {imdb-tt0133093}.mkv", "The Matrix (1999) imdb=tt0133093"),
            ("The Matrix tt0133093.mkv", "The Matrix imdb=tt0133093"),
            ("The Matrix (1999) [imdbid-tt0133093]/matrix.mkv", "The Matrix (1999) imdb=tt0133093"),
            // The identifier is kept even when the name says nothing: TMDB will name it.
            ("video {tmdb-603}.mkv", " tmdb=603"),
        ];
        for (path, expected) in table {
            assert_eq!(read(path), expected, "{path}");
        }
    }

    #[test]
    fn unknown() {
        let table = [
            "VID_20261224_193012.mp4",
            "dvd_vacances_2009_part2.avi",
            "dvd_vacances_2009.avi",
            "IMG_1234.MOV",
            "GOPR0042.MP4",
            "PXL_20260101_101010.mp4",
            "20261224_193012.mp4",
            "2026-12-24 19-30-12.mkv",
            "Screen Recording 2026.mp4",
            "holiday.mp4",
            "Sintel.mkv",
            "1917.mkv",
            "video.mp4",
            "title_t00.mkv",
            "mariage part2 2015 julie.mp4",
            "Holidays/beach.mp4",
            "Vacances 2009/clip.mp4",
            "+Sintel/sintel.mkv",
            "+The Matrix (1999)/bonus material.mkv",
            "Video/video.mp4",
            "Rushes (2024)/VID_0001.mp4",
            "8f3a9c1d2b7e4f60.mkv",
            "Season 1/interview.mkv",
        ];
        for path in table {
            assert_eq!(read(path), "", "{path}");
        }
    }

    #[test]
    fn episodes() {
        let table = [
            ("Night.Harbour.S01E02.720p.mkv", "Night Harbour S1E2"),
            ("night harbour - 1x02 - The Pier.mkv", "Night Harbour S1E2 \"The Pier\""),
            ("Night Harbour/Season 01/S01E02.mkv", "Night Harbour S1E2"),
            ("Night Harbour (2015)/Season 01/night.harbour.s01e02.mkv", "Night Harbour (2015) S1E2"),
            ("Night Harbour/Saison 1/02 - La jetée.mkv", "Night Harbour S1E2 \"La jetée\""),
            ("Night Harbour/Season 2/Episode 3.mkv", "Night Harbour S2E3"),
            ("Night Harbour/S02/E03.mkv", "Night Harbour S2E3"),
            ("Night.Harbour.S01E01E02.mkv", "Night Harbour S1E1-2"),
            ("Night Harbour S01E01-E02.mkv", "Night Harbour S1E1-2"),
            ("Night Harbour 1x01-1x02.mkv", "Night Harbour S1E1-2"),
            ("Night Harbour/Specials/S00E01.mkv", "Night Harbour S0E1"),
            ("Night Harbour/s01e04.mkv", "Night Harbour S1E4"),
            ("Night Harbour/Night.Harbour.S01.1080p/e.s01e04.mkv", "E S1E4"),
            ("Night.Harbour.S01.1080p.WEB-DL/s01e04.mkv", "Night Harbour S1E4"),
            ("Night.Harbour.S01E02.The.Pier.1080p.mkv", "Night Harbour S1E2 \"The Pier\""),
            ("Mr. Robot S01E01.mkv", "Mr. Robot S1E1"),
            ("Night Harbour {tmdb-42}/Season 1/S01E01.mkv", "Night Harbour S1E1 tmdb=42"),
            ("Night Harbour Season 1 Episode 5.mkv", "Night Harbour S1E5"),
            // No series name anywhere: the number alone says nothing.
            ("S01E01.mkv", " S1E1"),
            ("Night Harbour 1920x1080.mkv", ""),
        ];
        for (path, expected) in table {
            assert_eq!(read(path), expected, "{path}");
        }
    }

    #[test]
    fn season_folders() {
        assert_eq!(season_of("Season 01"), Some(1));
        assert_eq!(season_of("Saison 1"), Some(1));
        assert_eq!(season_of("S03"), Some(3));
        assert_eq!(season_of("Specials"), Some(0));
        assert_eq!(season_of("Series"), None);
        assert_eq!(season_of("Sintel"), None);
    }
}
