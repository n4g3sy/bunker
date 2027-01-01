//! What the pages of the channels show, read from the database away from the window.

use std::collections::{HashMap, HashSet};

use feeds::store::Key;
use feeds::{Origin, Result, Store};
use gpui::SharedString;
use jiff::Timestamp;
use library::Art;
use tv::guide::Programme;
use tv::pair::Finder;
use tv::playlist::{Address, Role};
use tv::words::{Quality, channel_key, is_backup, without_quality};

/// A station of a guide: the source, and its name there.
pub type Station = (i64, String);

/// What is on, by station.
pub type On = HashMap<Station, Programme>;

#[derive(Debug, PartialEq)]
pub struct Channel {
    pub name: SharedString,
    /// The name as it is searched.
    low: String,
    pub logo: Option<Art>,
    pub address: Address,
    pub headers: Vec<(String, Address)>,
    pub station: Option<Station>,
    /// As the playlist numbers it.
    pub number: Option<SharedString>,
    /// Its name in the guide according to the playlist, and its place among the channels with the same names.
    guide: String,
    nth: u32,
    pub quality: Quality,
    /// The copies of a channel have the same number, and the best one the highest rank.
    pub copy: usize,
    pub rank: (Quality, bool),
}

impl Channel {
    /// What it is remembered by.
    pub fn key(&self) -> Key {
        Key { name: self.name.to_string(), guide: self.guide.clone(), nth: self.nth }
    }

    /// Whether its name holds `query`, in small letters.
    pub fn holds(&self, query: &str) -> bool {
        self.low.contains(query)
    }
}

/// Which channels are asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Of {
    #[default]
    All,
    Favourites,
    Group(usize),
}

#[derive(Debug, PartialEq)]
pub struct Group {
    pub name: SharedString,
    low: String,
    pub logo: Option<Art>,
    /// Its channels, in the order of the playlist.
    pub channels: Vec<usize>,
}

impl Group {
    pub fn holds(&self, query: &str) -> bool {
        self.low.contains(query)
    }
}

/// Tells which channels are copies of one: they have the same name but for its quality, in the same country, and share
/// their station or their group.
#[derive(Default)]
struct Copies(HashMap<(String, Option<String>, String), usize>);

impl Copies {
    /// The number of a channel. `alone` is the one of a channel without copies.
    fn number(&mut self, channel: &tv::playlist::Channel, alone: usize) -> usize {
        let name = channel_key(&channel.name);
        if name.is_empty() {
            return alone;
        }
        let country = tv::country::country(channel);
        let group = channel.groups.first().map(|g| format!("group {}", without_quality(g)));
        let guide = channel.guide_id.as_ref().filter(|id| !id.is_empty());
        let guide = guide.map(|id| format!("guide {}", id.to_lowercase()));
        let keys: Vec<_> = [guide, Some(group.unwrap_or_default())]
            .into_iter()
            .flatten()
            .map(|by| (name.clone(), country.clone(), by))
            .collect();
        let number = keys.iter().find_map(|key| self.0.get(key)).copied().unwrap_or(alone);
        for key in keys {
            self.0.entry(key).or_insert(number);
        }
        number
    }
}

/// The channels of a playlist, without the titles and the empty events that providers put between them.
#[derive(Debug, Default, PartialEq)]
pub struct List {
    pub channels: Vec<Channel>,
    pub groups: Vec<Group>,
}

impl List {
    pub fn read(store: &Store, playlist: i64) -> Result<Self> {
        let mut guides = Vec::new();
        for source in store.sources()?.iter().filter(|s| matches!(s.origin, Origin::Guide(_))) {
            guides.push((source.id, store.stations(source.id)?));
        }
        let finders: Vec<_> = guides.iter().map(|(id, guide)| (*id, Finder::new(guide))).collect();
        let mut list = Self::default();
        let mut known: HashMap<String, usize> = HashMap::new();
        let mut same: HashMap<(String, String), u32> = HashMap::new();
        let mut copies = Copies::default();
        for channel in store.channels(playlist)? {
            if channel.role() != Role::Station {
                continue;
            }
            let station =
                finders.iter().find_map(|(id, finder)| Some((*id, finder.find(&channel, None).station()?.to_owned())));
            let copy = copies.number(&channel, list.channels.len());
            let quality = Quality::of(&channel.name);
            let rank = (quality, !is_backup(&channel.name));
            let logo = picture(channel.logo);
            for name in channel.groups {
                let at = *known.entry(name).or_insert_with_key(|name| {
                    let low = name.to_lowercase();
                    list.groups.push(Group { name: name.clone().into(), low, logo: None, channels: Vec::new() });
                    list.groups.len() - 1
                });
                let group = &mut list.groups[at];
                group.channels.push(list.channels.len());
                group.logo = group.logo.take().or_else(|| logo.clone());
            }
            let guide = channel.guide_id.unwrap_or_default();
            let count = same.entry((channel.name.clone(), guide.clone())).or_default();
            let nth = std::mem::replace(count, *count + 1);
            list.channels.push(Channel {
                low: channel.name.to_lowercase(),
                name: channel.name.into(),
                logo,
                address: channel.address,
                headers: channel.headers,
                station,
                number: channel.number.map(Into::into),
                guide,
                nth,
                quality,
                copy,
                rank,
            });
        }
        Ok(list)
    }

