//! What comes out and what was watched, cut in days: those of this PC, wherever it is said to be.

use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};
use library::diary::Watched;
use library::{Art, Library, Remote};
use silo::types::CalendarEvent;

use crate::data::day_and_month;
use crate::i18n::{french, tr};

/// Episodes marked this close to one another were not watched one by one.
const TOGETHER: i64 = 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub date: Date,
    pub things: Vec<Thing>,
}

/// A picture in a day.
#[derive(Clone, Debug, PartialEq)]
pub struct Thing {
    /// The same when the page is read again.
    pub id: String,
    /// In the library.
    pub title: Option<usize>,
    /// Season and identifier of the episode it opens.
    pub episode: Option<(u32, String)>,
    pub art: Option<Art>,
    pub name: String,
    pub note: String,
    /// The same in few letters.
    pub short: String,
    pub time: String,
    pub progress: f32,
}

/// What comes out, in the order of the server. A season that comes out at once is one picture.
pub fn coming(library: &Library, events: &[CalendarEvent], zone: &TimeZone) -> Vec<Day> {
    let mut days: Vec<(Day, Vec<(&CalendarEvent, usize)>)> = Vec::new();
    for event in events {
        // The server was told where this PC is.
        let Ok(date) = event.local_air_date.parse::<Date>() else { continue };
        if days.last().is_none_or(|(day, _)| day.date != date) {
            days.push((Day { date, things: Vec::new() }, Vec::new()));
        }
        let Some((_, found)) = days.last_mut() else { continue };
        let same = |(first, _): &&mut (&CalendarEvent, usize)| {
            first.series_id.is_some()
                && (&first.series_id, first.season_number) == (&event.series_id, event.season_number)
        };
        match found.iter_mut().find(same) {
            Some((_, count)) => *count += 1,
            None => found.push((event, 1)),
        }
    }
    let days = days.into_iter().map(|(mut day, found)| {
        day.things = found.into_iter().map(|(event, count)| release(library, event, count, zone)).collect();
        day
    });
    days.collect()
}

fn release(library: &Library, event: &CalendarEvent, count: usize, zone: &TimeZone) -> Thing {
    let title = library.on_silo(event.series_id.as_deref().unwrap_or(&event.content_id));
    let art = title.and_then(|t| library.titles[t].poster.clone());
    let has = |badge: &str| event.badges.iter().any(|b| b == badge);
    let note = match (event.season_number, event.episode_number) {
        (Some(season), Some(_)) if count > 1 => {
            format!("{}, {count} {}", season_name(season), tr("épisodes", "episodes"))
        }
        (Some(season), Some(episode)) => one_episode(season, episode),
        (Some(season), None) => season_name(season),
        _ if has("digital") => tr("Sortie numérique", "Digital release").to_owned(),
        _ if has("physical") => tr("Sortie en disque", "Disc release").to_owned(),
        _ => tr("Film", "Movie").to_owned(),
    };
    let at = event.air_at.as_deref().and_then(|at| at.parse::<Timestamp>().ok());
    let time = match (at, event.air_time.as_deref().and_then(|t| t.split_once(':'))) {
        (Some(at), _) => clock(at, zone),
        (_, Some((h, m))) => time(h.trim_start_matches('0'), m),
        _ => String::new(),
    };
    let short = match (event.season_number, event.episode_number) {
        (Some(season), Some(_)) if count > 1 => {
            format!("S{season}, {count} {}", tr("épisodes", "episodes"))
        }
        (Some(season), Some(episode)) => format!("S{season} E{episode}"),
        _ => note.clone(),
    };
    Thing {
        id: format!("{}:{}", event.content_id, event.local_air_date),
        title,
        // One that is not out yet has no card to show.
        episode: event.season_number.filter(|_| title.is_some()).map(|season| (season, event.content_id.clone())),
        art: art.or_else(|| event.poster_url.clone().map(|url| Art::Silo(Remote(url)))),
        name: event.title.clone(),
        note,
        short,
        time,
        progress: 0.,
    }
}

