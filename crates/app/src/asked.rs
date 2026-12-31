//! The requests as the user reads them: where each one is, what comes next, and what can be done about it.

use std::cmp::Reverse;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use library::{Art, Library, Remote};
use silo::types::{MediaRequest, MediaRequestCreate, RequestDownload};

use crate::backend::Asked;
use crate::diary::{clock, day_date, day_name};
use crate::i18n::{count, french, length, tr};

/// What arrived is told for this many days.
const FRESH: i64 = 14;
/// Figures of a download older than this say nothing, in seconds.
const STALE: i64 = 600;
/// What was downloaded is in the library after this time, in seconds, or something took it away.
const SCANNED: i64 = 3600;
/// Absent for longer than this, it was deleted: the request is over, although Silo goes on saying that it is coming.
const DELETED: i64 = 12 * 3600;

#[derive(Clone, Debug)]
pub struct Request {
    pub id: String,
    /// `movie` or `series`, and its TMDB identifier.
    pub key: (String, i64),
    /// In the library.
    pub title: Option<usize>,
    pub art: Option<Art>,
    pub name: String,
    pub facts: String,
    pub status: String,
    /// Download progress, from 0 to 1.
    pub done: Option<f32>,
    pub stage: Stage,
    pub leave: Leave,
    pub steps: Vec<Step>,
    /// What to send to ask again.
    pub again: Option<MediaRequestCreate>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// It will not come by itself.
    Trouble,
    Coming,
    Here,
}

/// How a request goes away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leave {
    /// The server takes it back.
    Cancel,
    /// It failed: the server forgets it.
    Forget,
    /// The server keeps it, the list does not. When it is already sent, it may still arrive.
    Hide { sent: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub name: String,
    pub note: String,
    pub mark: Mark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Done,
    Now,
    Wrong,
    Next,
}

/// The requests to show, those with a trouble first, and how many the user hid.
pub fn requests(library: &Library, asked: &Asked, now: Timestamp, zone: &TimeZone) -> (Vec<Request>, usize) {
    let mut hidden = 0;
    let mut shown: Vec<Request> = Vec::new();
    for r in asked.all.iter().filter(|r| r.state != "cancelled") {
        let one = read(library, r, now, zone);
        let old = one.stage == Stage::Here && since(r.completed_at.as_ref(), now).is_none_or(|s| s > FRESH * 86400);
        if old || absent(r, now).is_some_and(|s| s > DELETED) {
            continue;
        }
        // One that was hidden and then failed is told again. One that arrived as well as expected is not.
        if asked.hidden.get(&r.id).is_some_and(|state| *state == r.state || one.stage != Stage::Trouble) {
            hidden += 1;
        } else {
            shown.push(one);
        }
    }
    shown.sort_by_key(|r| (r.stage, Reverse(r.done.is_some())));
    (shown, hidden)
}

fn since(at: Option<&String>, now: Timestamp) -> Option<i64> {
    let at: Timestamp = at?.parse().ok()?;
    Some(now.duration_since(at).as_secs())
}

/// How long ago what is not in the library was downloaded, in seconds.
fn absent(r: &MediaRequest, now: Timestamp) -> Option<i64> {
    let over = r.status == "completed" && r.state == "processing";
    since(Some(r.completed_at.as_ref().unwrap_or(&r.updated_at)), now).filter(|_| over)
}

