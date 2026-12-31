//! What the pages of the channels show, read from the database away from the window.

use std::collections::HashMap;

use feeds::{Origin, Result, Store};
use gpui::SharedString;
use jiff::Timestamp;
use library::Art;
use tv::guide::Programme;
use tv::pair::Finder;
use tv::playlist::{Address, Role};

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
}

#[derive(Debug, PartialEq)]
pub struct Group {
    pub name: SharedString,
    low: String,
    pub logo: Option<Art>,
    /// Its channels, in the order of the playlist.
    pub channels: Vec<usize>,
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
        for channel in store.channels(playlist)? {
            if channel.role() != Role::Station {
                continue;
            }
            let station =
                finders.iter().find_map(|(id, finder)| Some((*id, finder.find(&channel, None).station()?.to_owned())));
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
            list.channels.push(Channel {
                low: channel.name.to_lowercase(),
                name: channel.name.into(),
                logo,
                address: channel.address,
                headers: channel.headers,
                station,
            });
        }
        Ok(list)
    }

    /// The channels to show: those of a group, or every one of them, whose name or programme holds `query`.
    pub fn pick(&self, group: Option<usize>, query: &str, on: &On) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let fits = |k: &usize| {
            let Some(channel) = self.channels.get(*k) else { return false };
            query.is_empty()
                || channel.low.contains(&query)
                || self.on(*k, on).is_some_and(|p| p.title.to_lowercase().contains(&query))
        };
        match group.and_then(|g| self.groups.get(g)) {
            Some(group) => group.channels.iter().copied().filter(fits).collect(),
            None => (0..self.channels.len()).filter(fits).collect(),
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
        assert_eq!(list.pick(None, " the DAY", &on), [0]);
        assert_eq!(list.pick(None, "sports", &on), [1]);
        assert_eq!(list.pick(None, "", &on), [0, 1]);
        let sport = list.groups.iter().position(|g| g.name == "Sport");
        assert_eq!(list.pick(sport, "", &on), [1]);
        // It ends when the next one starts, and not before.
        let next = on_at(&store, at("2026-12-21T11:30:00Z")).unwrap();
        assert_eq!(list.on(0, &next).unwrap().title, "Later");
        assert!(on_at(&store, at("2026-12-21T12:00:00Z")).unwrap().is_empty());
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