/// What was watched, last first. The episodes marked at once are one picture.
pub fn watched(library: &Library, all: &[Watched], zone: &TimeZone) -> Vec<Day> {
    let mut days: Vec<(Date, Vec<Vec<&Watched>>)> = Vec::new();
    for one in all {
        let date = one.at.to_zoned(zone.clone()).date();
        if days.last().is_none_or(|(last, _)| *last != date) {
            days.push((date, Vec::new()));
        }
        let Some((_, found)) = days.last_mut() else { continue };
        let season = |w: &Watched| w.episode.as_ref().map(|e| e.season);
        let with = found.last_mut().filter(|run| {
            run.last().is_some_and(|last| {
                last.title == one.title
                    && season(last).is_some()
                    && season(last) == season(one)
                    && last.at.as_second() - one.at.as_second() < TOGETHER
            })
        });
        match with {
            Some(run) => run.push(one),
            None => found.push(vec![one]),
        }
    }
    let days = days.into_iter().map(|(date, found)| {
        let things = found.iter().filter_map(|run| play(library, run, zone)).collect();
        Day { date, things }
    });
    days.filter(|day| !day.things.is_empty()).collect()
}

fn play(library: &Library, run: &[&Watched], zone: &TimeZone) -> Option<Thing> {
    let last = run.first()?;
    let title = library.find(&last.title)?;
    let film = &library.titles[title];
    let still = last.episode.as_ref().and_then(|e| e.image.clone());
    let numbers = || run.iter().filter_map(|w| w.episode.as_ref()).map(|e| e.number);
    let note = match (&last.episode, numbers().min(), numbers().max()) {
        (Some(e), Some(from), Some(to)) if run.len() > 1 && (to - from) as usize + 1 == run.len() => {
            format!("{}, {} {from} {} {to}", season_name(e.season), tr("épisodes", "episodes"), tr("à", "to"))
        }
        (Some(e), ..) if run.len() > 1 => {
            format!("{}, {} {}", season_name(e.season), run.len(), tr("épisodes", "episodes"))
        }
        (Some(e), ..) => one_episode(e.season, e.number),
        _ if film.is_series() => tr("Série", "Series").to_owned(),
        _ => tr("Film", "Movie").to_owned(),
    };
    // Of several, the page opens on the first.
    let first = run.last().unwrap_or(last);
    Some(Thing {
        id: last.id.clone(),
        title: Some(title),
        episode: first.episode.as_ref().map(|e| (e.season, first.id.clone())),
        art: still.or_else(|| film.backdrop.clone()).or_else(|| film.poster.clone()),
        name: film.title.clone(),
        short: String::new(),
        note,
        time: clock(last.at, zone),
        progress: last.progress,
    })
}

fn season_name(season: u32) -> String {
    if season == 0 { tr("Bonus", "Specials").to_owned() } else { format!("{} {season}", tr("Saison", "Season")) }
}

fn one_episode(season: u32, episode: u32) -> String {
    format!("{}, {} {episode}", season_name(season), tr("épisode", "episode"))
}

/// `21 h 40`.
pub fn clock(at: Timestamp, zone: &TimeZone) -> String {
    let at = at.to_zoned(zone.clone());
    time(&at.hour().to_string(), &format!("{:02}", at.minute()))
}

fn time(hour: &str, minute: &str) -> String {
    let hour = if hour.is_empty() { "0" } else { hour };
    if french() { format!("{hour} h {minute}") } else { format!("{hour}:{minute}") }
}

/// `Mer`.
pub fn short_day(date: Date) -> &'static str {
    match date.weekday() {
        Weekday::Monday => tr("Lun", "Mon"),
        Weekday::Tuesday => tr("Mar", "Tue"),
        Weekday::Wednesday => tr("Mer", "Wed"),
        Weekday::Thursday => tr("Jeu", "Thu"),
        Weekday::Friday => tr("Ven", "Fri"),
        Weekday::Saturday => tr("Sam", "Sat"),
        Weekday::Sunday => tr("Dim", "Sun"),
    }
}

/// `janvier`.
pub fn month_name(date: Date) -> String {
    day_and_month(date).split(' ').find(|part| !part.starts_with(|c: char| c.is_ascii_digit())).unwrap_or("").to_owned()
}

