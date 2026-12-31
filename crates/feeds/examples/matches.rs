//! How well matches are found in a playlist and a guide of yours. Playlists that carry ESPN's numbers
//! are the answer sheet: the names are tried without them, and compared.
//! `cargo run --release -p feeds --example matches -- list.m3u guide.xml.gz 2026-12-20 2026-12-21`

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use feeds::{Store, espn, fetch};
use jiff::SignedDuration;
use jiff::civil::Date;
use sport::{Confidence, Fixture, Index, Listing, Why};
use tv::country::country;
use tv::guide::Window;
use tv::pair::Finder;
use tv::playlist::parse;

type Any = Box<dyn std::error::Error>;

#[tokio::main]
async fn main() -> Result<(), Any> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [list, guide, days @ ..] = &args[..] else { return Err("give a playlist, a guide and days".into()) };
    let days: Vec<Date> = days.iter().map(|d| d.parse()).collect::<Result<_, _>>()?;
    let (Some(first), Some(last)) = (days.first(), days.last()) else { return Err("give a day".into()) };
    let show = std::env::var_os("SHOW").is_some();

    let client = fetch::client()?;
    let mut fixtures: Vec<Fixture> = Vec::new();
    for board in espn::BOARDS {
        for day in &days {
            match espn::day(&client, board, *day).await {
                Ok(found) => fixtures.extend(found.matches.into_iter().map(|m| m.fixture)),
                Err(e) => println!("{board:?} {day}: {e}"),
            }
        }
    }
    let mut seen = HashSet::new();
    fixtures.retain(|f| seen.insert(f.id.clone()));

    let utc = |d: &Date| d.to_zoned(jiff::tz::TimeZone::UTC).map(|z| z.timestamp());
    let hours = SignedDuration::from_hours;
    let window = Window { from: utc(first)? - hours(12), to: utc(last)? + hours(48) };
    let mut store = Store::in_memory()?;
    let source = store.add("guide", &feeds::Origin::Guide(feeds::Place::File(guide.into())))?;
    store.put_guide(source, fetch::open(Path::new(guide))?, window, &Default::default())?;
    let channels = parse(&String::from_utf8_lossy(&std::fs::read(list)?)).channels;

    let begun = Instant::now();
    let stations = store.stations(source)?;
    let finder = Finder::new(&stations);
    let mut places: HashMap<String, usize> = HashMap::new();
    let mut programmes = Vec::new();
    let mut station = Vec::new();
    for c in &channels {
        station.push(match finder.find(c, None).station() {
            Some(id) => Some(match places.get(id) {
                Some(place) => *place,
                None => {
                    programmes.push(store.programmes(source, id, window)?);
                    places.insert(id.to_owned(), programmes.len() - 1);
                    programmes.len() - 1
                }
            }),
            None => None,
        });
    }
    let countries: Vec<_> = channels.iter().map(country).collect();
    let listings: Vec<_> = channels
        .iter()
        .enumerate()
        .map(|(i, c)| Listing {
            channel: &c.name,
            groups: &c.groups,
            guide_id: c.guide_id.as_deref(),
            country: countries[i].as_deref(),
            station: station[i],
        })
        .collect();
    let slices: Vec<_> = programmes.iter().map(Vec::as_slice).collect();
    println!("{:.2?} to read {} programmes back", begun.elapsed(), slices.iter().map(|p| p.len()).sum::<usize>());
    let begun = Instant::now();
    let index = Index::new(&listings, &slices);
    println!("{:.2?} to index them", begun.elapsed());
    let begun = Instant::now();
    let shows: Vec<_> = fixtures.iter().map(|f| index.shows(f, None)).collect();
    let took = begun.elapsed();
    println!(
        "{} matches, {took:.2?}, {} of them on a channel",
        fixtures.len(),
        shows.iter().filter(|s| !s.is_empty()).count()
    );
    let most = shows.iter().max_by_key(|s| s.iter().map(|s| s.channels.len()).sum::<usize>());
    if let Some(most) = most {
        println!("most channels: {} in {} groups", most.iter().map(|s| s.channels.len()).sum::<usize>(), most.len());
    }

    // Without the numbers.
    let number = |i: usize| channels[i].guide_id.as_ref()?.strip_prefix("teamarr-event-")?.parse::<u64>().ok();
    let ours: HashSet<_> = fixtures.iter().filter_map(|f| f.espn).collect();
    let tagged: HashSet<_> = (0..channels.len()).filter(|&i| number(i).is_some_and(|n| ours.contains(&n))).collect();
    let bare: Vec<_> = listings.iter().map(|l| Listing { guide_id: None, ..*l }).collect();
    let index = Index::new(&bare, &slices);
    let (mut right, mut wrong, mut sure) = (HashSet::new(), HashSet::new(), 0);
    for f in &fixtures {
        for hit in index.find(f).iter().filter(|h| tagged.contains(&h.listing) && h.why != Why::SameNumber) {
            if number(hit.listing) == f.espn {
                right.insert(hit.listing);
            } else {
                wrong.insert(hit.listing);
                sure += usize::from(hit.confidence == Confidence::Sure);
                if show {
                    let c = &channels[hit.listing];
                    println!(
                        "wrong: {} on {} {:?} {hit:?}",
                        f.away.name.clone() + " at " + &f.home.name,
                        c.name,
                        c.groups
                    );
                }
            }
        }
    }
    println!(
        "{} numbered channels: {} found by name, {} missed",
        tagged.len(),
        right.len(),
        tagged.len() - right.len()
    );
    println!("{} put on a wrong match, {sure} times surely", wrong.len());
    if show {
        for i in tagged.difference(&right) {
            let f = fixtures.iter().find(|f| f.espn == number(*i));
            let f = f.map(|f| format!("{} at {} ({:?})", f.away.name, f.home.name, f.league));
            println!("missed: {} {:?} {}", channels[*i].name, channels[*i].groups, f.unwrap_or_default());
        }
    }
    Ok(())
}
