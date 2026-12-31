//! XMLTV guides. They can weigh hundreds of megabytes, so they are read as a stream and only
//! the wanted hours are kept.

use std::collections::BTreeMap;
use std::io::BufRead;

use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::{Offset, TimeZone};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

#[derive(Debug, thiserror::Error)]
pub enum GuideError {
    #[error("the guide is not valid XML, near byte {at}")]
    Xml { at: u64 },
    #[error("this is not a programme guide")]
    NotAGuide,
    #[error("the guide stops before its end")]
    CutShort,
}

#[derive(Debug, Default)]
pub struct Guide {
    pub stations: BTreeMap<String, Station>,
    /// Programmes whose times could not be read.
    pub skipped: usize,
}

#[derive(Debug, Default, PartialEq)]
pub struct Station {
    pub names: Vec<String>,
    pub icon: Option<String>,
    /// In order, without overlaps.
    pub programmes: Vec<Programme>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Programme {
    pub start: Timestamp,
    pub stop: Timestamp,
    pub title: String,
    pub subtitle: Option<String>,
    pub about: Option<String>,
    pub categories: Vec<String>,
    pub icon: Option<String>,
}

/// The hours to keep.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    pub from: Timestamp,
    pub to: Timestamp,
}

/// A programme as the guide writes it: the end may be missing or wrong.
#[derive(Debug, Default, PartialEq)]
pub struct Listed {
    pub station: String,
    pub start: Timestamp,
    pub stop: Option<Timestamp>,
    pub title: String,
    pub subtitle: Option<String>,
    pub about: Option<String>,
    pub categories: Vec<String>,
    pub icon: Option<String>,
}

/// What a guide is made of, in the order of the file.
#[derive(Debug, PartialEq)]
pub enum Entry {
    Station(String, Station),
    Programme(Listed),
}

/// Reads a guide that is already decompressed, and hands over each entry as it comes: a big guide
/// never has to fit in memory. Answers how many programmes had no readable time or station.
pub fn read_each<E: From<GuideError>>(
    input: impl BufRead,
    mut each: impl FnMut(Entry) -> Result<(), E>,
) -> Result<usize, E> {
    let mut xml = Reader::from_reader(input);
    let mut skipped = 0;
    let mut buf = Vec::new();
    let mut text = String::new();
    let mut station: Option<(String, Station)> = None;
    // The programme, and whether its start could be read.
    let mut draft: Option<(Listed, bool)> = None;
    let (mut opened, mut closed) = (false, false);
    loop {
        buf.clear();
        let event = xml.read_event_into(&mut buf).map_err(|_| GuideError::Xml { at: xml.error_position() })?;
        match event {
            Event::Eof if !opened => return Err(GuideError::NotAGuide.into()),
            Event::Eof if !closed => return Err(GuideError::CutShort.into()),
            Event::Eof => return Ok(skipped),
            Event::Start(e) => {
                if !opened && e.name().as_ref() != b"tv" {
                    return Err(GuideError::NotAGuide.into());
                }
                opened = true;
                text.clear();
                match e.name().as_ref() {
                    b"channel" => station = attr(&e, "id").map(|id| (id, Station::default())),
                    b"programme" => {
                        let start = attr(&e, "start").as_deref().and_then(time);
                        let listed = Listed {
                            station: attr(&e, "channel").unwrap_or_default(),
                            start: start.unwrap_or_default(),
                            stop: attr(&e, "stop").as_deref().and_then(time),
                            ..Listed::default()
                        };
                        draft = Some((listed, start.is_some()));
                    }
                    b"icon" => icon(&e, station.as_mut(), draft.as_mut()),
                    _ => {}
                }
            }
            Event::Empty(e) => match e.name().as_ref() {
                b"tv" => (opened, closed) = (true, true),
                b"icon" => icon(&e, station.as_mut(), draft.as_mut()),
                _ => {}
            },
            Event::Text(t) => text.push_str(&String::from_utf8_lossy(&t)),
            Event::CData(t) => text.push_str(&String::from_utf8_lossy(&t)),
            Event::GeneralRef(r) => {
                let name = String::from_utf8_lossy(&r).into_owned();
                match quick_xml::escape::unescape(&format!("&{name};")) {
                    Ok(s) => text.push_str(&s),
                    Err(_) => text.push(' '),
                }
            }
            Event::End(e) => {
                let value = text.split_whitespace().collect::<Vec<_>>().join(" ");
                match e.name().as_ref() {
                    b"tv" => closed = true,
                    b"channel" => {
                        if let Some((id, station)) = station.take() {
                            each(Entry::Station(id, station))?;
                        }
                    }
                    b"display-name" => {
                        if let Some((_, s)) =
                            station.as_mut().filter(|(_, s)| !value.is_empty() && !s.names.contains(&value))
                        {
                            s.names.push(value);
                        }
                    }
                    b"programme" => match draft.take() {
                        Some((d, true)) if !d.station.is_empty() => each(Entry::Programme(d))?,
                        _ => skipped += 1,
                    },
                    name => {
                        if let Some((d, _)) = draft.as_mut().filter(|_| !value.is_empty()) {
                            match name {
                                // The first language is the one the guide puts first.
                                b"title" if d.title.is_empty() => d.title = value,
                                b"sub-title" if d.subtitle.is_none() => d.subtitle = Some(value),
                                b"desc" if d.about.is_none() => d.about = Some(value),
                                b"category" => d.categories.push(value),
                                _ => {}
                            }
                        }
                    }
                }
                text.clear();
            }
            _ => {}
        }
    }
}