/// `Demain`, or `Mercredi`.
pub fn day_name(date: Date, today: Date) -> &'static str {
    match (date - today).get_days() {
        0 => tr("Aujourd’hui", "Today"),
        1 => tr("Demain", "Tomorrow"),
        -1 => tr("Hier", "Yesterday"),
        _ => match date.weekday() {
            Weekday::Monday => tr("Lundi", "Monday"),
            Weekday::Tuesday => tr("Mardi", "Tuesday"),
            Weekday::Wednesday => tr("Mercredi", "Wednesday"),
            Weekday::Thursday => tr("Jeudi", "Thursday"),
            Weekday::Friday => tr("Vendredi", "Friday"),
            Weekday::Saturday => tr("Samedi", "Saturday"),
            Weekday::Sunday => tr("Dimanche", "Sunday"),
        },
    }
}

/// `21 janvier`, and its year when another one could be meant.
pub fn day_date(date: Date, today: Date) -> String {
    let near = (date - today).get_days().abs() < 183;
    let comma = if french() { "" } else { "," };
    if near { day_and_month(date) } else { format!("{}{comma} {}", day_and_month(date), date.year()) }
}

/// `28 décembre au 24 janvier`.
pub fn between(first: Date, last: Date, today: Date) -> String {
    let from = match first.month() == last.month() {
        true if !french() => return format!("{} to {}", day_and_month(first), last.day()),
        true if first.day() == 1 => "1er".to_owned(),
        true => first.day().to_string(),
        false => day_and_month(first),
    };
    format!("{from} {} {}", tr("au", "to"), day_date(last, today))
}

/// The Monday of the week of a day, some weeks later or earlier.
pub fn monday(date: Date, weeks: i64) -> Date {
    let since = i64::from(date.weekday().to_monday_zero_offset());
    date.saturating_add(Span::new().days(weeks * 7 - since))
}

#[cfg(test)]
mod tests {
    use library::diary::Episode;
    use library::{Kind, Title};
    use serde_json::json;

    use super::*;

    fn day(iso: &str) -> Date {
        iso.parse().unwrap()
    }

    fn zone(name: &str) -> TimeZone {
        TimeZone::get(name).unwrap()
    }

    fn library() -> Library {
        let title = |id: &str, kind| Title {
            id: format!("silo:{id}"),
            silo: Some(id.into()),
            kind,
            title: id.to_uppercase(),
            by: String::new(),
            year: 2020,
            minutes: 100.,
            progress: 0.,
            overview: String::new(),
            poster: None,
            backdrop: None,
            logo: None,
            scenes: vec![],
            file: None,
            here: false,
            next: None,
            wanted: false,
            liked: false,
            seen: false,
            genres: vec![],
            rating: 0.,
            age: String::new(),
            rated: 0,
            added: String::new(),
            folded: String::new(),
        };
        Library::new(vec![title("film", Kind::Film), title("serie", Kind::Series)])
    }

    fn seen(id: &str, at: &str, episode: Option<(u32, u32)>) -> Watched {
        let title = if episode.is_some() { "silo:serie" } else { "silo:film" };
        let episode = episode.map(|(season, number)| Episode { season, number, name: String::new(), image: None });
        Watched { id: id.into(), title: title.into(), at: at.parse().unwrap(), episode, progress: 0. }
    }

    #[test]
    fn a_night_belongs_to_the_day_it_was_here() {
        let library = library();
        // Half past eleven in the evening in Paris, then half past midnight.
        let all = [seen("b", "2026-12-28T23:30:00Z", None), seen("a", "2026-12-28T22:30:00Z", None)];
        let dates = |name: &str| -> Vec<Date> {
            watched(&library, &all, &zone(name)).into_iter().map(|day| day.date).collect()
        };
        assert_eq!(dates("Europe/Paris"), [day("2026-12-29"), day("2026-12-28")]);
        assert_eq!(dates("America/New_York"), [day("2026-12-28")]);
        assert_eq!(dates("Asia/Tokyo"), [day("2026-12-29")]);
        let paris = watched(&library, &all, &zone("Europe/Paris"));
        assert_eq!((paris[0].things[0].time.as_str(), paris[1].things[0].time.as_str()), ("0 h 30", "23 h 30"));
        // The night the clocks change has an hour twice, and is one day.
        let all = [seen("b", "2026-10-25T01:30:00Z", None), seen("a", "2026-10-25T00:30:00Z", None)];
        let night = watched(&library, &all, &zone("Europe/Paris"));
        assert_eq!((night.len(), night[0].things.len()), (1, 2));
        assert_eq!(night[0].things[0].time, night[0].things[1].time);
    }

