#![allow(clippy::unwrap_used, reason = "a failed unwrap is a failed test")]

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{Disk, says};
use pc::tmdb::{Error, Tmdb};
use pc::{Answer, Index, Kind, Lookup, Source};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A 32 character key is a v3 key, anything else a v4 token.
const KEY: &str = "0123456789abcdef0123456789abcdef";

/// What was asked, with its headers.
type Asked = Arc<Mutex<Vec<String>>>;

/// Answers each request with what `answer` says for its path and query.
async fn server(answer: impl Fn(&str) -> (u16, Value) + Send + 'static) -> (String, Asked) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("http://{}/3", listener.local_addr().unwrap());
    let asked = Asked::default();
    let log = Arc::clone(&asked);
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                match socket.read(&mut buffer).await.unwrap() {
                    0 => break,
                    n => request.extend_from_slice(&buffer[..n]),
                }
            }
            let request = String::from_utf8_lossy(&request).into_owned();
            let target = request.split(' ').nth(1).unwrap_or_default().to_owned();
            log.lock().unwrap().push(request);
            let (status, body) = answer(&target);
            let body = body.to_string();
            let response = format!(
                "HTTP/1.1 {status} X\r\nretry-after: 1\r\nlocation: http://127.0.0.1:1/\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    });
    (host, asked)
}

fn film(id: u64, title: &str, original: &str, date: &str) -> Value {
    json!({ "id": id, "title": title, "original_title": original, "release_date": date })
}

fn catalogue(target: &str) -> (u16, Value) {
    let (path, query) = target.split_once('?').unwrap();
    let page = |results: Value| (200, json!({ "page": 1, "total_pages": 1, "results": results }));
    match path {
        "/3/search/movie" if query.contains("query=Sintel") => page(json!([
            film(1, "Sintel, the game", "Sintel, the game", "2010-01-01"),
            film(45745, "Sintel", "Sintel", "2010-09-27")
        ])),
        "/3/search/movie" if query.contains("query=Twins") => {
            page(json!([film(2, "Twins", "Twins", "2008-01-01"), film(3, "Twins", "Twins", "2009-01-01")]))
        }
        "/3/search/movie" => page(json!([])),
        "/3/movie/45745" => (
            200,
            json!({ "id": 45745, "title": "Sintel", "release_date": "2010-09-27", "overview": "Un dragon.",
                "runtime": 15, "poster_path": "/p.jpg", "backdrop_path": "/b.jpg", "imdb_id": "tt1727587",
                "credits": { "crew": [{ "name": "Colin Levy", "job": "Director" }, { "name": "X", "job": "Writer" }] } }),
        ),
        "/3/find/tt0133093" => (200, json!({ "movie_results": [film(603, "Matrix", "The Matrix", "1999-03-30")] })),
        "/3/movie/603" => (200, film(603, "Matrix", "The Matrix", "1999-03-30")),
        "/3/search/tv" => page(json!([{ "id": 42, "name": "Night Harbour", "first_air_date": "2015-01-01" }])),
        "/3/tv/42" => (
            200,
            json!({ "id": 42, "name": "Night Harbour", "first_air_date": "2015-01-01",
                "created_by": [{ "name": "A" }, { "name": "B" }], "episode_run_time": [52],
                "external_ids": { "imdb_id": "tt7654321" } }),
        ),
        _ => (404, json!({})),
    }
}

async fn ask(tmdb: &Tmdb, lookups: Vec<Lookup>) -> Vec<Answer> {
    let mut answers = Vec::new();
    for lookup in &lookups {
        answers.push(tmdb.look_up(lookup).await.unwrap());
    }
    answers
}

/// The app scans on one thread, asks on another and watches from a third.
#[test]
fn everything_can_change_thread() {
    fn send<T: Send + 'static>() {}
    fn sendable<T: Send>(_: T) {}
    send::<Index>();
    send::<pc::Watcher>();
    send::<pc::Report>();
    send::<pc::Video>();
    send::<Answer>();
    send::<Lookup>();
    let tmdb = Tmdb::new(pc::tmdb::HOST, KEY, "en-US").unwrap();
    sendable(tmdb.details(Kind::Film, 1));
    sendable(tmdb.search(Kind::Film, "Sintel", None));
}

