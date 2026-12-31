//! Kodi and Jellyfin NFO files. They come with downloads, so nothing in them is trusted: the size is bounded, the
//! parser resolves no entity of a document type, and whatever was read before a mistake is kept.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use quick_xml::Reader;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use serde::{Deserialize, Serialize};

const MOST_BYTES: u64 = 1 << 20;
const MOST_FIELD: usize = 8 * 1024;
const MOST_DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Root {
    Movie,
    Show,
    Episode,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Nfo {
    pub root: Root,
    pub title: String,
    pub showtitle: String,
    pub year: Option<u16>,
    pub plot: String,
    /// Of the episode itself in an episode file.
    pub tmdb: Option<u64>,
    pub imdb: Option<String>,
    pub director: String,
    pub runtime: Option<u32>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    /// From a file that describes several episodes.
    pub last: Option<u32>,
}

pub(crate) fn read(path: &Path) -> Option<Nfo> {
    // A pipe or a device of that name would block the scan.
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path).ok()?.take(MOST_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MOST_BYTES {
        log::warn!("{} is too large for an NFO", path.display());
        return None;
    }
    Some(parse(&String::from_utf8_lossy(&bytes)))
}

pub(crate) fn parse(text: &str) -> Nfo {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    let mut nfo = Nfo::default();
    if text.starts_with('<') {
        parse_xml(text, &mut nfo);
    }
    parse_links(text, &mut nfo);
    nfo
}

fn parse_xml(text: &str, nfo: &mut Nfo) {
    let mut reader = Reader::from_str(text);
    let config = reader.config_mut();
    config.check_end_names = false;
    config.allow_unmatched_ends = true;

    let mut stack: Vec<String> = Vec::new();
    let mut kind_of_id = String::new();
    let mut value = String::new();
    let mut roots = 0u32;
    let name = |e: &BytesStart<'_>| String::from_utf8_lossy(e.local_name().as_ref()).to_lowercase();
    loop {
        let event = reader.read_event();
        let inside = stack.len() == 2;
        match event {
            Ok(Event::Start(e)) => {
                let name = name(&e);
                if stack.is_empty() {
                    let root = match name.as_str() {
                        "movie" => Root::Movie,
                        "tvshow" => Root::Show,
                        "episodedetails" => Root::Episode,
                        _ => Root::Other,
                    };
                    roots += 1;
                    if roots == 1 {
                        nfo.root = root;
                    }
                }
                if stack.len() == 1 {
                    value.clear();
                    kind_of_id = e
                        .attributes()
                        .flatten()
                        .find(|a| a.key.as_ref() == b"type")
                        .map(|a| String::from_utf8_lossy(&a.value).to_lowercase())
                        .unwrap_or_default();
                }
                stack.push(name);
                if stack.len() > MOST_DEPTH {
                    break;
                }
            }
            Ok(Event::End(_)) => {
                if inside {
                    set(nfo, &stack[1], &kind_of_id, value.trim(), roots);
                    value.clear();
                }
                stack.pop();
            }
            Ok(Event::Text(t)) if inside => push(&mut value, &t.decode().unwrap_or_default()),
            Ok(Event::CData(t)) if inside => push(&mut value, &t.decode().unwrap_or_default()),
            Ok(Event::GeneralRef(r)) if inside => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    push(&mut value, c.encode_utf8(&mut [0; 4]));
                } else if let Some(known) = r.decode().ok().and_then(|n| resolve_predefined_entity(&n)) {
                    push(&mut value, known);
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    // A file cut short still says what it had said.
    if stack.len() == 2 {
        set(nfo, &stack[1], &kind_of_id, value.trim(), roots);
    }
}

fn push(value: &mut String, more: &str) {
    let room = MOST_FIELD.saturating_sub(value.len());
    value.extend(more.chars().scan(0, |used, c| {
        *used += c.len_utf8();
        (*used <= room).then_some(c)
    }));
}

fn set(nfo: &mut Nfo, field: &str, kind_of_id: &str, value: &str, roots: u32) {
    if value.is_empty() {
        return;
    }
    let leading = || value.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u32>().ok();
    // The episodes after the first only say how far the file goes.
    if roots > 1 {
        if field == "episode" && nfo.root == Root::Episode {
            nfo.last = leading().or(nfo.last);
        }
        return;
    }
    let tmdb = || value.parse::<u64>().ok().filter(|&id| id > 0);
    let imdb = || value.strip_prefix("tt").filter(|d| d.parse::<u64>().is_ok()).map(|_| value.to_owned());
    match field {
        "title" => value.clone_into(&mut nfo.title),
        "showtitle" => value.clone_into(&mut nfo.showtitle),
        "plot" => value.clone_into(&mut nfo.plot),
        "outline" if nfo.plot.is_empty() => value.clone_into(&mut nfo.plot),
        "year" | "premiered" | "aired" | "releasedate" => {
            let year = leading().and_then(|y| u16::try_from(y).ok()).filter(|y| (1888..2200).contains(y));
            if field == "year" || nfo.year.is_none() {
                nfo.year = year.or(nfo.year);
            }
        }
        "runtime" => nfo.runtime = leading().filter(|&m| m > 0),
        "director" => {
            if !nfo.director.is_empty() {
                nfo.director.push_str(", ");
            }
            if nfo.director.len() < MOST_FIELD {
                nfo.director.push_str(value);
            }
        }
        "tmdbid" => nfo.tmdb = tmdb().or(nfo.tmdb),
        "imdbid" | "imdb_id" | "id" => nfo.imdb = imdb().or_else(|| nfo.imdb.take()),
        "uniqueid" if kind_of_id == "tmdb" => nfo.tmdb = tmdb().or(nfo.tmdb),
        "uniqueid" if kind_of_id == "imdb" => nfo.imdb = imdb().or_else(|| nfo.imdb.take()),
        "season" => nfo.season = leading(),
        "episode" => nfo.episode = leading(),
        _ => {}
    }
}

/// Some NFOs are only the address of the page of the film, or end with it.
fn parse_links(text: &str, nfo: &mut Nfo) {
    let after = |prefix: &str| {
        let start = text.find(prefix)? + prefix.len();
        let digits: String = text[start..].chars().take_while(char::is_ascii_digit).collect();
        (!digits.is_empty()).then_some(digits)
    };
    for (prefix, root) in [("themoviedb.org/movie/", Root::Movie), ("themoviedb.org/tv/", Root::Show)] {
        if let Some(id) = after(prefix).and_then(|d| d.parse().ok()) {
            nfo.tmdb = nfo.tmdb.or(Some(id));
            if nfo.root == Root::Other {
                nfo.root = root;
            }
        }
    }
    if nfo.imdb.is_none() {
        nfo.imdb = after("imdb.com/title/tt").map(|d| format!("tt{d}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film() {
        let nfo = parse(
            r#"<?xml version="1.0" encoding="utf-8"?>
            <movie>
              <title>Sintel &amp; the dragon &#233;</title>
              <premiered>2010-09-27</premiered>
              <plot><![CDATA[A girl <searches>.]]></plot>
              <runtime>15 min</runtime>
              <director>Colin Levy</director>
              <uniqueid type="tmdb" default="true">45745</uniqueid>
              <uniqueid type="imdb">tt1727587</uniqueid>
              <actor><name>Nobody</name><tmdbid>9</tmdbid></actor>
            </movie>"#,
        );
        assert_eq!(nfo.root, Root::Movie);
        assert_eq!(nfo.title, "Sintel & the dragon é");
        assert_eq!(nfo.year, Some(2010));
        assert_eq!(nfo.plot, "A girl <searches>.");
        assert_eq!(nfo.runtime, Some(15));
        assert_eq!(nfo.director, "Colin Levy");
        assert_eq!(nfo.tmdb, Some(45745));
        assert_eq!(nfo.imdb.as_deref(), Some("tt1727587"));
    }

    #[test]
    fn several_episodes() {
        let one = |n| format!("<episodedetails><title>Part {n}</title><episode>{n}</episode></episodedetails>");
        let nfo = parse(&(one(1) + &one(2)));
        assert_eq!((nfo.title.as_str(), nfo.episode, nfo.last), ("Part 1", Some(1), Some(2)));
    }

    #[test]
    fn links() {
        let nfo = parse("https://www.themoviedb.org/movie/603-the-matrix\n");
        assert_eq!((nfo.root, nfo.tmdb), (Root::Movie, Some(603)));
        let nfo = parse("~~ release ~~\n https://www.imdb.com/title/tt0133093/ ");
        assert_eq!(nfo.imdb.as_deref(), Some("tt0133093"));
        let nfo = parse("<movie><title>T</title></movie>\nhttps://www.themoviedb.org/movie/603");
        assert_eq!((nfo.title.as_str(), nfo.tmdb), ("T", Some(603)));
    }

    #[test]
    fn hostile_or_broken() {
        let nfo = parse(
            r#"<?xml version="1.0"?>
            <!DOCTYPE movie [<!ENTITY x SYSTEM "file:///etc/passwd"><!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;">]>
            <movie><title>Safe &x;&b;</title></movie>"#,
        );
        assert_eq!(nfo.title, "Safe");
        assert_eq!(parse("<movie><title>Cut sho").title, "Cut sho");
        assert_eq!(parse("<movie><title>Kept</title><plot>x</wrong></movie>").title, "Kept");
        assert_eq!(parse(&"<a>".repeat(100_000)).title, "");
        let long = parse(&format!("<movie><plot>{}</plot></movie>", "é".repeat(100_000)));
        assert!(long.plot.len() <= MOST_FIELD);
        assert_eq!(parse("\u{0}\u{1}<<<>>>&&&"), Nfo::default());
    }
}
