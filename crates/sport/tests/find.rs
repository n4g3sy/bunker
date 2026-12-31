use jiff::{SignedDuration, Timestamp};
use sport::{Confidence::*, Fixture, Hit, Index, Listing, Team, Why::*};
use tv::guide::Programme;

fn team(name: &str, alias: &str, code: &str) -> Team {
    Team { name: name.into(), aliases: vec![], nicknames: vec![alias.into()], code: Some(code.into()) }
}

fn at(s: &str) -> Timestamp {
    format!("2026-12-31T{s}:00Z").parse().expect("a time")
}

fn derby() -> Fixture {
    Fixture {
        id: "1".into(),
        espn: Some(401),
        league: vec!["Big Bash League".into(), "Big Bash".into(), "BBL".into()],
        home: team("Sydney Sixers", "Sixers", "SIX"),
        away: team("Sydney Thunder", "Thunder", "THU"),
        start: at("08:15"),
        length: SignedDuration::from_mins(200),
    }
}

fn show(from: &str, to: &str, title: &str, about: &str) -> Programme {
    let about = Some(about.to_owned()).filter(|a| !a.is_empty());
    Programme {
        start: at(from),
        stop: at(to),
        title: title.into(),
        subtitle: None,
        about,
        categories: vec![],
        icon: None,
    }
}

fn one(channel: &str, programmes: &[Programme]) -> Option<Hit> {
    ask(&derby(), Listing { channel, station: Some(0), ..Listing::default() }, programmes)
}

fn ask(fixture: &Fixture, listing: Listing<'_>, programmes: &[Programme]) -> Option<Hit> {
    Index::new(&[listing], &[programmes]).find(fixture).pop()
}

fn verdict(channel: &str, programmes: &[Programme]) -> Option<(sport::Confidence, sport::Why)> {
    one(channel, programmes).map(|h| (h.confidence, h.why))
}

#[test]
fn a_guide_that_names_both_is_sure() {
    for title in
        ["BBL: Sixers v Thunder", "Sydney Sixers v Sydney Thunder", "LIVE: Big Bash - Sydney Thunder vs Sydney Sixers"]
    {
        assert_eq!(verdict("Cricket", &[show("08:00", "11:30", title, "")]), Some((Sure, GuideNamesBoth)), "{title}");
    }
}

#[test]
fn less_said_is_less_sure() {
    let teams_below = show("08:00", "11:30", "Big Bash League", "Sixers host Thunder.");
    assert_eq!(verdict("Cricket", &[teams_below]), Some((Likely, GuideNamesBoth)));
    let one_team = show("08:00", "11:30", "Big Bash: Sixers at home", "");
    assert_eq!(verdict("Cricket", &[one_team]), Some((Likely, GuideNamesOneAndLeague)));
}

#[test]
fn a_team_that_the_title_shortens_is_in_the_description() {
    let below = "Sydney Sixers host Sydney Thunder in the Big Bash.";
    let title = show("08:00", "11:30", "BBL: Sixers v SThunder", below);
    assert_eq!(verdict("Cricket", &[title]), Some((Likely, GuideNamesBoth)));
    let other = show("08:00", "11:30", "BBL: Sixers v SThunder", "Sydney Sixers are at home.");
    assert_eq!(verdict("Cricket", &[other]), None);
}

#[test]
fn a_club_is_found_without_its_letters() {
    let mut derby = derby();
    derby.home.name = "Central Coast Mariners FC".into();
    derby.away.name = "Macarthur FC".into();
    derby.away.nicknames = vec!["Macarthur".into()];
    let listing = Listing { channel: "Sport", station: Some(0), ..Listing::default() };
    let below = [show("08:00", "11:30", "BBL: Macarthur v Mariners", "Macarthur FC and Central Coast Mariners meet.")];
    assert_eq!(ask(&derby, listing, &below).map(|h| h.confidence), Some(Likely));
}

#[test]
fn what_is_not_the_match_is_left_out() {
    for p in [
        show("08:00", "11:30", "BBL: Sixers v Thunder (Replay)", ""),
        show("08:00", "09:00", "BBL Classic: Sixers v Thunder", ""),
        show("08:00", "11:30", "WBBL: Sixers v Thunder", ""),
        show("08:00", "11:30", "Big Bash: Sixers v Heat", ""),
        show("08:00", "11:30", "Thunder", ""),
        show("08:00", "11:30", "Hockey: Sixers v Thunder", ""),
        show("02:00", "05:30", "BBL: Sixers v Thunder", ""),
        show("12:00", "15:30", "BBL: Sixers v Thunder", ""),
    ] {
        assert_eq!(verdict("Cricket", std::slice::from_ref(&p)), None, "{} {}", p.start, p.title);
    }
}

#[test]
fn event_channels_say_it_in_their_name() {
    assert_eq!(verdict("BBL 02: Sixers v Thunder", &[]), Some((Likely, ChannelNamesBoth)));
    assert_eq!(verdict("BBL 02 | SIX @ THU | 31 Dec", &[]), Some((Sure, ChannelNamesBoth)));
    let other = [show("08:00", "11:30", "Motorsport weekly", "")];
    assert_eq!(verdict("BBL 02: Sixers v Thunder", &other), Some((Likely, ChannelNamesBoth)));
    assert_eq!(verdict("Six Thu Movies Replay", &[]), None);
}