fn read(library: &Library, r: &MediaRequest, now: Timestamp, zone: &TimeZone) -> Request {
    let title = r.library_content_id.as_deref().and_then(|id| library.on_silo(id));
    let art = title.and_then(|t| library.titles[t].poster.clone());
    let art = art.or_else(|| r.poster_url.clone().map(|url| Art::Silo(Remote(url))));
    let seasons = seasons(&r.seasons);
    let kind = if r.media_type == "series" { tr("Série", "Series") } else { tr("Film", "Movie") };
    let year = r.year.map(|y| y.to_string());
    let by = r.requested_by_profile_id.as_ref().map(|_| tr("par un autre profil", "by another profile").to_owned());
    let facts: Vec<String> = [Some(kind.to_owned()), year, seasons.clone(), by].into_iter().flatten().collect();
    let name = [Some(r.title.clone()), seasons].into_iter().flatten().collect::<Vec<_>>().join(", ");

    let download = r.download.as_ref();
    let fresh = download.filter(|d| since(d.updated_at.as_ref(), now).is_none_or(|s| s < STALE));
    let (stage, status) = match r.state.as_str() {
        "available" => (Stage::Here, tr("À voir maintenant", "Ready to watch").to_owned()),
        "declined" => (Stage::Trouble, tr("Refusée", "Declined").to_owned()),
        "failed" => (Stage::Trouble, tr("Échec", "Failed").to_owned()),
        "pending" => (Stage::Coming, tr("En attente d’accord", "Waiting for approval").to_owned()),
        _ if absent(r, now).is_some_and(|s| s > SCANNED) => {
            let text = tr("Téléchargée, mais absente de la bibliothèque", "Downloaded, but not in the library");
            (Stage::Trouble, text.to_owned())
        }
        _ if r.status == "completed" => {
            (Stage::Coming, tr("Téléchargée, rangement en cours", "Downloaded, almost there").to_owned())
        }
        state => match download {
            Some(d) if d.phase == "import_blocked" => {
                (Stage::Trouble, tr("Téléchargé, mais bloqué au rangement", "Downloaded, but stuck").to_owned())
            }
            Some(d) => (Stage::Coming, downloading(d, fresh.is_some(), now)),
            None if state == "partially_available" => (Stage::Coming, arrived(r)),
            None => (Stage::Coming, searching(r, now, zone)),
        },
    };
    let done = fresh.and_then(|d| d.percent).map(|p| (p as f32 / 100.).clamp(0., 1.));
    let unsent = r.targets.iter().all(|t| t.status == "failed");
    let lost = r.state == "processing" && stage == Stage::Trouble && r.status == "completed";
    let other = r.requested_by_profile_id.is_some();
    let leave = match r.state.as_str() {
        _ if lost => Leave::Hide { sent: false },
        // The server would let this profile take back what another one asked for. That is not for a click here.
        _ if other => Leave::Hide { sent: false },
        "pending" => Leave::Cancel,
        "approved" if unsent => Leave::Cancel,
        // Some of it was there before, and nothing was sent.
        "partially_available" if unsent && r.status == "approved" => Leave::Cancel,
        "failed" if r.targets.iter().all(|t| t.status != "completed") => Leave::Forget,
        "available" | "declined" | "failed" => Leave::Hide { sent: false },
        _ => Leave::Hide { sent: true },
    };
    let again = (!other && (r.state == "failed" || lost)).then(|| MediaRequestCreate {
        media_type: r.media_type.clone(),
        tmdb_id: r.tmdb_id,
        title: r.title.clone(),
        year: r.year,
        poster_path: r.poster_path.clone(),
        seasons: r.seasons.clone(),
    });
    let steps = steps(r, &status, stage, fresh, now, zone);
    let key = (r.media_type.clone(), r.tmdb_id);
    Request {
        id: r.id.clone(),
        key,
        title,
        art,
        name,
        facts: facts.join(", "),
        status,
        done,
        stage,
        leave,
        steps,
        again,
    }
}

/// `saison 2`, `saisons 2 à 4`.
fn seasons(all: &[u32]) -> Option<String> {
    match all {
        [] => None,
        [one] => Some(format!("{} {one}", tr("saison", "season"))),
        [first, .., last] if (last - first) as usize == all.len() - 1 => {
            Some(format!("{} {first} {} {last}", tr("saisons", "seasons"), tr("à", "to")))
        }
        all => {
            let all: Vec<String> = all.iter().map(u32::to_string).collect();
            Some(format!("{} {}", tr("saisons", "seasons"), all.join(", ")))
        }
    }
}

fn downloading(d: &RequestDownload, fresh: bool, now: Timestamp) -> String {
    let left = d.estimated_completion_at.as_ref().and_then(|at| at.parse::<Timestamp>().ok());
    let left = left.map(|at| at.duration_since(now).as_secs()).filter(|s| fresh && *s > 0);
    match d.phase.as_str() {
        "queued" => tr("Dans la file de téléchargement", "Queued for download").to_owned(),
        "paused" => tr("Téléchargement en pause", "Download paused").to_owned(),
        "stalled" => tr("Téléchargement bloqué, personne ne l’envoie", "Download stalled").to_owned(),
        "importing" => tr("Téléchargé, rangement en cours", "Downloaded, almost there").to_owned(),
        _ => match left {
            Some(s) => {
                let time = length((s as f32 / 60.).ceil());
                format!("{} {time}", tr("Téléchargement, encore", "Downloading, left:"))
            }
            None => tr("Téléchargement", "Downloading").to_owned(),
        },
    }
}