/// Reads a whole guide into memory. For a big one, see [`read_each`].
pub fn read(input: impl BufRead, window: Window) -> Result<Guide, GuideError> {
    let mut guide = Guide::default();
    let mut open: BTreeMap<String, Vec<Listed>> = BTreeMap::new();
    guide.skipped = read_each(input, |entry| {
        match entry {
            Entry::Station(id, new) => guide.stations.entry(id).or_default().join(new),
            Entry::Programme(p) => open.entry(p.station.clone()).or_default().push(p),
        }
        Ok::<_, GuideError>(())
    })?;
    for (id, listed) in open {
        guide.stations.entry(id).or_default().programmes = settle(listed, window);
    }
    Ok(guide)
}

impl Station {
    /// Some guides describe a station twice.
    fn join(&mut self, other: Station) {
        for name in other.names {
            if !self.names.contains(&name) {
                self.names.push(name);
            }
        }
        self.icon = self.icon.take().or(other.icon);
    }
}

fn icon(e: &BytesStart<'_>, station: Option<&mut (String, Station)>, draft: Option<&mut (Listed, bool)>) {
    let Some(src) = attr(e, "src").filter(|s| !s.is_empty()) else {
        return;
    };
    if let Some((d, _)) = draft {
        d.icon.get_or_insert(src);
    } else if let Some((_, s)) = station {
        s.icon.get_or_insert(src);
    }
}

fn attr(e: &BytesStart<'_>, name: &str) -> Option<String> {
    let value = e.try_get_attribute(name).ok()??;
    let raw = String::from_utf8_lossy(&value.value).into_owned();
    Some(quick_xml::escape::unescape(&raw).map(|s| s.into_owned()).unwrap_or(raw))
}

/// Puts programmes in order. One without an end stops when the next starts, and one that runs
/// over the next is cut there: the guide on screen has one line per channel.
fn settle(mut listed: Vec<Listed>, window: Window) -> Vec<Programme> {
    listed.sort_by_key(|p| p.start);
    listed.dedup_by_key(|p| p.start);
    let starts: Vec<_> = listed.iter().map(|p| p.start).skip(1).map(Some).chain([None]).collect();
    let mut out = Vec::new();
    for (p, next) in listed.into_iter().zip(starts) {
        let Some(stop) = p.stop.into_iter().chain(next).min() else {
            continue;
        };
        if stop <= p.start || stop <= window.from || p.start >= window.to {
            continue;
        }
        let Listed { start, title, subtitle, about, categories, icon, .. } = p;
        out.push(Programme { start, stop, title, subtitle, about, categories, icon });
    }
    out
}

/// `20261231201500 +1100`. Seconds, minutes and the offset may be missing. Without an offset
/// the time is UTC, as the format says.
pub fn time(text: &str) -> Option<Timestamp> {
    let text = text.trim();
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (digits, zone) = text.split_at(end);
    if !(8..=14).contains(&digits.len()) || digits.len() % 2 != 0 {
        return None;
    }
    let part = |from: usize, len: usize| digits.get(from..from + len).map_or(Some(0), |s| s.parse::<i8>().ok());
    let year: i16 = digits.get(..4)?.parse().ok()?;
    let at = DateTime::new(year, part(4, 2)?, part(6, 2)?, part(8, 2)?, part(10, 2)?, part(12, 2)?, 0).ok()?;
    let offset = match zone.trim() {
        "" | "Z" | "UTC" | "GMT" => Offset::UTC,
        z => {
            let sign = if z.starts_with('-') { -1 } else { 1 };
            let z = z.strip_prefix(['+', '-'])?.replace(':', "");
            if z.len() != 4 || !z.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let (h, m): (i32, i32) = (z[..2].parse().ok()?, z[2..].parse().ok()?);
            Offset::from_seconds(sign * (h * 3600 + m * 60)).ok()?
        }
    };
    at.to_zoned(TimeZone::fixed(offset)).ok().map(|z| z.timestamp())
}
