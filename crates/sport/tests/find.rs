use jiff::{SignedDuration, Timestamp};
use sport::{Confidence::*, Fixture, Hit, Listing, Team, Why::*, find};
use tv::guide::Programme;

fn team(name: &str, alias: &str, code: &str) -> Team {
    Team {
        name: name.into(),
        aliases: vec![alias.into()],
        code: Some(code.into()),
    }
}

fn at(s: &str) -> Timestamp {
    format!("2026-12-31T{s}:00Z").parse().expect("a time")
}

fn derby() -> Fixture {
    Fixture {
        id: "1".into(),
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
    find(
        &derby(),
        &[Listing {
            channel,
            programmes,
        }],
    )
    .pop()
}

fn verdict(channel: &str, programmes: &[Programme]) -> Option<(sport::Confidence, sport::Why)> {
    one(channel, programmes).map(|h| (h.confidence, h.why))
}

#[test]
fn a_guide_that_names_both_is_sure() {
    for title in [
        "Sixers v Thunder",
        "LIVE: Big Bash - Sydney Thunder vs Sydney Sixers",
    ] {
        assert_eq!(
            verdict("Cricket", &[show("08:00", "11:30", title, "")]),
            Some((Sure, GuideNamesBoth)),
            "{title}"
        );
    }
}

#[test]
fn less_said_is_less_sure() {
    let teams_below = show("08:00", "11:30", "Big Bash League", "Sixers host Thunder.");
    assert_eq!(
        verdict("Cricket", &[teams_below]),
        Some((Likely, GuideNamesBoth))
    );
    let one_team = show("08:00", "11:30", "Big Bash: Sixers at home", "");
    assert_eq!(
        verdict("Cricket", &[one_team]),
        Some((Likely, GuideNamesOneAndLeague))
    );
}

#[test]
fn what_is_not_the_match_is_left_out() {
    for p in [
        show("08:00", "11:30", "Sixers v Thunder (Replay)", ""),
        show("08:00", "09:00", "Classic: Sixers v Thunder", ""),
        show("08:00", "11:30", "WBBL: Sixers v Thunder", ""),
        show("08:00", "11:30", "Big Bash: Sixers v Heat", ""),
        show("08:00", "11:30", "Thunder", ""),
        show("02:00", "05:30", "Sixers v Thunder", ""),
        show("12:00", "15:30", "Sixers v Thunder", ""),
    ] {
        assert_eq!(
            verdict("Cricket", std::slice::from_ref(&p)),
            None,
            "{} {}",
            p.start,
            p.title
        );
    }
}

#[test]
fn event_channels_say_it_in_their_name() {
    assert_eq!(
        verdict("BBL 02: Sixers v Thunder", &[]),
        Some((Sure, ChannelNamesBoth))
    );
    assert_eq!(
        verdict("BBL 02 | SIX @ THU", &[]),
        Some((Sure, ChannelNamesBoth))
    );
    let other = [show("08:00", "11:30", "Motorsport weekly", "")];
    assert_eq!(
        verdict("BBL 02: Sixers v Thunder", &other),
        Some((Likely, ChannelNamesBoth))
    );
    assert_eq!(verdict("Six Thu Movies Replay", &[]), None);
}

#[test]
fn the_surest_channel_comes_first() {
    let likely = [show("08:00", "11:30", "Big Bash: Sixers at home", "")];
    let sure = [show("08:00", "11:30", "Sixers v Thunder", "")];
    let listings = [
        ("News", &[][..]),
        ("Seven", &likely[..]),
        ("Cricket", &sure[..]),
        ("Cricket 2", &sure[..]),
    ];
    let hits = find(
        &derby(),
        &listings.map(|(channel, programmes)| Listing {
            channel,
            programmes,
        }),
    );
    assert_eq!(
        hits.iter().map(|h| h.listing).collect::<Vec<_>>(),
        [2, 3, 1]
    );
}