fn arrived(r: &MediaRequest) -> String {
    let (here, all) =
        r.season_progress.iter().fold((0, 0), |(h, a), s| (h + s.episodes_available, a + s.episodes_aired));
    if all == 0 {
        return tr("Une partie est arrivée", "Partly there").to_owned();
    }
    let all = count(all as usize, ("épisode", "episode"), ("épisodes", "episodes"));
    if french() { format!("{here} sur {all}") } else { format!("{here} of {all}") }
}

/// Sent, and nothing downloads yet.
fn searching(r: &MediaRequest, now: Timestamp, zone: &TimeZone) -> String {
    if r.state == "approved" {
        return tr("Acceptée, bientôt envoyée", "Approved, about to be sent").to_owned();
    }
    let date = |at: Timestamp| at.to_zoned(zone.clone()).date();
    let sent = r.approved_at.as_ref().unwrap_or(&r.updated_at).parse::<Timestamp>().ok();
    match sent.map(|sent| (date(now) - date(sent)).get_days()) {
        Some(1) => tr("En recherche depuis hier", "Searching since yesterday").to_owned(),
        Some(days) if days > 1 => {
            format!("{} {}", tr("En recherche depuis", "Searching for"), count(days as usize, DAY, DAYS))
        }
        _ => tr("En recherche", "Searching").to_owned(),
    }
}

const DAY: (&str, &str) = ("jour", "day");
const DAYS: (&str, &str) = ("jours", "days");

/// The life of a request, from its first day to the library.
fn steps(
    r: &MediaRequest,
    status: &str,
    stage: Stage,
    fresh: Option<&RequestDownload>,
    now: Timestamp,
    zone: &TimeZone,
) -> Vec<Step> {
    let today = now.to_zoned(zone.clone()).date();
    let when = |at: Option<&String>| {
        let Some(at) = at.and_then(|at| at.parse::<Timestamp>().ok()) else { return String::new() };
        let date = at.to_zoned(zone.clone()).date();
        let near = (today - date).get_days() < 6;
        let day = if near { day_name(date, today).to_owned() } else { day_date(date, today) };
        format!("{day}, {}", clock(at, zone))
    };
    let step = |name: &str, note: String, mark| Step { name: name.to_owned(), note, mark };
    let why = |text: Option<&String>| text.cloned().unwrap_or_default();
    let mut all = vec![step(tr("Demandée", "Requested"), when(Some(&r.created_at)), Mark::Done)];
    let next = step(tr("Dans la bibliothèque", "In the library"), String::new(), Mark::Next);
    match r.state.as_str() {
        "pending" => {
            all.push(step(status, String::new(), Mark::Now));
            all.push(step(tr("Téléchargement", "Download"), String::new(), Mark::Next));
            all.push(next);
            return all;
        }
        "declined" => {
            all.push(step(status, why(r.outcome_reason.as_ref()), Mark::Wrong));
            return all;
        }
        _ => {}
    }
    if r.approved_at.is_some() {
        all.push(step(tr("Acceptée", "Approved"), when(r.approved_at.as_ref()), Mark::Done));
    }
    match r.state.as_str() {
        "failed" => all.push(step(status, why(r.last_error.as_ref()), Mark::Wrong)),
        "available" => {
            all.push(step(tr("Dans la bibliothèque", "In the library"), when(r.completed_at.as_ref()), Mark::Done));
        }
        _ => {
            let size = fresh.and_then(|d| {
                let (all, left) = (d.bytes_total?, d.bytes_left?);
                Some(format!("{} {} {}", gigabytes(all.saturating_sub(left)), tr("sur", "of"), size(all)))
            });
            all.push(step(
                status,
                size.unwrap_or_default(),
                if stage == Stage::Trouble { Mark::Wrong } else { Mark::Now },
            ));
            all.push(next);
        }
    }
    all
}

fn gigabytes(bytes: u64) -> String {
    let text = format!("{:.1}", bytes as f64 / 1e9);
    if french() { text.replace('.', ",") } else { text }
}