    /// The channels that have a star, when `keys` do.
    pub fn starred(&self, keys: &HashSet<Key>) -> HashSet<usize> {
        if keys.is_empty() {
            return HashSet::new();
        }
        (0..self.channels.len()).filter(|k| keys.contains(&self.channels[*k].key())).collect()
    }

    /// The channels to show: those of `of` whose name or programme holds `query`.
    pub fn pick(&self, of: Of, stars: &HashSet<usize>, query: &str, on: &On) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let fits = |k: &usize| {
            let Some(channel) = self.channels.get(*k) else { return false };
            query.is_empty()
                || channel.low.contains(&query)
                || self.on(*k, on).is_some_and(|p| p.title.to_lowercase().contains(&query))
        };
        match of {
            Of::Group(group) => {
                self.groups.get(group).map_or(&[][..], |g| &g.channels).iter().copied().filter(fits).collect()
            }
            Of::Favourites => (0..self.channels.len()).filter(|k| stars.contains(k)).filter(fits).collect(),
            Of::All => (0..self.channels.len()).filter(fits).collect(),
        }
    }

    pub fn groups(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        (0..self.groups.len()).filter(|g| self.groups[*g].low.contains(&query)).collect()
    }

    /// What a channel shows.
    pub fn on<'a>(&self, channel: usize, on: &'a On) -> Option<&'a Programme> {
        on.get(self.channels.get(channel)?.station.as_ref()?)
    }
}

/// The logo of a channel, when its address is one.
pub fn picture(address: Option<String>) -> Option<Art> {
    address.filter(|l| l.starts_with("http://") || l.starts_with("https://")).map(Art::Web)
}

/// What every station of every guide shows at `at`.
pub fn on_at(store: &Store, at: Timestamp) -> Result<On> {
    let mut on = On::new();
    for source in store.sources()?.iter().filter(|s| matches!(s.origin, Origin::Guide(_))) {
        // Only the title and the times are shown, and a guide has thousands of stations.
        let brief = |p| Programme { about: None, subtitle: None, categories: Vec::new(), icon: None, ..p };
        on.extend(store.on_at(source.id, at)?.into_iter().map(|(station, p)| ((source.id, station), brief(p))));
    }
    Ok(on)
}

/// How much of a programme is over, from 0 to 1.
pub fn share(programme: &Programme, at: Timestamp) -> f32 {
    let (from, to) = (programme.start.as_second(), programme.stop.as_second());
    ((at.as_second() - from) as f32 / (to - from).max(1) as f32).clamp(0., 1.)
}

/// `3 h 20 min left`.
pub fn left(programme: &Programme, at: Timestamp) -> String {
    let minutes = ((programme.stop.as_second() - at.as_second()).max(0) + 59) / 60;
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min left"),
        (h, 0) => format!("{h} h left"),
        (h, m) => format!("{h} h {m} min left"),
    }
}

