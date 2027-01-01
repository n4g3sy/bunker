use jiff::Timestamp;
use tv::guide::{GuideError, Window, read, time};
use tv::pair::{Finder, Pairing};
use tv::playlist::{Role, parse};

const LIST: &str = "\u{feff}#EXTM3U url-tvg=\"https://g.example/a.xml.gz,https://g.example/b.xml\" x-tvg-url=\"https://g.example/a.xml.gz\"\r\n\
#EXTINF:-1 tvg-id=\"cricket.au\" tvg-chno=\"501\" group-title=\"Sport, live;Australia\" catchup=\"default\" catchup-days=\"7\" catchup-source=\"https://h.example/{utc}\",AU: Cricket HD\r\n\
#EXTVLCOPT:http-user-agent=Player/1\r\n\
https://h.example/user/secret/1.ts\r\n\
#EXTINF:-1 tvg-shift=\"-1.5\",Hoops TV\r\n\
#EXTGRP:Basketball\r\n\
https://h.example/2.m3u8|User-Agent=A%20B&Referer=https://r.example/\r\n\
#EXTINF:-1,No address\r\n\
#EXTINF:-1 tvg-name=\"Football\",\r\n\
https://h.example/3.ts\r\n\
https://h.example/orphan.ts\r\n";

#[test]
fn reads_what_providers_write() {
    let list = parse(LIST);
    assert_eq!(list.guides.len(), 2);
    assert_eq!(list.channels.len(), 3);
    let [cricket, hoops, football] = &list.channels[..] else { panic!() };
    assert_eq!(cricket.name, "AU: Cricket HD");
    assert_eq!(cricket.groups, ["Sport, live", "Australia"]);
    assert_eq!(cricket.number.as_deref(), Some("501"));
    assert_eq!(cricket.catchup.as_ref().unwrap().days, Some(7));
    assert_eq!(cricket.headers[0].1.reveal(), "Player/1");
    assert_eq!(hoops.shift_minutes, -90);
    assert_eq!(hoops.groups, ["Basketball"]);
    assert_eq!(hoops.address.reveal(), "https://h.example/2.m3u8");
    assert_eq!(hoops.headers[0].1.reveal(), "A B");
    assert_eq!(football.name, "Football");
}

#[test]
fn passwords_in_addresses_are_never_printed() {
    assert!(!format!("{:?}", parse(LIST)).contains("secret"));
}

fn at(s: &str) -> Timestamp {
    s.parse().expect("a time")
}

fn day() -> Window {
    Window { from: at("2026-12-31T00:00:00Z"), to: at("2027-01-01T00:00:00Z") }
}

#[test]
fn times_follow_their_offset() {
    assert_eq!(time("20261231201500 +1100"), Some(at("2026-12-31T09:15:00Z")));
    assert_eq!(time("202612312015"), Some(at("2026-12-31T20:15:00Z")));
    assert_eq!(time("20261231201500 -0330"), Some(at("2026-12-31T23:45:00Z")));
    for bad in ["", "2026", "20261331000000", "20261231201500 +11", "20261231201500 AEDT", "20261231é"] {
        assert_eq!(time(bad), None, "{bad}");
    }
}

const GUIDE: &str = r#"<?xml version="1.0"?><tv>
<channel id="cricket.au"><display-name>Cricket</display-name><icon src="https://i.example/c.png"/></channel>
<channel id="hoops.1"><display-name>Hoops TV</display-name></channel>
<channel id="hoops.2"><display-name>Hoops TV HD</display-name></channel>
<channel id="foot"><display-name>Football 4K</display-name></channel>
<programme channel="cricket.au" start="20261231110000 +0000"><title>Post-match</title></programme>
<programme channel="cricket.au" start="20261231081500 +0000" stop="20261231113000 +0000"><title lang="en">Sixers &amp; Thunder</title><title lang="fr">Autre</title><desc><![CDATA[Under <lights>]]></desc><category>Cricket</category></programme>
<programme channel="cricket.au" start="20261231120000 +0000" stop="20261231130000 +0000"><title>Classic</title></programme>
<programme channel="cricket.au" start="20250101000000 +0000" stop="20250101010000 +0000"><title>Old</title></programme>
<programme channel="cricket.au" start="soon"><title>Broken</title></programme>
</tv>"#;

#[test]
fn a_guide_is_put_in_order() {
    let guide = read(GUIDE.as_bytes(), day()).unwrap();
    let cricket = &guide.stations["cricket.au"];
    let titles: Vec<_> = cricket.programmes.iter().map(|p| p.title.as_str()).collect();
    assert_eq!(titles, ["Sixers & Thunder", "Post-match", "Classic"]);
    assert_eq!(cricket.programmes[0].stop, at("2026-12-31T11:00:00Z"), "cut where the next one starts");
    assert_eq!(cricket.programmes[1].stop, at("2026-12-31T12:00:00Z"), "no end: until the next one");
    assert_eq!(cricket.programmes[0].about.as_deref(), Some("Under <lights>"));
    assert_eq!(cricket.icon.as_deref(), Some("https://i.example/c.png"));
    assert_eq!(guide.skipped, 1);
}

#[test]
fn a_broken_guide_is_an_error() {
    assert!(matches!(read(&b"<tv><channel></tv>"[..], day()), Err(GuideError::Xml { .. })));
}

#[test]
fn channels_find_their_guide() {
    let guide = read(GUIDE.as_bytes(), day()).unwrap();
    let finder = Finder::new(&guide);
    let list = parse(LIST);
    let find = |i: usize| finder.find(&list.channels[i], None);
    assert_eq!(find(0), Pairing::SameId("cricket.au".into()));
    assert_eq!(find(1), Pairing::Unsure(vec!["hoops.1".into(), "hoops.2".into()]));
    assert_eq!(find(2), Pairing::SameName("foot".into()));
    assert_eq!(finder.find(&list.channels[0], Some("mine")), Pairing::Chosen("mine".into()));
}

#[test]
fn a_page_or_half_a_guide_is_not_a_guide() {
    assert!(matches!(
        read(&b"<!DOCTYPE html><html><body>Sign in</body></html>"[..], day()),
        Err(GuideError::NotAGuide)
    ));
    assert!(matches!(read(&b""[..], day()), Err(GuideError::NotAGuide)));
    let half = &GUIDE[..GUIDE.find("<programme").unwrap()];
    assert!(matches!(read(half.as_bytes(), day()), Err(GuideError::CutShort)));
}

#[test]
fn headings_and_empty_event_channels_are_told_apart() {
    for (name, role) in [
        ("##### SPORTS ᴿᴬᵂ #####", Role::Heading),
        ("#4 Houston vs. #1 Kansas", Role::Station),
        ("- NO EVENT STREAMING - | 8K EXCLUSIVE | UK: MAX PPV 7", Role::Idle),
        ("NHL 4: No Game Today", Role::Idle),
        ("LIVE EVENT 12 - NO EVENT", Role::Idle),
        ("No Game No Life", Role::Station),
    ] {
        let list = parse(&format!("#EXTINF:-1,{name}\nhttps://h.example/1.ts"));
        assert_eq!(list.channels[0].role(), role, "{name}");
    }
}

#[test]
fn a_playlist_can_shift_all_its_channels() {
    let text = "#EXTM3U tvg-shift=\"2\"\n#EXTINF:-1,A\nhttp://h/1\n#EXTINF:-1 tvg-shift=\"0\",B\nhttp://h/2\n";
    let shifts: Vec<_> = tv::playlist::parse(text).channels.iter().map(|c| c.shift_minutes).collect();
    assert_eq!(shifts, [120, 0]);
}