fn size(bytes: u64) -> String {
    format!("{} {}", gigabytes(bytes), tr("Go", "GB"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(state: &str) -> MediaRequest {
        serde_json::from_value(serde_json::json!({
            "id": state, "title": "Phare", "media_type": "series", "tmdb_id": 7, "seasons": [2], "state": state,
            "created_at": "2026-12-26T20:04:00Z", "approved_at": "2026-12-27T09:00:00Z",
            "updated_at": "2026-12-27T09:00:00Z",
        }))
        .unwrap()
    }

    fn now() -> Timestamp {
        "2026-12-30T12:00:00Z".parse().unwrap()
    }

    fn one(r: &MediaRequest) -> Request {
        read(&Library::default(), r, now(), &TimeZone::UTC)
    }

    #[test]
    fn each_state_says_where_it_is_and_what_can_be_done() {
        let sent = |r: &mut MediaRequest| r.targets = vec![silo::types::RequestTarget { status: "queued".into() }];
        let mut searched = asked("processing");
        sent(&mut searched);
        for (r, status, leave) in [
            (asked("pending"), "En attente d’accord", Leave::Cancel),
            (asked("approved"), "Acceptée, bientôt envoyée", Leave::Cancel),
            (searched, "En recherche depuis 3 jours", Leave::Hide { sent: true }),
            (asked("failed"), "Échec", Leave::Forget),
            (asked("declined"), "Refusée", Leave::Hide { sent: false }),
            (asked("available"), "À voir maintenant", Leave::Hide { sent: false }),
        ] {
            let read = one(&r);
            assert_eq!((read.status.as_str(), read.leave), (status, leave), "{}", r.state);
            assert_eq!(read.again.is_some(), r.state == "failed");
        }
        let mut part = asked("partially_available");
        part.status = "approved".into();
        assert_eq!(one(&part).leave, Leave::Cancel, "nothing was sent");
        for state in ["pending", "approved", "failed"] {
            let mut other = asked(state);
            other.requested_by_profile_id = Some("pr-alex".into());
            let read = one(&other);
            assert_eq!((read.leave, read.again.is_some()), (Leave::Hide { sent: false }, false), "{state}");
        }
        let steps = one(&asked("pending")).steps;
        assert_eq!((steps[0].note.as_str(), steps[1].mark), ("Samedi, 20 h 04", Mark::Now));
    }

    #[test]
    fn a_download_tells_what_is_left_while_it_is_known() {
        let mut r = asked("processing");
        r.download = serde_json::from_value(serde_json::json!({
            "phase": "downloading", "percent": 42, "bytes_total": 8_000_000_000_u64, "bytes_left": 4_640_000_000_u64,
            "estimated_completion_at": "2026-12-30T12:11:30Z", "updated_at": "2026-12-30T11:59:00Z",
        }))
        .unwrap();
        let read = one(&r);
        assert_eq!((read.status.as_str(), read.done), ("Téléchargement, encore 12 min", Some(0.42)));
        assert_eq!(read.steps[2].note, "3,4 sur 8,0 Go");
        r.download.as_mut().unwrap().updated_at = Some("2026-12-30T11:00:00Z".into());
        let read = one(&r);
        assert_eq!((read.status.as_str(), read.done), ("Téléchargement", None), "the figures are too old");
    }

    #[test]
    fn what_was_deleted_after_its_download_is_no_longer_waited_for() {
        let mut r = asked("processing");
        r.status = "completed".into();
        let shown = |r: &MediaRequest| {
            let asked = Asked { all: vec![r.clone()], hidden: Default::default() };
            requests(&Library::default(), &asked, now(), &TimeZone::UTC).0.pop().map(|r| (r.stage, r.again.is_some()))
        };
        assert_eq!(shown(&r), None, "that was three days ago");
        r.updated_at = "2026-12-30T09:00:00Z".into();
        assert_eq!(shown(&r), Some((Stage::Trouble, true)));
        r.updated_at = "2026-12-30T11:50:00Z".into();
        assert_eq!(shown(&r), Some((Stage::Coming, false)), "the library was not read again yet");
    }

    #[test]
    fn what_was_hidden_comes_back_when_it_fails() {
        let mut list = Asked { all: vec![asked("processing")], hidden: Default::default() };
        list.hidden.insert("processing".into(), "processing".into());
        let shown = |list: &Asked| {
            let (shown, hidden) = requests(&Library::default(), list, now(), &TimeZone::UTC);
            (shown.len(), hidden)
        };
        assert_eq!(shown(&list), (0, 1));
        list.all[0].state = "failed".into();
        assert_eq!(shown(&list), (1, 0));
        list.all[0].state = "available".into();
        list.all[0].completed_at = Some("2026-12-29T12:00:00Z".into());
        assert_eq!(shown(&list), (0, 1));
        list.hidden.clear();
        assert_eq!(shown(&list), (1, 0));
        list.all[0].completed_at = Some("2026-11-29T12:00:00Z".into());
        assert_eq!(shown(&list), (0, 0), "that was long ago");
    }
}