#[test]
fn a_name_from_another_day_is_another_match() {
    let name = |date: &str| format!("Sydney Sixers vs Sydney Thunder ({date} 19:15:05)");
    assert_eq!(verdict(&name("2026-12-31"), &[]), Some((Sure, ChannelNamesBoth)));
    assert_eq!(verdict(&name("2027-01-30"), &[]), None);
}

#[test]
fn the_number_of_the_match_settles_it() {
    let number =
        |guide_id| Listing { channel: "Event 7", guide_id: Some(guide_id), station: Some(0), ..Default::default() };
    let hit = ask(&derby(), number("teamarr-event-401"), &[]).unwrap();
    assert_eq!((hit.confidence, hit.why), (Sure, SameNumber));
    let named = [show("08:00", "11:30", "BBL: Sixers v Thunder", "")];
    assert_eq!(ask(&derby(), number("teamarr-event-402"), &named), None);
    assert_eq!(ask(&derby(), number("dummy-401"), &[]), None);
}

fn college(home: (&str, &str), away: (&str, &str), league: &str) -> Fixture {
    let team = |(place, nickname): (&str, &str)| Team {
        name: format!("{place} {nickname}"),
        aliases: vec![place.into()],
        nicknames: vec![nickname.into()],
        code: None,
    };
    Fixture { home: team(home), away: team(away), league: vec![league.into()], ..derby() }
}

#[test]
fn a_womens_match_is_found_without_the_word() {
    let fixture = college(("Xavier", "Musketeers"), ("Georgetown", "Hoyas"), "NCAA Women's Basketball");
    let hit = |title: &str, groups: &[String]| {
        let listing = Listing { channel: "Plus 4", groups, station: Some(0), ..Default::default() };
        ask(&fixture, listing, &[show("08:00", "11:30", title, "")]).map(|h| h.confidence)
    };
    assert_eq!(hit("Xavier vs. Georgetown", &[]), Some(Likely));
    assert_eq!(hit("Women's Basketball: Xavier vs. Georgetown", &[]), Some(Sure));
    assert_eq!(hit("U19: Xavier vs. Georgetown", &[]), None);
    let men = Fixture { league: vec!["NCAA Men's Basketball".into()], ..fixture.clone() };
    let groups = ["Womens College Basketball".to_owned()];
    let listing = Listing { channel: "Plus 4", groups: &groups, station: Some(0), ..Default::default() };
    assert_eq!(ask(&men, listing, &[show("08:00", "11:30", "Xavier vs. Georgetown", "")]), None);
}

#[test]
fn a_name_that_is_only_a_nickname_needs_the_league() {
    let team = |name: &str| Team { name: name.into(), aliases: vec![], nicknames: vec![name.into()], code: None };
    let fixture = Fixture { home: team("Broncos"), away: team("Bulldogs"), league: vec!["NRL".into()], ..derby() };
    let found = |title: &str| {
        let listing = Listing { channel: "Plus 4", station: Some(0), ..Default::default() };
        ask(&fixture, listing, &[show("08:00", "11:30", title, "")]).is_some()
    };
    assert!(found("NRL: Brisbane Broncos v Canterbury Bulldogs"));
    assert!(!found("College: Broncos vs. Bulldogs"));
}

#[test]
fn a_longer_name_is_another_team() {
    let fixture = college(("Texas", "Longhorns"), ("Carolina", "Eagles"), "NCAA Men's Basketball");
    let found = |title: &str| {
        let listing = Listing { channel: "Plus 4", station: Some(0), ..Default::default() };
        ask(&fixture, listing, &[show("08:00", "11:30", title, "")]).is_some()
    };
    assert!(found("#3 Texas vs. #12 Carolina"));
    for title in
        ["Texas A&M vs. Carolina", "Texas State vs. Carolina", "Texas vs. South Carolina", "Longhorns vs. Eagles"]
    {
        assert!(!found(title), "{title}");
    }
}

#[test]
fn the_surest_channel_comes_first() {
    let likely = [show("08:00", "11:30", "Big Bash: Sixers at home", "")];
    let sure = [show("08:00", "11:30", "BBL: Sixers v Thunder", "")];
    let listing = |channel, station| Listing { channel, station: Some(station), ..Default::default() };
    let listings = [listing("News", 0), listing("Seven", 1), listing("Cricket", 2), listing("Cricket 2", 2)];
    let hits = Index::new(&listings, &[&[], &likely, &sure]).find(&derby());
    assert_eq!(hits.iter().map(|h| h.listing).collect::<Vec<_>>(), [2, 3, 1]);
}

#[test]
fn channels_that_show_the_same_are_put_together() {
    let sure = [show("08:00", "11:30", "BBL: Sixers v Thunder", "")];
    let local = ["Local stations".to_owned()];
    let listing = |station, country, groups| Listing {
        channel: "x",
        station: Some(station),
        country,
        groups,
        ..Default::default()
    };
    let listings = [
        listing(0, Some("US"), &local),
        listing(1, Some("US"), &local),
        listing(2, Some("GB"), &[]),
        listing(3, Some("AU"), &[]),
        listing(3, None, &[]),
    ];
    let index = Index::new(&listings, &[&sure, &sure, &sure[..], &sure]);
    let shows = |country| {
        let shows = index.shows(&derby(), country);
        shows.iter().map(|s| s.channels.iter().map(|h| h.listing).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    assert_eq!(shows(None), [vec![0, 1], vec![2, 3, 4]]);
    assert_eq!(shows(Some("AU"))[0][0], 3);
}
