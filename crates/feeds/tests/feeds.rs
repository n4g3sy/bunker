#![expect(clippy::unwrap_used, reason = "a test that cannot go on should panic")]

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use feeds::store::{Hidden, Key, Listed, Rules, Word};
use feeds::xtream::{self, Login};
use feeds::{Error, Origin, Place, Refreshed, Store, backup, refresh};
use flate2::Compression;
use flate2::write::GzEncoder;
use jiff::Timestamp;
use tv::guide::Window;
use tv::playlist::{Address, Channel};

/// Status, headers and body.
type Page = (u16, String, Vec<u8>);

/// Answers each path with a status, headers and a body, and remembers what it was asked.
#[derive(Clone)]
struct Server {
    at: String,
    pages: Arc<Mutex<HashMap<String, Page>>>,
    asked: Arc<Mutex<Vec<String>>>,
    /// Nothing is answered for as long as this is true.
    held: Arc<AtomicBool>,
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        let server = Self { at, pages: Arc::default(), asked: Arc::default(), held: Arc::default() };
        let answers = server.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut head = String::new();
                for line in BufReader::new(&stream).lines() {
                    let line = line.unwrap();
                    if line.is_empty() {
                        break;
                    }
                    head += &(line + "\n");
                }
                let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
                let page = answers.pages.lock().unwrap().get(&path).cloned();
                let (mut status, headers, mut body) = page.unwrap_or((404, String::new(), Vec::new()));
                if status == 200 && head.contains("if-none-match: \"1\"") && headers.contains("\"1\"") {
                    (status, body) = (304, Vec::new());
                }
                answers.asked.lock().unwrap().push(head);
                while answers.held.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                let length = body.len();
                _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\n{headers}content-length: {length}\r\nconnection: close\r\n\r\n"
                );
                _ = stream.write_all(&body);
            }
        });
        server
    }

    fn page(&self, path: &str, status: u16, headers: &str, body: impl Into<Vec<u8>>) {
        self.pages.lock().unwrap().insert(path.into(), (status, headers.into(), body.into()));
    }

    fn link(&self, path: &str) -> Place {
        Place::Web(Address::new(format!("{}{path}", self.at)))
    }
}