#[tokio::test]
async fn only_sure_answers_are_taken_and_nothing_is_asked_twice() {
    let disk = Disk::new();
    for name in [
        "sintel.2010.mkv",
        "Twins.2008.mkv",
        "Invented.Film.2001.mkv",
        "video {imdb-tt0133093}.mkv",
        "Night Harbour (2015)/Season 1/S01E01.mkv",
        "Night Harbour (2015)/Season 1/S01E02.mkv",
        "VID_0001.mp4",
    ] {
        disk.video(name);
    }
    let mut index = disk.open();
    disk.scan(&mut index);

    let (host, asked) = server(catalogue).await;
    let tmdb = Tmdb::new(&host, KEY, "fr-FR").unwrap();
    let lookups = index.lookups(tmdb.language());
    assert_eq!(lookups.len(), 5, "one for the two episodes, none for the camera");
    let answers = ask(&tmdb, lookups).await;
    index.record(answers).unwrap();

    let videos = disk.videos(&index);
    let all: Vec<String> = videos.values().map(says).collect();
    assert_eq!(
        all,
        [
            "Invented Film (2001)",
            "Night Harbour (2015) S1E1",
            "Night Harbour (2015) S1E2",
            "Twins (2008)",
            "?",
            "Sintel (2010)",
            "Matrix (1999)",
        ]
    );
    let sintel = videos["sintel.2010.mkv"].identity.as_ref().unwrap();
    assert_eq!((sintel.by, sintel.work.tmdb, sintel.work.runtime), (Source::Name, Some(45745), Some(15)));
    assert_eq!(sintel.work.director, "Colin Levy");
    assert_eq!((sintel.work.poster.as_deref(), sintel.work.backdrop.as_deref()), (Some("/p.jpg"), Some("/b.jpg")));
    let twins = videos["Twins.2008.mkv"].identity.as_ref().unwrap();
    assert_eq!(twins.work.tmdb, None, "two films could be meant");
    let series = &videos["Night Harbour (2015)/Season 1/S01E01.mkv"].identity.as_ref().unwrap().work;
    assert_eq!(
        (series.director.as_str(), series.runtime, series.imdb.as_deref()),
        ("A, B", Some(52), Some("tt7654321"))
    );

    let first = asked.lock().unwrap().len();
    assert!(asked.lock().unwrap().iter().all(|r| r.contains("language=fr-FR") && r.contains(KEY)));
    assert!(index.lookups("fr-FR").is_empty());
    let mut index: Index = disk.open();
    disk.scan(&mut index);
    assert!(index.lookups("fr-FR").is_empty());
    assert_eq!(asked.lock().unwrap().len(), first);
    assert_eq!(index.lookups("en-US").len(), 5, "another language is another question");
    assert!(!std::fs::read_to_string(&disk.index).unwrap().contains(KEY));
}

#[tokio::test]
async fn a_result_chosen_by_hand() {
    let disk = Disk::new();
    let file = disk.video("VID_0001.mp4");
    let mut index = disk.open();
    disk.scan(&mut index);
    let (host, asked) = server(catalogue).await;
    // A token goes in a header, not in the address.
    let tmdb = Tmdb::new(&host, "a.long.token", "fr-FR").unwrap();

    let candidates = tmdb.search(Kind::Film, "Sintel", Some(2010)).await.unwrap();
    assert_eq!(candidates.len(), 2);
    index.set_match(&file, candidates[1].clone()).unwrap();
    let answers = ask(&tmdb, index.lookups("fr-FR")).await;
    index.record(answers).unwrap();
    let video = &index.videos()[0];
    let identity = video.identity.as_ref().unwrap();
    assert_eq!((identity.by, identity.work.director.as_str()), (Source::Hand, "Colin Levy"));

    let asked = asked.lock().unwrap();
    assert!(asked.iter().all(|r| r.contains("authorization: Bearer a.long.token") && !r.contains("api_key")));
}

#[tokio::test]
async fn too_many_requests_are_waited_out() {
    let count = Mutex::new(0);
    let (host, asked) = server(move |target| {
        let mut count = count.lock().unwrap();
        *count += 1;
        if *count == 1 { (429, json!({})) } else { catalogue(target) }
    })
    .await;
    let tmdb = Tmdb::new(&host, KEY, "en-US").unwrap();
    let start = Instant::now();
    assert_eq!(tmdb.details(Kind::Film, 45745).await.unwrap().title, "Sintel");
    assert!(start.elapsed() >= Duration::from_millis(900));
    assert_eq!(asked.lock().unwrap().len(), 2);

    let (host, asked) = server(|_| (429, json!({}))).await;
    let tmdb = Tmdb::new(&host, KEY, "en-US").unwrap();
    assert!(matches!(tmdb.details(Kind::Film, 1).await, Err(Error::RateLimited)));
    assert_eq!(asked.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn failures_lose_nothing_and_never_show_the_key() {
    let disk = Disk::new();
    disk.video("sintel.2010.mkv");
    let mut index = disk.open();
    disk.scan(&mut index);

    let mut errors = Vec::new();
    for status in [401, 500, 302, 200] {
        let (host, asked) = server(move |_| (status, json!("nonsense"))).await;
        let tmdb = Tmdb::new(&host, KEY, "en-US").unwrap();
        errors.push(tmdb.look_up(&index.lookups("en-US")[0]).await.unwrap_err());
        assert_eq!(asked.lock().unwrap().len(), 1, "no redirect is followed");
        assert!(!format!("{tmdb:?}").contains(KEY));
    }
    // Nothing listens on this port.
    let offline = Tmdb::new("http://127.0.0.1:1/3", KEY, "en-US").unwrap();
    errors.push(offline.look_up(&index.lookups("en-US")[0]).await.unwrap_err());

    let [Error::BadKey, Error::Server(500), Error::Server(302), Error::Unexpected, Error::Offline] = &errors[..] else {
        panic!("{errors:?}");
    };
    for error in &errors {
        assert!(!format!("{error} {error:?}").contains(KEY), "{error:?}");
    }
    assert_eq!(index.lookups("en-US").len(), 1, "still to be asked");
    assert_eq!(says(&index.videos()[0]), "Sintel (2010)");
    assert!(matches!(Tmdb::new("http://x/3", " ", "en-US"), Err(Error::BadKey)));
}
