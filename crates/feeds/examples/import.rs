//! Reads a playlist and a guide of yours and prints numbers only: no name, address or login.
//! `cargo run --release -p feeds --example import -- list.m3u guide.xml.gz 2026-12-21T09:00:00Z`

use std::path::{Path, PathBuf};
use std::time::Instant;

use feeds::{Origin, Place, Store, refresh};
use jiff::{SignedDuration, Timestamp};
use tv::guide::Window;
use tv::pair::{Finder, Pairing};
use tv::playlist::Role;

type Any = Box<dyn std::error::Error>;

#[tokio::main]
async fn main() -> Result<(), Any> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [list, guide, rest @ ..] = &args[..] else { return Err("give a playlist and a guide".into()) };
    let now: Timestamp = rest.first().map_or(Ok(Timestamp::now()), |t| t.parse())?;
    let db = std::env::temp_dir().join(format!("bunker-import-{}.db", std::process::id()));
    let done = run(&db, list.into(), guide.into(), now).await;
    for end in ["", "-wal", "-shm"] {
        _ = std::fs::remove_file(format!("{}{end}", db.display()));
    }
    done
}

async fn run(db: &Path, list: PathBuf, guide: PathBuf, now: Timestamp) -> Result<(), Any> {
    let store = Store::open(db)?;
    let list = store.add("list", &Origin::Playlist(Place::File(list)))?;
    let guide = store.add("guide", &Origin::Guide(Place::File(guide)))?;
    let hours = SignedDuration::from_hours;
    let week = Window { from: now - hours(24), to: now + hours(24 * 7) };
    let client = feeds::fetch::client()?;
    for source in [list, guide] {
        let begun = Instant::now();
        let done = refresh(&client, db, source, week).await?;
        println!("{:.2?} {done:?}", begun.elapsed());
    }
    println!("database: {} MB, peak memory: {}", std::fs::metadata(db)?.len() >> 20, peak());

    let begun = Instant::now();
    let channels = store.channels(list)?;
    println!("{:.2?} to read the channels", begun.elapsed());
    let begun = Instant::now();
    let stations = store.stations(guide)?;
    let finder = Finder::new(&stations);
    let pairs: Vec<_> = channels.iter().map(|c| finder.find(c, None)).collect();
    println!("{:.2?} to pair them with {} stations", begun.elapsed(), stations.stations.len());
    let count = |what: fn(&Pairing) -> bool| pairs.iter().filter(|p| what(p)).count();
    println!(
        "same id {}, same name {}, unsure {}, none {}",
        count(|p| matches!(p, Pairing::SameId(_))),
        count(|p| matches!(p, Pairing::SameName(_))),
        count(|p| matches!(p, Pairing::Unsure(_))),
        count(|p| matches!(p, Pairing::None)),
    );
    let role = |role| channels.iter().filter(|c| c.role() == role).count();
    println!("stations {}, headings {}, idle {}", role(Role::Station), role(Role::Heading), role(Role::Idle));

    let evening = Window { from: now, to: now + hours(4) };
    let begun = Instant::now();
    let screen: Vec<_> = pairs.iter().filter_map(Pairing::station).take(30).collect();
    let mut shown = 0;
    for station in &screen {
        shown += store.programmes(guide, station, evening)?.len();
    }
    println!("{:.2?} for a screen of {} channels, {shown} programmes", begun.elapsed(), screen.len());
    let mut on = 0;
    for station in pairs.iter().filter_map(Pairing::station) {
        on += usize::from(!store.programmes(guide, station, Window { from: now, to: now + hours(1) })?.is_empty());
    }
    println!("{on} channels have something on, {:.2?} so far", begun.elapsed());
    Ok(())
}

fn peak() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status.lines().find_map(|l| l.strip_prefix("VmHWM:")).unwrap_or("unknown").trim().to_owned()
}
