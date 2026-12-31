//! Fetches real matches into a temporary database and says what came. Ask for few days: the source is
//! not a public service. `cargo run --release -p feeds --example fixtures -- 2027-03-04 2027-03-06`

use std::collections::BTreeMap;
use std::time::Instant;

use feeds::fetch;
use feeds::matches::{Favourite, Matches, Which, refresh_leagues, refresh_matches, refresh_teams};
use jiff::Timestamp;
use jiff::civil::Date;
use tv::guide::Window;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<Date> = std::env::args().skip(1).map(|d| d.parse()).collect::<Result<_, _>>()?;
    let [first, last] = args[..] else { return Err("give a first and a last day".into()) };
    let utc = |d: Date| d.to_zoned(jiff::tz::TimeZone::UTC).map(|z| z.timestamp());
    let window = Window { from: utc(first)?, to: utc(last)? };
    let dir = std::env::temp_dir().join(format!("bunker-fixtures-{}", std::process::id()));
    let db = dir.join("matches.db");
    let (client, now) = (fetch::client()?, Timestamp::now());

    let store = Matches::open(&db)?;
    let mut sports: Vec<_> = feeds::espn::BOARDS.iter().map(|b| b.sport()).collect();
    sports.dedup();
    for round in ["first", "again"] {
        let begun = Instant::now();
        let asked = refresh_matches(&client, &db, &sports, window, now).await?;
        println!("{round}: {asked:?} in {:.2?}", begun.elapsed());
    }
    refresh_leagues(&client, &db, now).await?;
    let mut count = BTreeMap::new();
    for league in store.leagues()? {
        *count.entry(league.sport).or_insert(0) += 1;
    }
    println!("leagues: {count:?}");

    let begun = Instant::now();
    let matches = store.between(window, Which::All)?;
    println!("{} matches read in {:.2?}", matches.len(), begun.elapsed());
    let logos = matches.iter().filter(|m| m.home.logo.is_some() && m.away.logo.is_some()).count();
    println!("{logos} with both logos, {} without an hour", matches.iter().filter(|m| !m.timed).count());
    let mut sports = BTreeMap::new();
    for m in &matches {
        *sports.entry((m.league.sport.as_str(), format!("{:?}", m.state))).or_insert(0) += 1;
    }
    println!("{sports:?}");
    let mut shown = Vec::new();
    for m in &matches {
        if !shown.contains(&m.league.sport) {
            shown.push(m.league.sport.clone());
            refresh_teams(&client, &db, &m.league, now).await?;
            store.follow(&Favourite::Team(m.home.id.clone()), true)?;
            let score = (&m.home_score, &m.away_score, &m.detail);
            println!(
                "{} | {} v {} | {} {:?} {score:?} | {} teams known, nicknames {:?}",
                m.league.name,
                m.home.name,
                m.away.name,
                m.fixture.start,
                m.state,
                store.teams(&m.league.id)?.len(),
                m.home.nicknames
            );
        }
    }
    println!("{} of the followed teams", store.between(window, Which::Followed)?.len());
    drop(store);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