/// `20013` as `20,013`.
pub fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut text = String::new();
    for (k, digit) in digits.chars().enumerate() {
        if k > 0 && (digits.len() - k).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
pub use tests::sample;

#[cfg(test)]
mod tests {
    use super::*;
    use feeds::Place;
    use feeds::fetch::Version;
    use tv::guide::Window;

    const LIST: &str = r#"#EXTM3U
#EXTINF:-1 tvg-id="" group-title="News",##### NEWS #####
http://h/0
#EXTINF:-1 tvg-id="dw.de" tvg-logo="http://l/dw.png" group-title="News",DW News
http://h/1
#EXTINF:-1 group-title="Sport;News",Sports One
http://h/2
#EXTINF:-1 group-title="Sport",Arena 2: No Event Today
http://h/3
"#;
    const GUIDE: &str = r#"<tv><channel id="dw.de"><display-name>DW</display-name></channel>
<programme start="20261221100000 +0000" stop="20261221113000 +0000" channel="dw.de"><title>The Day</title></programme>
<programme start="20261221113000 +0000" stop="20261221120000 +0000" channel="dw.de"><title>Later</title></programme></tv>"#;

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    pub fn sample() -> (Store, List) {
        let mut store = Store::in_memory().unwrap();
        let list = store.add("l", &Origin::Playlist(Place::File("l".into()))).unwrap();
        let guide = store.add("g", &Origin::Guide(Place::File("g".into()))).unwrap();
        store.put_channels(list, &tv::playlist::parse(LIST), &Version::default()).unwrap();
        let day = Window { from: at("2026-12-21T00:00:00Z"), to: at("2026-12-22T00:00:00Z") };
        store.put_guide(guide, GUIDE.as_bytes(), day, &Version::default()).unwrap();
        let read = List::read(&store, list).unwrap();
        (store, read)
    }

    #[test]
    fn only_what_plays_is_listed_under_its_groups() {
        let (_, list) = sample();
        let names: Vec<_> = list.channels.iter().map(|c| c.name.as_ref()).collect();
        assert_eq!(names, ["DW News", "Sports One"]);
        let news = list.groups.iter().find(|g| g.name == "News").unwrap();
        assert_eq!(news.channels, [0, 1]);
        assert_eq!(news.logo, Some(Art::Web("http://l/dw.png".into())));
        assert_eq!(list.groups("spo").len(), 1);
    }

    #[test]
    fn a_channel_is_found_by_its_name_and_by_what_it_shows() {
        let (store, list) = sample();
        let on = on_at(&store, at("2026-12-21T11:00:00Z")).unwrap();
        assert_eq!(list.on(0, &on).unwrap().title, "The Day");
        assert_eq!(list.on(1, &on), None);
        let stars = HashSet::from([1]);
        assert_eq!(list.pick(Of::All, &stars, " the DAY", &on), [0]);
        assert_eq!(list.pick(Of::All, &stars, "sports", &on), [1]);
        assert_eq!(list.pick(Of::All, &stars, "", &on), [0, 1]);
        let sport = list.groups.iter().position(|g| g.name == "Sport").unwrap();
        assert_eq!(list.pick(Of::Group(sport), &stars, "", &on), [1]);
        assert_eq!(list.pick(Of::Favourites, &stars, "", &on), [1]);
        assert!(list.pick(Of::Favourites, &stars, "dw", &on).is_empty());
        // It ends when the next one starts, and not before.
        let next = on_at(&store, at("2026-12-21T11:30:00Z")).unwrap();
        assert_eq!(list.on(0, &next).unwrap().title, "Later");
        assert!(on_at(&store, at("2026-12-21T12:00:00Z")).unwrap().is_empty());
    }

    #[test]
    fn a_star_finds_its_channel_among_those_with_the_same_name() {
        let twice = "#EXTM3U\n#EXTINF:-1 tvg-id=\"a\",News\nhttp://h/1\n#EXTINF:-1 tvg-id=\"a\",News\nhttp://h/2\n\
                     #EXTINF:-1 tvg-id=\"b\",News\nhttp://h/3\n";
        let mut store = Store::in_memory().unwrap();
        let id = store.add("l", &Origin::Playlist(Place::File("l".into()))).unwrap();
        store.put_channels(id, &tv::playlist::parse(twice), &Version::default()).unwrap();
        let list = List::read(&store, id).unwrap();
        store.favour(id, &list.channels[1].key(), true).unwrap();
        assert_eq!(list.starred(&store.favourites(id).unwrap()), HashSet::from([1]));
    }

    #[test]
    fn what_is_left_of_a_programme() {
        let (store, list) = sample();
        let now = at("2026-12-21T10:09:00Z");
        let on = on_at(&store, now).unwrap();
        let programme = list.on(0, &on).unwrap();
        assert_eq!(left(programme, now), "1 h 21 min left");
        assert!((share(programme, now) - 0.1).abs() < 0.001);
        assert_eq!(share(programme, at("2026-12-22T00:00:00Z")), 1.);
        assert_eq!(left(programme, at("2026-12-21T10:30:00Z")), "1 h left");
    }

    #[test]
    fn large_numbers_are_cut_in_threes() {
        assert_eq!([7, 999, 1000, 20013, 1234567].map(thousands), ["7", "999", "1,000", "20,013", "1,234,567"]);
    }
}