    #[test]
    fn episodes_marked_at_once_are_one_picture() {
        let library = library();
        let all = [
            seen("s:2:1", "2026-12-20T20:00:30Z", Some((2, 1))),
            seen("s:1:3", "2026-12-20T20:00:20Z", Some((1, 3))),
            seen("s:1:2", "2026-12-20T20:00:20Z", Some((1, 2))),
            seen("s:1:1", "2026-12-20T20:00:00Z", Some((1, 1))),
            seen("s:1:0", "2026-12-20T18:00:00Z", Some((1, 4))),
            seen("gone", "2026-12-20T17:00:00Z", None),
        ];
        let days = watched(&library, &all, &TimeZone::UTC);
        let notes: Vec<_> = days[0].things.iter().map(|t| t.note.as_str()).collect();
        assert_eq!(notes, ["Saison 2, épisode 1", "Saison 1, épisodes 1 à 3", "Saison 1, épisode 4", "Film"]);
        assert_eq!(days[0].things[1].episode, Some((1, "s:1:1".into())));
        // What left the library has nothing to show.
        assert!(watched(&Library::default(), &all, &TimeZone::UTC).is_empty());
    }

    #[test]
    fn what_comes_out_says_when_it_does_here() {
        let library = library();
        let event = |id: &str, date: &str, more: serde_json::Value| -> CalendarEvent {
            let mut event = json!({ "title": "x", "local_air_date": date, "content_id": id, "type": "episode" });
            event.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            serde_json::from_value(event).unwrap()
        };
        let episode = |n: u32, more: serde_json::Value| {
            let mut all = json!({ "series_id": "serie", "season_number": 2, "episode_number": n });
            all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            event(&format!("serie:2:{n}"), "2026-12-30", all)
        };
        let events = [
            episode(1, json!({ "air_at": "2026-12-30T02:00:00Z", "air_time": "21:00" })),
            event("film", "2026-12-30", json!({ "badges": ["digital"] })),
            event("other", "2026-12-31", json!({ "series_id": "other", "season_number": 3 })),
            event("late", "2027-01-02", json!({ "air_time": "00:05" })),
        ];
        let days = coming(&library, &events, &zone("Europe/Paris"));
        assert_eq!(days.iter().map(|d| d.things.len()).collect::<Vec<_>>(), [2, 1, 1]);
        let told: Vec<_> = days.iter().flat_map(|d| &d.things).map(|t| (t.note.as_str(), t.time.as_str())).collect();
        let all = [("Saison 2, épisode 1", "3 h 00"), ("Sortie numérique", ""), ("Saison 3", ""), ("Film", "0 h 05")];
        assert_eq!(told, all);
        assert_eq!(days[0].things[0].title, Some(1));
        assert!(days[1].things[0].title.is_none() && days[1].things[0].episode.is_none());
        let whole = [episode(1, json!({})), episode(2, json!({})), episode(3, json!({}))];
        let days = coming(&library, &whole, &TimeZone::UTC);
        assert_eq!((days[0].things.len(), days[0].things[0].note.as_str()), (1, "Saison 2, 3 épisodes"));
    }

    #[test]
    fn days_have_the_names_people_use() {
        let today = day("2026-12-29");
        let name = |iso: &str| (day_name(day(iso), today), day_date(day(iso), today));
        assert_eq!(name("2026-12-29"), ("Aujourd’hui", "29 décembre".into()));
        assert_eq!(name("2026-12-28").0, "Hier");
        assert_eq!(name("2027-01-01"), ("Vendredi", "1er janvier".into()), "the next one, whatever its year");
        assert_eq!(name("2025-12-29"), ("Lundi", "29 décembre 2025".into()));
        let start = monday(today, 0);
        assert_eq!(start, day("2026-12-28"));
        assert_eq!((monday(start, 4), monday(start, -4)), (day("2027-01-25"), day("2026-11-30")));
        assert_eq!(between(start, day("2027-01-24"), today), "28 décembre au 24 janvier");
        assert_eq!(between(day("2027-02-01"), day("2027-02-28"), today), "1er au 28 février");
    }
}