impl Server {
    async fn was_asked(&self) {
        while self.asked.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("bunker-feeds-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        Self(dir)
    }

    fn db(&self) -> PathBuf {
        self.0.join("feeds.db")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}

fn at(s: &str) -> Timestamp {
    s.parse().unwrap()
}

fn day() -> Window {
    Window { from: at("2026-12-31T00:00:00Z"), to: at("2027-01-01T00:00:00Z") }
}

fn gz(text: &str) -> Vec<u8> {
    let mut out = GzEncoder::new(Vec::new(), Compression::fast());
    out.write_all(text.as_bytes()).unwrap();
    out.finish().unwrap()
}

const LIST: &str = "#EXTM3U url-tvg=\"https://g.example/a.xml\"\n\
#EXTINF:-1 tvg-id=\"cricket\" tvg-logo=\"https://i.example/c.png\" group-title=\"Sport;Australia\" catchup=\"default\" catchup-days=\"7\" catchup-source=\"https://h.example/{utc}\" tvg-shift=\"1\",Cricket\n\
https://h.example/user/pass/1.ts|User-Agent=Player\n\
#EXTINF:-1,Hoops\nhttps://h.example/user/pass/2.ts\n";

const GUIDE: &str = r#"<tv>
<programme channel="cricket" start="20261231110000 +0000"><title>Post-match</title></programme>
<channel id="cricket"><display-name>Cricket</display-name><icon src="https://i.example/c.png"/></channel>
<programme channel="cricket" start="20261231081500 +0000" stop="20261231113000 +0000"><title>Sixers v Thunder</title><desc>Live</desc><category>Cricket</category></programme>
<programme channel="cricket" start="20261231081500 +0000" stop="20261231090000 +0000"><title>Same start</title></programme>
<programme channel="cricket" start="20261231233000 +0000"><title>Late</title></programme>
<programme channel="cricket" start="20270101003000 +0000" stop="20270101010000 +0000"><title>Tomorrow</title></programme>
<programme channel="cricket" start="20250101000000 +0000" stop="20250101010000 +0000"><title>Old</title></programme>
</tv>"#;

#[tokio::test]
async fn a_playlist_is_kept_as_it_was_written() {
    let (dir, server) = (Dir::new("list"), Server::start());
    server.page("/moved", 302, "location: /list?token=hidden\r\n", "");
    server.page("/list?token=hidden", 200, "etag: \"1\"\r\n", LIST);
    let store = Store::open(&dir.db()).unwrap();
    let id = store.add("Mine", &Origin::Playlist(server.link("/moved"))).unwrap();
    let client = feeds::fetch::client().unwrap();

    let done = refresh(&client, &dir.db(), id, day()).await.unwrap();
    let guides = vec![Address::new("https://g.example/a.xml")];
    assert_eq!(done, Refreshed::Channels { count: 2, guides, account: None });
    assert_eq!(store.channels(id).unwrap(), tv::playlist::parse(LIST).channels);
    assert!(store.source(id).unwrap().refreshed.is_some());
    assert!(!server.asked.lock().unwrap().iter().any(|a| a.contains("referer:")), "a referer would tell the address");

    let before = store.source(id).unwrap();
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert_eq!(refresh(&client, &dir.db(), id, day()).await.unwrap(), Refreshed::Same);
    let after = store.source(id).unwrap();
    assert!(after.refreshed > before.refreshed, "the same file is as fresh as a new one");
    assert_eq!(after.version, before.version);
    let mode = |path: PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(dir.db()), 0o600, "it holds logins");
    assert_eq!(mode(dir.0.join("feeds.db-wal")), 0o600);
}

#[tokio::test]
async fn a_bad_download_leaves_the_old_copy() {
    let (dir, server) = (Dir::new("bad"), Server::start());
    let store = Store::open(&dir.db()).unwrap();
    let list = store.add("List", &Origin::Playlist(server.link("/list?password=hunter2"))).unwrap();
    let guide = store.add("Guide", &Origin::Guide(server.link("/guide"))).unwrap();
    let client = feeds::fetch::client().unwrap();
    server.page("/list?password=hunter2", 200, "", LIST);
    server.page("/guide", 200, "", gz(GUIDE));
    refresh(&client, &dir.db(), list, day()).await.unwrap();
    refresh(&client, &dir.db(), guide, day()).await.unwrap();

    let half = gz(&GUIDE[..GUIDE.len() - 20]);
    let cut = gz(GUIDE)[..150].to_vec();
    for (status, body) in
        [(200, b"<html>Sign in</html>".to_vec()), (403, vec![]), (500, vec![]), (200, half), (200, cut)]
    {
        server.page("/list?password=hunter2", status, "", if status == 200 { b"<html/>".to_vec() } else { vec![] });
        server.page("/guide", status, "", body);
        for id in [list, guide] {
            let error = refresh(&client, &dir.db(), id, day()).await.unwrap_err();
            assert!(!format!("{error} {error:?}").contains("hunter2"));
        }
    }
    assert_eq!(store.channels(list).unwrap().len(), 2);
    assert_eq!(store.programmes(guide, "cricket", day()).unwrap().len(), 3);
    let empty = Window { from: at("2030-01-01T00:00:00Z"), to: at("2030-01-02T00:00:00Z") };
    server.page("/guide", 200, "", GUIDE);
    assert!(matches!(refresh(&client, &dir.db(), guide, empty).await, Err(Error::NoProgrammes)));
    assert_eq!(store.programmes(guide, "cricket", day()).unwrap().len(), 3);
}

/// Two servers that have a playlist of their own, and a source of the first.
fn two_places(name: &str) -> (Dir, Server, Server, Store, i64) {
    let (dir, old, new) = (Dir::new(name), Server::start(), Server::start());
    old.page("/list", 200, "", "#EXTM3U\n#EXTINF:-1,Old\nhttp://h.example/old\n");
    new.page("/list", 200, "", "#EXTM3U\n#EXTINF:-1,New\nhttp://h.example/new\n");
    let store = Store::open(&dir.db()).unwrap();
    let id = store.add("Mine", &Origin::Playlist(old.link("/list"))).unwrap();
    (dir, old, new, store, id)
}

fn names(store: &Store, id: i64) -> Vec<String> {
    store.channels(id).unwrap().into_iter().map(|c| c.name).collect()
}

#[tokio::test]
async fn a_late_refresh_does_not_undo_a_change() {
    let (dir, old, new, store, id) = two_places("late");
    let client = feeds::fetch::client().unwrap();
    old.held.store(true, Ordering::Relaxed);
    let late = tokio::spawn({
        let (client, db) = (client.clone(), dir.db());
        async move { refresh(&client, &db, id, day()).await }
    });
    old.was_asked().await;
    let to = Origin::Playlist(new.link("/list"));
    feeds::change(&client, &dir.db(), id, "Moved", to.clone()).await.unwrap();
    old.held.store(false, Ordering::Relaxed);
    assert!(matches!(late.await.unwrap(), Err(Error::Gone)));
    assert_eq!(names(&store, id), ["New"]);
    let source = store.source(id).unwrap();
    assert_eq!((source.name.as_str(), source.origin), ("Moved", to));
}

#[tokio::test]
async fn a_late_refresh_does_not_reach_the_source_that_took_its_number() {
    let (dir, old, new, mut store, id) = two_places("number");
    let client = feeds::fetch::client().unwrap();
    old.held.store(true, Ordering::Relaxed);
    let late = tokio::spawn({
        let db = dir.db();
        async move { refresh(&client, &db, id, day()).await }
    });
    old.was_asked().await;
    store.remove(id).unwrap();
    assert_eq!(store.add("Other", &Origin::Playlist(new.link("/list"))).unwrap(), id);
    old.held.store(false, Ordering::Relaxed);
    assert!(matches!(late.await.unwrap(), Err(Error::Gone)));
    assert!(names(&store, id).is_empty());
}

#[tokio::test]
async fn a_change_that_is_cut_short_leaves_everything() {
    let (dir, old, new, store, id) = two_places("short");
    let client = feeds::fetch::client().unwrap();
    refresh(&client, &dir.db(), id, day()).await.unwrap();
    let before = store.source(id).unwrap();
    new.held.store(true, Ordering::Relaxed);
    let (db, to) = (dir.db(), Origin::Playlist(new.link("/list")));
    // The app closes: the work is dropped where it is.
    tokio::select! {
        _ = feeds::change(&client, &db, id, "Moved", to) => panic!("nobody answered"),
        () = new.was_asked() => {}
    }
    assert_eq!((store.source(id).unwrap(), names(&store, id)), (before, vec!["Old".to_owned()]));
    new.held.store(false, Ordering::Relaxed);
    assert_eq!(old.asked.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn nobody_there_is_offline() {
    let dir = Dir::new("offline");
    let store = Store::open(&dir.db()).unwrap();
    let at = Place::Web(Address::new("http://127.0.0.1:1/hunter2"));
    let id = store.add("List", &Origin::Playlist(at)).unwrap();
    let error = refresh(&feeds::fetch::client().unwrap(), &dir.db(), id, day()).await.unwrap_err();
    assert!(matches!(error, Error::Offline));
    assert!(!format!("{:?}", store.sources().unwrap()).contains("hunter2"));
}

/// The database and the reader in memory must agree.
#[test]
fn a_guide_is_settled_like_the_one_in_memory() {
    let mut store = Store::in_memory().unwrap();
    let id = store.add("Guide", &Origin::Guide(Place::File("a.xml".into()))).unwrap();
    let kept = store.put_guide(id, GUIDE.as_bytes(), day(), &Default::default()).unwrap();
    assert_eq!((kept.stations, kept.programmes, kept.skipped), (1, 3, 0));
    let whole = tv::guide::read(GUIDE.as_bytes(), day()).unwrap();
    assert_eq!(store.programmes(id, "cricket", day()).unwrap(), whole.stations["cricket"].programmes);
    assert_eq!(store.stations(id).unwrap().stations["cricket"].names, ["Cricket"]);

    let ten = Window { from: at("2026-12-31T10:00:00Z"), to: at("2026-12-31T10:30:00Z") };
    assert_eq!(store.programmes(id, "cricket", ten).unwrap()[0].title, "Sixers v Thunder", "already under way");
    store.remove(id).unwrap();
    assert!(store.programmes(id, "cricket", day()).unwrap().is_empty());
    assert!(matches!(store.put_guide(id, GUIDE.as_bytes(), day(), &Default::default()), Err(Error::Gone)));
}

const USER: &str = "username=me&password=a%2Fb";

#[tokio::test]
async fn an_xtream_account_becomes_a_playlist() {
    let (dir, server) = (Dir::new("xtream"), Server::start());
    let api = |action: &str| format!("/player_api.php?{USER}{action}");
    server.page(
        &api(""),
        200,
        "",
        r#"{"user_info":{"auth":1,"status":"Active","exp_date":"1830000000","max_connections":"2","allowed_output_formats":["m3u8","ts"]},"server_info":{}}"#,
    );
    server.page(
        &api("&action=get_live_categories"),
        200,
        "",
        r#"[{"category_id":"7","category_name":"Sport","parent_id":0}]"#,
    );
    server.page(
        &api("&action=get_live_streams"),
        200,
        "",
        r#"[{"num":1,"name":"Cricket","stream_id":101,"stream_icon":"https://i.example/c.png","epg_channel_id":"cricket","category_id":"7","tv_archive":1,"tv_archive_duration":"3"},
            "nonsense", {"name":"No number"},
            {"num":"2","name":"Hoops","stream_id":"102","stream_icon":"","epg_channel_id":null,"category_id":9,"tv_archive":0}]"#,
    );
    let login = Login::new(&format!("{}/", server.at), " me", "a/b").unwrap();
    let store = Store::open(&dir.db()).unwrap();
    let id = store.add("Account", &Origin::Xtream(login.clone())).unwrap();
    assert_eq!(store.source(id).unwrap().origin, Origin::Xtream(login.clone()));
    let client = feeds::fetch::client().unwrap();

    let Refreshed::Channels { count: 2, guides, account: Some(account) } =
        refresh(&client, &dir.db(), id, day()).await.unwrap()
    else {
        panic!()
    };
    assert_eq!((account.expires, account.streams), (Some(1_830_000_000), Some(2)));
    assert_eq!(guides[0].reveal(), format!("{}/xmltv.php?{USER}", server.at));
    let channels = store.channels(id).unwrap();
    assert_eq!(channels[0].address.reveal(), format!("{}/live/me/a%2Fb/101.ts", server.at));
    assert_eq!(channels[0].groups, ["Sport"]);
    assert_eq!(channels[0].catchup.as_ref().unwrap().days, Some(3));
    assert_eq!((channels[1].number.as_deref(), &channels[1].logo, &channels[1].guide_id), (Some("2"), &None, &None));

    for body in [r#"{"user_info":{"auth":0}}"#, r#"{"user_info":{"auth":"1","status":"Expired"}}"#] {
        server.page(&api(""), 200, "", body);
        assert!(matches!(xtream::account(&client, &login).await, Err(Error::Login)));
    }
    server.page(&api(""), 200, "", "[]");
    assert!(matches!(xtream::account(&client, &login).await, Err(Error::Unexpected)));
}

#[test]
fn logins_are_read_the_way_people_type_them() {
    for server in ["h.example:8080", "http://h.example:8080/", "http://h.example:8080/player_api.php?username=x"] {
        assert_eq!(Login::new(server, "a", "b").unwrap().server.reveal(), "http://h.example:8080", "{server}");
    }
    assert!(Login::new("ftp://h.example", "a", "b").is_err());
    let link = Address::new("http://h.example/get.php?username=a&password=b%26c&type=m3u_plus");
    let login = Login::from_link(&link).unwrap();
    assert_eq!((login.server.reveal(), login.password.reveal()), ("http://h.example", "b&c"));
    assert!(!format!("{login:?}").contains("b&c"));
    assert_eq!(Login::from_link(&Address::new("http://h.example/list.m3u")), None);
}

#[tokio::test]
async fn the_channels_watched_last_come_first() {
    let (dir, server) = (Dir::new("watched"), Server::start());
    let store = Store::open(&dir.db()).unwrap();
    server.page(
        "/list.m3u",
        200,
        "",
        "#EXTM3U\n#EXTINF:-1,One\nhttp://h/1\n#EXTINF:-1,Two\nhttp://h/2\n#EXTINF:-1,Three\nhttp://h/3\n",
    );
    let id = store.add("List", &Origin::Playlist(server.link("/list.m3u"))).unwrap();
    refresh(&feeds::fetch::client().unwrap(), &dir.db(), id, day()).await.unwrap();
    let names = |all: Vec<Channel>| all.into_iter().map(|c| c.name).collect::<Vec<_>>();
    assert_eq!(names(store.first_channels(id, 2).unwrap()), ["One", "Two"]);
    for (name, when) in [("Three", 1), ("Gone", 2), ("Two", 3), ("Three", 4)] {
        store.watched(id, name, Timestamp::from_second(when).unwrap()).unwrap();
    }
    let last = store.last_watched(5).unwrap();
    assert!(last.iter().all(|(source, _)| *source == id));
    assert_eq!(names(last.into_iter().map(|(_, c)| c).collect()), ["Three", "Two"], "one that left is not shown");
}

#[tokio::test]
async fn a_star_stays_with_its_channel_and_older_builds_still_open_the_file() {
    let (dir, server) = (Dir::new("stars"), Server::start());
    server.page("/list", 200, "", LIST);
    let mut store = Store::open(&dir.db()).unwrap();
    let id = store.add("Mine", &Origin::Playlist(server.link("/list"))).unwrap();
    let client = feeds::fetch::client().unwrap();
    let key = |nth| Key { name: "Cricket".into(), guide: "cricket".into(), nth };
    store.favour(id, &key(0), true).unwrap();
    store.favour(id, &key(1), true).unwrap();
    store.favour(id, &key(1), false).unwrap();
    refresh(&client, &dir.db(), id, day()).await.unwrap();
    assert_eq!(Store::open(&dir.db()).unwrap().favourites(id).unwrap(), HashSet::from([key(0)]));
    let version: u32 =
        rusqlite::Connection::open(dir.db()).unwrap().query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
    assert_eq!(version, 2, "an older build refuses a higher one");
    store.remove(id).unwrap();
    assert!(store.favourites(id).unwrap().is_empty());
}

#[test]
fn what_is_hidden_is_kept_and_goes_with_its_playlist() {
    let dir = Dir::new("hidden");
    let mut store = Store::open(&dir.db()).unwrap();
    let add = |store: &Store| store.add("Mine", &Origin::Playlist(Place::File("l".into()))).unwrap();
    let (id, other) = (add(&store), add(&store));
    let key = |nth| Key { name: "Cricket".into(), guide: "cricket".into(), nth };
    let first = Hidden { groups: HashSet::from(["News".into(), "Sport".into()]), ..Hidden::default() };
    store.hide(id, &first).unwrap();
    let hidden = Hidden {
        groups: HashSet::from(["Sport".into()]),
        channels: HashMap::from([(key(0), Word::Shown), (key(1), Word::Hidden), (key(3), Word::Always)]),
        rules: Rules { copies: true, guide: false, fresh: true },
        seen: HashSet::from(["News".into()]),
    };
    store.hide(id, &hidden).unwrap();
    assert_eq!(Store::open(&dir.db()).unwrap().hidden(id).unwrap(), hidden);
    assert_eq!(store.hidden(other).unwrap(), Hidden::default());

    let (sport, both) = (["Sport".to_owned()], ["Sport".to_owned(), "News".to_owned()]);
    assert!(hidden.hides(&key(2), &sport, false));
    assert!(!hidden.hides(&key(2), &both, false), "one of its groups is shown");
    assert!(!hidden.hides(&key(2), &sport, true), "a star keeps it");
    assert!(!hidden.hides(&key(2), &[], false));
    assert!(!hidden.hides(&key(0), &sport, false) && hidden.hides(&key(1), &both, true), "its own word comes first");

    store.remove(id).unwrap();
    assert_eq!(store.hidden(id).unwrap(), Hidden::default());
}

#[test]
fn an_order_is_kept_list_by_list_and_goes_with_its_playlist() {
    let dir = Dir::new("order");
    let mut store = Store::open(&dir.db()).unwrap();
    let add = |store: &Store| store.add("Mine", &Origin::Playlist(Place::File("l".into()))).unwrap();
    let (id, other) = (add(&store), add(&store));
    let keys = |names: &[&str]| -> Arc<[Key]> {
        names.iter().map(|n| Key { name: (*n).into(), guide: String::new(), nth: 1 }).collect()
    };
    let sport = Listed::Group("Sport".into());
    let (groups, channels) = (keys(&["Sport", "News"]), keys(&["Golf", "Cricket", "Afl"]));
    let lists = [
        (Listed::Groups, Some(groups)),
        (sport.clone(), Some(keys(&["Golf"]))),
        (Listed::Group("News".into()), Some(keys(&["One"]))),
        (Listed::Favourites, Some(keys(&["Two", "One"]))),
    ];
    store.put_order(id, &lists).unwrap();
    store.put_order(id, &[(sport.clone(), Some(channels.clone())), (Listed::Groups, None)]).unwrap();
    store.put_channels(id, &tv::playlist::parse(LIST), &feeds::fetch::Version::default()).unwrap();
    let order = Store::open(&dir.db()).unwrap().order(id).unwrap();
    assert_eq!((order.len(), &order[&sport]), (3, &channels));
    assert_eq!(order[&Listed::Favourites], keys(&["Two", "One"]));
    assert!(store.order(other).unwrap().is_empty());
    store.remove(id).unwrap();
    assert!(store.order(id).unwrap().is_empty());
}

#[test]
fn groups_that_come_later_are_hidden_when_asked() {
    let mut hidden = Hidden { rules: Rules { fresh: true, ..Rules::default() }, ..Hidden::default() };
    assert!(hidden.meet(["News", "Sport"].into_iter()));
    assert!(hidden.groups.is_empty(), "nothing is new in a new playlist");
    assert!(hidden.meet(["News", "Events"].into_iter()));
    assert_eq!(hidden.groups, HashSet::from(["Events".into()]));
    assert!(!hidden.meet(["Sport"].into_iter()), "one that went away and came back is known");
    hidden.rules.fresh = false;
    assert!(hidden.meet(["Kids"].into_iter()));
    assert_eq!(hidden.groups.len(), 1);
}

#[test]
fn a_file_from_before_the_later_tables_gets_them() {
    let dir = Dir::new("older");
    drop(Store::open(&dir.db()).unwrap());
    let sql = rusqlite::Connection::open(dir.db()).unwrap();
    sql.execute_batch("DROP TABLE hidden_group; DROP TABLE hidden_channel; DROP TABLE hidden_rule; DROP TABLE placed")
        .unwrap();
    let store = Store::open(&dir.db()).unwrap();
    assert_eq!(store.hidden(1).unwrap(), Hidden::default());
    assert!(store.order(1).unwrap().is_empty());
}

fn guide(link: &str) -> Origin {
    Origin::Guide(Place::Web(Address::new(format!("http://h/{link}"))))
}

/// The links of the guides there are.
fn guides(store: &Store) -> Vec<String> {
    let link = |s: feeds::store::Source| match s.origin {
        Origin::Guide(Place::Web(link)) => Some(link.reveal().replace("http://h/", "")),
        _ => None,
    };
    store.sources().unwrap().into_iter().filter_map(link).collect()
}

fn two_lists(store: &Store) -> [i64; 2] {
    ["A", "B"].map(|name| store.add(name, &Origin::Playlist(Place::File(name.into()))).unwrap())
}

#[test]
fn a_shared_guide_stays_with_who_still_uses_it() {
    let mut store = Store::in_memory().unwrap();
    let [a, b] = two_lists(&store);
    let first = store.use_guide(a, "A", Some(&guide("1"))).unwrap();
    assert!(first.is_some(), "it has to be read");
    assert_eq!(store.use_guide(b, "B", Some(&guide("1"))).unwrap(), None, "it is there already");
    assert_eq!(store.guide_of(b).unwrap(), Some(first));

    // Another link for A, then none.
    assert!(store.use_guide(a, "A", Some(&guide("2"))).unwrap().is_some());
    assert_eq!((guides(&store), store.guide_of(b).unwrap()), (vec!["1".into(), "2".into()], Some(first)));
    // Alone with its guide, it only changes its link.
    let own = store.guide_of(a).unwrap();
    assert!(store.use_guide(a, "A", Some(&guide("3"))).unwrap().is_some());
    assert_eq!((guides(&store), store.guide_of(a).unwrap()), (vec!["1".into(), "3".into()], own));
    store.use_guide(a, "A", None).unwrap();
    assert_eq!((guides(&store), store.guide_of(a).unwrap()), (vec!["1".into()], Some(None)));

    store.use_guide(a, "A", Some(&guide("1"))).unwrap();
    store.remove(a).unwrap();
    assert_eq!(guides(&store), ["1"]);
    store.remove(b).unwrap();
    assert!(guides(&store).is_empty());
}

#[test]
fn the_guides_of_before_are_found_by_their_names() {
    let dir = Dir::new("guides");
    let mut store = Store::open(&dir.db()).unwrap();
    let list = |name: &str, file: &str| (name.to_owned(), Origin::Playlist(Place::File(file.into())));
    let all = [list("TV", "1"), ("TV".into(), guide("1")), list("TV", "2"), ("TV".into(), guide("2")), list("C", "3")];
    let ids = all.map(|(name, origin)| store.add(&name, &origin).unwrap());
    let sql = rusqlite::Connection::open(dir.db()).unwrap();
    sql.execute_batch("DROP TABLE guide_of").unwrap();
    store = Store::open(&dir.db()).unwrap();
    assert_eq!(store.guide_of(ids[0]).unwrap(), Some(Some(ids[1])));
    assert_eq!(store.guide_of(ids[2]).unwrap(), Some(Some(ids[3])));
    assert_eq!(store.guide_of(ids[4]).unwrap(), None);
    // C may use any of them.
    store.use_guide(ids[0], "TV", Some(&guide("new"))).unwrap();
    assert_eq!(guides(&store), ["1", "2", "new"]);
}

#[test]
fn a_backup_keeps_who_uses_which_guide() {
    let mut old = Store::in_memory().unwrap();
    // The numbers are others after it is restored.
    let gone = old.add("Gone", &guide("0")).unwrap();
    let [a, b] = two_lists(&old);
    old.use_guide(a, "A", Some(&guide("1"))).unwrap();
    old.use_guide(b, "B", Some(&guide("1"))).unwrap();
    old.remove(gone).unwrap();
    let c = old.add("C", &Origin::Playlist(Place::File("C".into()))).unwrap();
    old.use_guide(c, "C", None).unwrap();
    let all = written(backup::save(&old).unwrap());
    let mut new = Store::in_memory().unwrap();
    backup::restore(&mut new, &all).unwrap();
    let uses = |store: &Store| -> Vec<_> {
        let all = store.sources().unwrap();
        let link = |id: i64| all.iter().find(|s| s.id == id).unwrap().origin.clone();
        let lists = all.iter().filter(|s| !matches!(s.origin, Origin::Guide(_)));
        lists.map(|s| (s.name.clone(), store.guide_of(s.id).unwrap().map(|g| g.map(link)))).collect()
    };
    assert_eq!(uses(&new), uses(&old));
    backup::restore(&mut old, &all).unwrap();
    assert_eq!(uses(&new), uses(&old));
}

#[test]
fn the_channels_can_be_read_while_a_refresh_writes() {
    let dir = Dir::new("busy");
    drop(Store::open(&dir.db()).unwrap());
    let writer = rusqlite::Connection::open(dir.db()).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let began = std::time::Instant::now();
    assert!(Store::open(&dir.db()).unwrap().sources().unwrap().is_empty());
    assert!(began.elapsed() < std::time::Duration::from_secs(5));
}

/// As in a file, to another PC.
fn written(all: Vec<backup::Saved>) -> Vec<backup::Saved> {
    serde_json::from_str(&serde_json::to_string(&all).unwrap()).unwrap()
}

#[test]
fn a_backup_brings_back_what_was_chosen() {
    let list = |names: [&str; 2]| {
        tv::playlist::parse(&format!(
            "#EXTM3U\n#EXTINF:-1 group-title=\"News\",{}\nhttp://h/1\n#EXTINF:-1,{}\nhttp://h/2\n",
            names[0], names[1]
        ))
    };
    let key = |name: &str| Key { name: name.into(), guide: String::new(), nth: 0 };
    let mut old = Store::in_memory().unwrap();
    let login = Origin::Xtream(Login::new("tv.example.org:8080", "me", "s3cret").unwrap());
    let link = Origin::Playlist(Place::Web(Address::new("http://h/get.php?password=s3cret")));
    let guide = Origin::Guide(Place::Web(Address::new("http://h/xmltv.php?password=s3cret")));
    let home = old.add("Home", &login).unwrap();
    old.add("Home", &guide).unwrap();
    old.add("Other", &link).unwrap();
    old.put_channels(home, &list(["One", "Two"]), &Default::default()).unwrap();
    old.favour(home, &key("Two"), true).unwrap();
    let hidden = Hidden {
        groups: HashSet::from(["News".into()]),
        channels: HashMap::from([(key("One"), Word::Always), (key("Two"), Word::Hidden)]),
        rules: Rules { copies: true, guide: false, fresh: true },
        seen: HashSet::from(["News".into()]),
    };
    old.hide(home, &hidden).unwrap();
    let order = [Listed::All, Listed::Group("News".into())].map(|l| (l, Some([key("Two"), key("One")].into())));
    old.put_order(home, &order).unwrap();

    let all = written(backup::save(&old).unwrap());
    let mut new = Store::in_memory().unwrap();
    new.add("Gone", &Origin::Playlist(Place::File("/gone.m3u".into()))).unwrap();
    assert!(backup::restore(&mut new, &all).unwrap().is_empty());
    let has = |store: &Store| -> Vec<_> { store.sources().unwrap().into_iter().map(|s| (s.name, s.origin)).collect() };
    assert_eq!(has(&new), has(&old));
    let id = new.sources().unwrap()[0].id;
    let chosen =
        |store: &Store, id| (store.favourites(id).unwrap(), store.hidden(id).unwrap(), store.order(id).unwrap());
    assert_eq!(chosen(&new, id), chosen(&old, home));

    // On the PC it came from, the channels stay: the provider may be down.
    backup::restore(&mut old, &all).unwrap();
    let id = old.sources().unwrap()[0].id;
    assert_eq!(old.channels(id).unwrap().len(), 2);
    assert!(old.source(id).unwrap().refreshed.is_some());
    assert_eq!(chosen(&old, id), chosen(&new, new.sources().unwrap()[0].id));

    // Without the logins, nothing of them is in it, and the playlists say that they wait.
    let bare: Vec<_> = all.into_iter().map(backup::Saved::without_login).collect();
    let text = serde_json::to_string(&bare).unwrap();
    assert!(["s3cret", "example.org", "http", "\"me\""].iter().all(|secret| !text.contains(secret)), "{text}");
    let before = has(&old);
    assert!(backup::restore(&mut old, &written(bare.clone())).unwrap().is_empty());
    assert_eq!(has(&old), before, "what is there already keeps its login");
    let mut empty = Store::in_memory().unwrap();
    assert_eq!(backup::restore(&mut empty, &written(bare)).unwrap(), ["Home", "Other"]);
    let sources = empty.sources().unwrap();
    assert!(sources.len() == 2 && sources.iter().all(|s| s.origin.is_blank()));
    assert_eq!(chosen(&empty, sources[0].id).0, HashSet::from([key("Two")]));
}
