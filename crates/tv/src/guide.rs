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

#[derive(Default)]
struct Draft {
    station: String,
    start: Option<Timestamp>,
    stop: Option<Timestamp>,
    title: String,
    subtitle: Option<String>,
    about: Option<String>,
    categories: Vec<String>,
    icon: Option<String>,
}

/// Reads a guide that is already decompressed.
pub fn read(input: impl BufRead, window: Window) -> Result<Guide, GuideError> {
    let mut xml = Reader::from_reader(input);
    let mut guide = Guide::default();
    let mut open: BTreeMap<String, Vec<(Draft, Timestamp)>> = BTreeMap::new();
    let mut buf = Vec::new();
    let mut text = String::new();
    let mut station: Option<String> = None;
    let mut draft: Option<Draft> = None;
    loop {
        buf.clear();
        let event = xml.read_event_into(&mut buf).map_err(|_| GuideError::Xml {
            at: xml.error_position(),
        })?;
        match event {
            Event::Eof => break,
            Event::Start(e) => {
                text.clear();
                match e.name().as_ref() {
                    b"channel" => station = attr(&e, "id"),
                    b"programme" => draft = Some(begin(&e)),
                    b"icon" => icon(&e, &mut guide, station.as_deref(), draft.as_mut()),
                    _ => {}
                }
            }
            Event::Empty(e) if e.name().as_ref() == b"icon" => {
                icon(&e, &mut guide, station.as_deref(), draft.as_mut());
            }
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
                    b"channel" => station = None,
                    b"display-name" => {
                        if let Some(id) = station.as_ref().filter(|_| !value.is_empty()) {
                            guide
                                .stations
                                .entry(id.clone())
                                .or_default()
                                .names
                                .push(value);
                        }
                    }
                    b"programme" => match draft.take() {
                        Some(d) if !d.station.is_empty() => match d.start {
                            Some(start) => {
                                open.entry(d.station.clone()).or_default().push((d, start))
                            }
                            None => guide.skipped += 1,
                        },
                        _ => guide.skipped += 1,
                    },
                    name => {
                        if let Some(d) = draft.as_mut().filter(|_| !value.is_empty()) {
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
    for (id, drafts) in open {
        let programmes = settle(drafts, window);
        guide.stations.entry(id).or_default().programmes = programmes;
    }
    Ok(guide)
}

fn begin(e: &BytesStart<'_>) -> Draft {
    Draft {
        station: attr(e, "channel").unwrap_or_default(),
        start: attr(e, "start").as_deref().and_then(time),
        stop: attr(e, "stop").as_deref().and_then(time),
        ..Draft::default()
    }
}

fn icon(e: &BytesStart<'_>, guide: &mut Guide, station: Option<&str>, draft: Option<&mut Draft>) {
    let Some(src) = attr(e, "src").filter(|s| !s.is_empty()) else {
        return;
    };
    if let Some(d) = draft {
        d.icon.get_or_insert(src);
    } else if let Some(id) = station {
        guide
            .stations
            .entry(id.to_owned())
            .or_default()
            .icon
            .get_or_insert(src);
    }
}

fn attr(e: &BytesStart<'_>, name: &str) -> Option<String> {
    let value = e.try_get_attribute(name).ok()??;
    let raw = String::from_utf8_lossy(&value.value).into_owned();
    Some(
        quick_xml::escape::unescape(&raw)
            .map(|s| s.into_owned())
            .unwrap_or(raw),
    )
}

/// Puts programmes in order. One without an end stops when the next starts, and one that runs
/// over the next is cut there: the guide on screen has one line per channel.
fn settle(mut drafts: Vec<(Draft, Timestamp)>, window: Window) -> Vec<Programme> {
    drafts.sort_by_key(|(_, start)| *start);
    drafts.dedup_by_key(|(_, start)| *start);
    let starts: Vec<_> = drafts
        .iter()
        .map(|(_, start)| *start)
        .skip(1)
        .map(Some)
        .chain([None])
        .collect();
    let mut out = Vec::new();
    for ((d, start), next) in drafts.into_iter().zip(starts) {
        let Some(stop) = d.stop.into_iter().chain(next).min() else {
            continue;
        };
        if stop <= start || stop <= window.from || start >= window.to {
            continue;
        }
        let (subtitle, about, categories, icon) = (d.subtitle, d.about, d.categories, d.icon);
        out.push(Programme {
            start,
            stop,
            title: d.title,
            subtitle,
            about,
            categories,
            icon,
        });
    }
    out
}

/// `20261231201500 +1100`. Seconds, minutes and the offset may be missing. Without an offset
/// the time is UTC, as the format says.
pub fn time(text: &str) -> Option<Timestamp> {
    let text = text.trim();
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let (digits, zone) = text.split_at(end);
    if !(8..=14).contains(&digits.len()) || digits.len() % 2 != 0 {
        return None;
    }
    let part = |from: usize, len: usize| {
        digits
            .get(from..from + len)
            .map_or(Some(0), |s| s.parse::<i8>().ok())
    };
    let year: i16 = digits.get(..4)?.parse().ok()?;
    let at = DateTime::new(
        year,
        part(4, 2)?,
        part(6, 2)?,
        part(8, 2)?,
        part(10, 2)?,
        part(12, 2)?,
        0,
    )
    .ok()?;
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
    at.to_zoned(TimeZone::fixed(offset))
        .ok()
        .map(|z| z.timestamp())
}
