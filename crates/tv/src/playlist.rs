//! M3U and M3U8 playlists of channels, with the extensions that IPTV providers use.

use std::fmt;

use crate::words::words;

/// The address of a stream. It often holds the user name and password of the account, so it
/// never prints itself: call [`Address::reveal`] where it is really needed.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Address(String);

impl Address {
    pub fn new(url: impl Into<String>) -> Self {
        Self(url.into())
    }

    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Address(hidden)")
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Playlist {
    /// Guides that the playlist itself names, in order.
    pub guides: Vec<Address>,
    pub channels: Vec<Channel>,
}

#[derive(Debug, PartialEq)]
pub struct Channel {
    pub name: String,
    pub address: Address,
    /// `tvg-id`: the channel's name in the guide.
    pub guide_id: Option<String>,
    pub guide_name: Option<String>,
    pub number: Option<String>,
    pub logo: Option<String>,
    pub groups: Vec<String>,
    /// How far the guide of this channel is off, in minutes.
    pub shift_minutes: i32,
    pub catchup: Option<Catchup>,
    /// Sent with every request for the stream. They can hold secrets.
    pub headers: Vec<(String, Address)>,
}

/// What an entry of a playlist is for. Providers fill their lists with more than stations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Station,
    /// `##### SPORTS #####`: a title between channels, with nothing to play.
    Heading,
    /// An event channel without an event: "No Game Today".
    Idle,
}

const IDLE: &[&[&str]] = &[
    &["no", "event", "streaming"],
    &["no", "event", "scheduled"],
    &["no", "events", "scheduled"],
    &["no", "event", "today"],
    &["no", "events", "today"],
    &["no", "match", "today"],
    &["no", "game", "today"],
];

impl Channel {
    pub fn role(&self) -> Role {
        let name = self.name.trim();
        if name.starts_with("##") && name.ends_with("##") {
            return Role::Heading;
        }
        let words = words(name);
        let idle = IDLE.iter().any(|idle| words.windows(3).any(|w| w == *idle))
            || words.ends_with(&["no".into(), "event".into()]);
        if idle { Role::Idle } else { Role::Station }
    }
}

/// Watching what has already been on.
#[derive(Debug, Clone, PartialEq)]
pub struct Catchup {
    pub kind: String,
    pub source: Option<Address>,
    pub days: Option<u32>,
}

/// Reads a playlist. A line that makes no sense is skipped: one bad channel must not hide the
/// others.
pub fn parse(text: &str) -> Playlist {
    let mut list = Playlist::default();
    let mut next: Option<Pending> = None;
    // Of the channels that do not say their own.
    let mut late = 0;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(rest) = tag(line, "#EXTM3U") {
            let (attrs, _) = attributes(rest);
            late = get(&attrs, "tvg-shift").and_then(shift).unwrap_or(late);
            for key in ["url-tvg", "x-tvg-url"] {
                for url in get(&attrs, key).iter().flat_map(|v| v.split(',')).map(str::trim).filter(|u| !u.is_empty()) {
                    let url = Address::new(url);
                    if !list.guides.contains(&url) {
                        list.guides.push(url);
                    }
                }
            }
        } else if let Some(rest) = tag(line, "#EXTINF:") {
            next = Some(Pending::new(rest));
        } else if let Some(rest) = tag(line, "#EXTGRP:") {
            if let Some(p) = next.as_mut().filter(|p| p.groups.is_empty()) {
                p.groups = groups(rest);
            }
        } else if let Some(rest) = tag(line, "#EXTVLCOPT:") {
            if let (Some(p), Some((key, value))) = (next.as_mut(), rest.split_once('=')) {
                let name = match key.trim().to_ascii_lowercase().as_str() {
                    "http-user-agent" => "User-Agent",
                    "http-referrer" | "http-referer" => "Referer",
                    "http-origin" => "Origin",
                    _ => continue,
                };
                p.header(name, value.trim());
            }
        } else if !line.starts_with('#')
            && let Some(channel) = next.take().and_then(|p| p.finish(line, late))
        {
            list.channels.push(channel);
        }
    }
    list
}

struct Pending {
    attrs: Vec<(String, String)>,
    name: String,
    groups: Vec<String>,
    headers: Vec<(String, Address)>,
}

impl Pending {
    fn new(rest: &str) -> Self {
        let (attrs, name) = attributes(rest);
        let groups = get(&attrs, "group-title").map(groups).unwrap_or_default();
        Self { name: name.trim().to_owned(), attrs, groups, headers: Vec::new() }
    }

    fn header(&mut self, name: &str, value: &str) {
        // A line break in a value would add a header of its own.
        if value.is_empty() || value.contains(['\r', '\n']) {
            return;
        }
        self.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self.headers.push((name.to_owned(), Address::new(value)));
    }

    fn finish(mut self, line: &str, late: i32) -> Option<Channel> {
        // Kodi's way to send headers: `http://host/1.ts|User-Agent=x&Referer=y`.
        let url = match line.split_once('|') {
            Some((url, extra)) => {
                for (key, value) in extra.split('&').filter_map(|p| p.split_once('=')) {
                    if !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                        self.header(key, &unescape(value));
                    }
                }
                url.trim()
            }
            None => line,
        };
        if !url.contains("://") {
            return None;
        }
        let own = |key: &str| get(&self.attrs, key).map(str::to_owned);
        let name = Some(self.name.clone()).filter(|n| !n.is_empty()).or_else(|| own("tvg-name"))?;
        let catchup = own("catchup").or_else(|| own("catchup-type")).map(|kind| Catchup {
            kind,
            source: own("catchup-source").map(Address::new),
            days: own("catchup-days").and_then(|d| d.parse().ok()),
        });
        Some(Channel {
            name,
            address: Address::new(url),
            guide_id: own("tvg-id"),
            guide_name: own("tvg-name"),
            number: own("tvg-chno").or_else(|| own("channel-number")),
            logo: own("tvg-logo"),
            shift_minutes: own("tvg-shift").as_deref().and_then(shift).unwrap_or(late),
            catchup,
            groups: self.groups,
            headers: self.headers,
        })
    }
}

/// `tvg-shift` counts in hours, and half hours exist.
fn shift(text: &str) -> Option<i32> {
    let hours: f64 = text.trim().trim_start_matches('+').parse().ok()?;
    (hours.is_finite() && hours.abs() <= 24.0).then(|| (hours * 60.0).round() as i32)
}

fn groups(text: &str) -> Vec<String> {
    text.split(';').map(str::trim).filter(|g| !g.is_empty()).map(str::to_owned).collect()
}

fn tag<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let head = line.get(..name.len())?;
    head.eq_ignore_ascii_case(name).then(|| &line[name.len()..])
}

fn get<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.trim()).filter(|v| !v.is_empty())
}

/// Reads `-1 key="value" other=value,Name`. The name starts after the first comma that is not
/// inside quotes, so a comma in a group title does not cut it.
fn attributes(text: &str) -> (Vec<(String, String)>, &str) {
    let mut attrs = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        let Some(end) = rest.find(|c: char| c == '=' || c == ',' || c.is_whitespace()) else {
            return (attrs, "");
        };
        let key = &rest[..end];
        match rest.as_bytes()[end] {
            b',' => return (attrs, &rest[end + 1..]),
            b'=' => {
                rest = &rest[end + 1..];
                let (value, after) = match rest.strip_prefix('"') {
                    Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
                    None => rest.split_at(rest.find(|c: char| c == ',' || c.is_whitespace()).unwrap_or(rest.len())),
                };
                attrs.push((key.to_ascii_lowercase(), value.to_owned()));
                rest = after;
            }
            _ => rest = &rest[end..],
        }
    }
}

fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(a), Some(b)) => {
                out.push((a * 16 + b) as u8);
                i += 3;
            }
            (b, ..) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
