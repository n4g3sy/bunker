//! The client against a real Silo server, a throwaway one: never the user's. Ignored in a normal run, because it needs
//! the server and ffmpeg. `.github/workflows/silo.yml` starts the server and runs these one at a time.
//!
//! The clips show the second they are at as eight black or white bars, one per bit, so that a decoded frame says where
//! a stream really is, converted or not.
#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::Method;
use reqwest::header::RANGE;
use serde_json::{Value, json};
use silo::playback::{Again, Attempt, Decoder, Machine, Opened, PROGRESSIVE, Wanted, uuid};
use silo::types::{ItemDetail, ProgressSyncItem, SubtitlePreferenceUpdate, SubtitleSignatureUpdate};
use silo::{Change, Client, Poll, Proof, Tokens, Url};
use tokio::sync::OnceCell;

/// Seconds, frames per second.
const LENGTH: u32 = 120;
const RATE: u32 = 10;

#[derive(Clone, Copy)]
enum Video {
    H264,
    Hevc,
}

/// One film per test that writes, so that no test sees what another left.
const FILMS: [(&str, u32, Video, &str, &str); 10] = [
    ("Paper Lantern", 2021, Video::H264, "aac", "mp4"),
    ("Glass Harbour", 2022, Video::H264, "aac", "mp4"),
    ("Quiet Orchard", 2019, Video::H264, "aac", "mp4"),
    ("Tin Compass", 2018, Video::H264, "aac", "mkv"),
    ("Salt Meridian", 2020, Video::H264, "aac", "mp4"),
    ("Amber Relay", 2023, Video::Hevc, "aac", "mkv"),
    ("Cobalt Ferry", 2017, Video::H264, "ac3", "mkv"),
    ("Winter Signal", 2016, Video::H264, "aac", "mp4"),
    ("Copper Vane", 2015, Video::H264, "aac", "mp4"),
    ("Marble Tide", 2014, Video::H264, "aac", "mp4"),
];

struct Film {
    id: String,
    file: String,
    path: PathBuf,
}

/// What the first test to run prepares for all of them.
struct Server {
    base: Url,
    password: String,
    /// One sign-in for all: the server limits how many it takes in a minute.
    tokens: Tokens,
    /// The profile of the account that was set up, the administrator.
    owner: String,
    films: HashMap<&'static str, Film>,
}

static SERVER: OnceCell<Server> = OnceCell::const_new();

const USER: &str = "bunker-ci";

fn environment(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set: see .github/workflows/silo.yml"))
}

async fn server() -> &'static Server {
    SERVER.get_or_init(prepare).await
}

/// Requests the app does not make: setting the server up, and looking at it as its administrator.
async fn raw(base: &Url, method: Method, path: &str, who: Option<(&str, &str)>, body: Option<Value>) -> (u16, Value) {
    let mut request = reqwest::Client::new().request(method, base.join(path).unwrap());
    if let Some((token, profile)) = who {
        request = request.bearer_auth(token);
        if !profile.is_empty() {
            request = request.header("X-Profile-Id", profile);
        }
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    let answer = request.send().await.unwrap();
    let status = answer.status().as_u16();
    (status, answer.json().await.unwrap_or(Value::Null))
}

impl Server {
    fn client(&self, profile: &str) -> Client {
        let proof = (!profile.is_empty()).then(|| Proof { id: profile.into(), token: None });
        Client::new(self.base.clone(), Some(self.tokens.clone()), proof, || {}).unwrap()
    }

    /// As the administrator.
    async fn admin(&self, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
        raw(&self.base, method, path, Some((&self.tokens.access, &self.owner)), body).await
    }

    /// As a profile, what the client has no operation for.
    async fn read(&self, profile: &str, path: &str) -> Value {
        let (status, body) = raw(&self.base, Method::GET, path, Some((&self.tokens.access, profile)), None).await;
        assert_eq!(status, 200, "GET {path}: {body}");
        body
    }

    /// A profile of its own, with nothing watched yet.
    async fn new_profile(&self, name: &str, pin: Option<&str>) -> String {
        let mut body = json!({ "name": name });
        if let Some(pin) = pin {
            body["pin"] = pin.into();
        }
        let (status, made) = self.admin(Method::POST, "/api/v2/profiles", Some(body)).await;
        assert_eq!(status, 201, "create the profile {name}: {made}");
        made["id"].as_str().unwrap().to_owned()
    }

    /// The sessions the server shows its administrator as running.
    async fn open_sessions(&self) -> Vec<String> {
        let (status, list) = self.admin(Method::GET, "/api/v2/admin/sessions?limit=50", None).await;
        assert_eq!(status, 200, "admin sessions: {list}");
        list["items"].as_array().unwrap().iter().map(|s| s["session_id"].as_str().unwrap().to_owned()).collect()
    }

    /// The running list is written a little after the start.
    async fn listed(&self, session: &str) -> bool {
        let until = Instant::now() + Duration::from_secs(30);
        while Instant::now() < until {
            if self.open_sessions().await.iter().any(|s| s == session) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        false
    }
}

async fn prepare() -> Server {
    let base = Url::parse(&environment("SILO_TEST_URL")).unwrap();
    assert!(
        matches!(base.host_str(), Some("127.0.0.1" | "localhost")),
        "these tests create accounts and write progress: only against a server on this machine"
    );
    let media = PathBuf::from(environment("SILO_TEST_MEDIA"));
    let password = environment("SILO_TEST_PASSWORD");
    let paths = make_media(&media);

    let (status, setup) = raw(&base, Method::GET, "/api/v2/system/setup", None, None).await;
    assert_eq!(status, 200, "setup status: {setup}");
    if setup["needs_setup"] == true {
        let body = json!({
            "username": USER,
            "email": "bunker-ci@example.test",
            "password": password,
            "create_default_profile": true,
            "default_profile_name": "Camille",
        });
        let (status, answer) = raw(&base, Method::POST, "/api/v2/auth/setup", None, Some(body)).await;
        assert_eq!(status, 201, "first-run setup: {}", answer["detail"]);
    }

    let (found, info) = Client::discover(base.as_str()).await.unwrap();
    println!("server version {}", info.server_version);
    let client = Client::new(found, None, None, || {}).unwrap();
    client.sign_in(USER, &password).await.unwrap();
    let tokens = client.tokens().unwrap();
    let owner = client.profiles().await.unwrap().into_iter().find(|p| p.is_primary).unwrap().id;
    let mut server = Server { base, password, tokens, owner, films: HashMap::new() };

    let (status, libraries) = server.admin(Method::GET, "/api/v2/libraries", None).await;
    assert_eq!(status, 200, "libraries: {libraries}");
    if libraries["items"].as_array().is_none_or(Vec::is_empty) {
        for (name, kind, path) in [("Films", "movies", "films"), ("Shows", "series", "shows")] {
            let body = json!({ "name": name, "type": kind, "paths": [format!("/mnt/media/{path}")] });
            let (status, made) = server.admin(Method::POST, "/api/v2/libraries", Some(body)).await;
            assert_eq!(status, 201, "create the library {name}: {made}");
        }
    }
    server.films = scanned(&server.client(&server.owner), paths).await;
    server
}

/// Waits for the scan: every film with a file that was probed, and the two episodes.
async fn scanned(client: &Client, paths: HashMap<&'static str, PathBuf>) -> HashMap<&'static str, Film> {
    let until = Instant::now() + Duration::from_secs(300);
    loop {
        let mut films = HashMap::new();
        let cards = client.catalog("movie", None).await.unwrap().items;
        for (title, path) in &paths {
            let Some(card) = cards.iter().find(|c| c.title == *title) else { continue };
            let Ok(watch) = client.watch(&card.content_id).await else { continue };
            let Some(version) = watch.versions.first().filter(|v| v.duration_seconds > f64::from(LENGTH - 2)) else {
                continue;
            };
            let film = Film { id: card.content_id.clone(), file: version.file_id.clone(), path: path.clone() };
            films.insert(*title, film);
        }
        let series = client.catalog("series", None).await.unwrap().items;
        let seasons = match series.first() {
            Some(series) => client.seasons(&series.content_id).await.unwrap(),
            None => Vec::new(),
        };
        let episodes = match seasons.first() {
            Some(season) => client.episodes(&season.content_id).await.unwrap().len(),
            None => 0,
        };
        if films.len() == paths.len() && episodes == 2 {
            return films;
        }
        assert!(
            Instant::now() < until,
            "the scan did not finish: {} of {} films ({:?}), {episodes} episodes",
            films.len(),
            paths.len(),
            cards.iter().map(|c| &c.title).collect::<Vec<_>>(),
        );
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

// ---- media -------------------------------------------------------------------------------

fn ffmpeg(args: &[&str]) {
    let done = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-y"]).args(args).status().unwrap();
    assert!(done.success(), "ffmpeg failed: {args:?}");
}

fn text(path: &Path) -> &str {
    path.to_str().unwrap()
}

/// The picture: eight bars that spell the second in binary.
fn picture(to: &Path, codec: &[&str]) {
    let source = format!(
        "color=black:s=640x360:r={RATE}:d={LENGTH},format=yuv420p,\
         geq=lum='if(mod(floor(floor(T)/pow(2\\,floor(X/80)))\\,2)\\,235\\,16)':cb=128:cr=128"
    );
    let mut args = vec!["-f", "lavfi", "-i", &source];
    args.extend(codec);
    args.extend(["-bf", "0", "-pix_fmt", "yuv420p", text(to)]);
    ffmpeg(&args);
}

/// The library on disk, the folders as the server expects them.
fn make_media(media: &Path) -> HashMap<&'static str, PathBuf> {
    let parts = media.join("parts");
    std::fs::create_dir_all(&parts).unwrap();
    let (h264, hevc) = (parts.join("h264.mp4"), parts.join("hevc.mkv"));
    picture(&h264, &["-c:v", "libx264", "-preset", "veryfast", "-g", "10"]);
    picture(&hevc, &["-c:v", "libx265", "-preset", "ultrafast", "-x265-params", "log-level=error:keyint=10"]);

    let file = |video: Video, audio: &str, tone: usize, to: &Path| {
        let source = match video {
            Video::H264 => &h264,
            Video::Hevc => &hevc,
        };
        // A tone of its own: no two files are the same.
        let sine = format!("sine=frequency={}:duration={LENGTH}", 300 + 40 * tone);
        let maps = ["-map", "0:v", "-map", "1:a", "-c:v", "copy", "-c:a", audio, "-shortest"];
        let mut args = vec!["-i", text(source), "-f", "lavfi", "-i", &sine];
        args.extend(maps);
        args.push(text(to));
        ffmpeg(&args);
    };

    let mut films = HashMap::new();
    for (tone, (title, year, video, audio, container)) in FILMS.into_iter().enumerate() {
        let name = format!("{title} ({year})");
        let folder = media.join("films").join(&name);
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(format!("{name}.{container}"));
        file(video, audio, tone, &path);
        let nfo = format!(
            "<movie><title>{title}</title><year>{year}</year><plot>Invented for the tests.</plot>\
             <actor><name>Ada Quill</name><role>Keeper</role></actor></movie>"
        );
        std::fs::write(folder.join(format!("{name}.nfo")), nfo).unwrap();
        films.insert(title, path);
    }

    let show = media.join("shows/The Salt Line (2022)");
    let season = show.join("Season 01");
    std::fs::create_dir_all(&season).unwrap();
    std::fs::write(show.join("tvshow.nfo"), "<tvshow><title>The Salt Line</title><year>2022</year></tvshow>").unwrap();
    for episode in 1..=2 {
        file(Video::H264, "aac", 20 + episode, &season.join(format!("The Salt Line - S01E0{episode}.mp4")));
    }
    films
}

/// Addresses are signed: what ffmpeg says about one must not reach the log with its signature.
fn unsigned(text: &str) -> String {
    text.split_whitespace().map(|word| word.split('?').next().unwrap_or_default()).collect::<Vec<_>>().join(" ")
}

fn input_options(command: &mut Command, input: &str) {
    if input.starts_with("http") {
        command.args(["-rw_timeout", "60000000"]);
    }
}

/// The second written on the frame found `at` seconds into what `input` delivers.
fn second_shown(input: &str, at: f64) -> u32 {
    let mut command = Command::new("ffmpeg");
    command.args(["-v", "error", "-nostdin"]);
    input_options(&mut command, input);
    if at > 0. {
        command.args(["-ss", &at.to_string()]);
    }
    command.args(["-i", input, "-map", "0:v:0", "-frames:v", "1"]);
    command.args(["-vf", "scale=8:1:flags=area,format=gray", "-f", "rawvideo", "-"]);
    let done = command.output().unwrap();
    let said = unsigned(&String::from_utf8_lossy(&done.stderr));
    assert!(done.status.success() && done.stdout.len() == 8, "no frame at {at} s: {said}");
    done.stdout.iter().enumerate().map(|(bit, level)| u32::from(*level > 128) << bit).sum()
}

/// The second written on the first frame mpv shows when it opens `url` at `at`, which is how the app opens a stream.
fn second_played(url: &str, at: f64, options: &[&str]) -> u32 {
    let out = std::env::temp_dir().join(format!("bunker-frame-{}", uuid().unwrap()));
    let mut command = Command::new("mpv");
    command.args(["--no-config", "--really-quiet", "--ao=null", "--hwdec=no", "--network-timeout=60"]);
    command.args(options);
    command.args(["--vo=image", "--frames=1", &format!("--vo-image-outdir={}", text(&out))]);
    let done = command.args([&format!("--start={at}"), url]).output().unwrap();
    let said = unsigned(&String::from_utf8_lossy(&done.stdout));
    let frame = out.join("00000001.jpg");
    assert!(done.status.success() && frame.exists(), "mpv showed nothing at {at} s: {said}");
    let shown = second_shown(text(&frame), 0.);
    std::fs::remove_dir_all(out).unwrap();
    shown
}

/// Codec of the video and of the audio.
fn probe(input: &str) -> (String, String) {
    let mut command = Command::new("ffprobe");
    command.args(["-v", "error"]);
    input_options(&mut command, input);
    command.args(["-show_entries", "stream=codec_type,codec_name", "-of", "json", input]);
    let done = command.output().unwrap();
    assert!(done.status.success(), "ffprobe: {}", unsigned(&String::from_utf8_lossy(&done.stderr)));
    let found: Value = serde_json::from_slice(&done.stdout).unwrap();
    let codec = |kind: &str| {
        let streams = found["streams"].as_array().unwrap();
        let stream = streams.iter().find(|s| s["codec_type"] == kind);
        stream.unwrap_or_else(|| panic!("no {kind} stream"))["codec_name"].as_str().unwrap().to_owned()
    };
    (codec("video"), codec("audio"))
}

// ---- playing -----------------------------------------------------------------------------

/// H.264 and AAC only: HEVC and AC-3 have to be converted for it.
fn machine() -> Arc<Machine> {
    let h264 =
        Decoder { codec: "h264".into(), hardware: false, depths: vec![8], width: 1920, height: 1080, frame_rate: 60 };
    Arc::new(Machine { video: vec![h264], audio: vec!["aac".into()] })
}

fn wanted(film: &Film, position: f64) -> Wanted {
    Wanted {
        id: uuid().unwrap(),
        file: film.file.clone(),
        position,
        audio: None,
        subtitle: None,
        quality: "auto".into(),
        fixed: false,
    }
}

fn ready(opened: Opened) -> Attempt {
    match opened {
        Opened::Ready(attempt) => *attempt,
        Opened::Refused(terminal) => panic!("refused: {} {}", terminal.reason, terminal.message),
    }
}

async fn start(client: &Client, film: &Film, position: f64) -> Attempt {
    ready(Attempt::start(client, machine(), &wanted(film, position)).await.unwrap())
}

async fn left_at(client: &Client, film: &Film) -> Option<f64> {
    let all = client.progress().await.unwrap();
    all.iter().find(|p| p.media_item_id == film.id).map(|p| p.position_seconds)
}

fn near(found: f64, wanted: f64) -> bool {
    (found - wanted).abs() <= 2.
}

/// Writes what the server decided, without the signatures.
async fn describe(label: &str, attempt: &Attempt) {
    let plan = &attempt.plan;
    let url = attempt.stream().unwrap();
    let path = url.split('?').next().unwrap_or_default();
    println!("{label}: {} {path} {:?}", plan.delivery, plan.timeline);
    if path.ends_with(".m3u8") {
        let playlist = reqwest::get(&url).await.unwrap().text().await.unwrap();
        for line in playlist.lines().take(14) {
            println!("    {}", unsigned(line));
        }
    }
}

/// The stream of a plan delivers H.264 and AAC, and shows `position` where the plan says the player starts.
async fn delivers(label: &str, attempt: &Attempt, position: f64) {
    describe(label, attempt).await;
    let line = &attempt.plan.timeline;
    let url = attempt.stream().unwrap();
    assert_eq!(probe(&url), ("h264".into(), "aac".into()), "{label}");
    let film_time = line.player_start_seconds + line.timeline_offset_seconds;
    assert!(near(film_time, position), "{label}: the timeline says {film_time}, asked {position}");
    let shown = second_played(&url, line.player_start_seconds, &[]);
    let jumped = second_shown(&url, line.player_start_seconds);
    println!("{label}: asked {position}, mpv shows {shown}, ffmpeg jumping there shows {jumped}");
    // Loose on purpose: in HLS mpv sometimes opens one segment late.
    assert!(near(f64::from(shown), position), "{label}: asked {position}, mpv shows {shown}");

    let base = Url::parse(&url).unwrap();
    if base.path().ends_with(".m3u8") {
        // The server is not the late one: the 2 s segment for this position begins with it.
        let number = (position / 2.) as u32;
        let mut segment = base.join(&format!("segment/seg_{number:05}.ts")).unwrap();
        segment.set_query(base.query());
        assert_eq!(second_shown(segment.as_str(), 0.), number * 2, "{label}: segment {number}");
        // What makes mpv exact. Not below 2 s, where the same option shows second 4.
        if position >= 2. {
            let earlier = second_played(&url, line.player_start_seconds, &["--hr-seek-demuxer-offset=2"]);
            println!("{label}: mpv seeking 2 s earlier in the stream shows {earlier}");
            assert_eq!(f64::from(earlier), position, "{label}: with the demuxer offset");
        }
    }
}

async fn converted(film: &str) {
    let server = server().await;
    let client = server.client(&server.owner);
    let film = &server.films[film];
    let attempt = start(&client, film, 0.).await;
    assert!(!attempt.is_original(), "played as it is: {}", attempt.plan.delivery);
    assert!(attempt.plan.delivery.starts_with("server_"), "{}", attempt.plan.delivery);
    delivers("converted, from the start", &attempt, 0.).await;
    attempt.stop(0.).await.unwrap();
}

// ---- the tests ---------------------------------------------------------------------------

#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn first_run_sign_in_profiles_libraries_catalog_detail_and_watch() {
    let server = server().await;
    let client = Client::new(server.base.clone(), None, None, || {}).unwrap();
    client.sign_in(USER, &server.password).await.unwrap();
    let wrong = client.sign_in(USER, "not-the-password").await.unwrap_err();
    assert!(matches!(wrong, silo::Error::Refused { status: 401, .. }), "{wrong}");

    let profiles = client.profiles().await.unwrap();
    let owner = profiles.iter().find(|p| p.is_primary).unwrap();
    assert_eq!((owner.name.as_str(), owner.has_pin), ("Camille", false));

    let client = server.client(&server.owner);
    let cards = client.catalog("movie", None).await.unwrap();
    assert_eq!(cards.items.len(), FILMS.len());
    assert!(cards.next().is_none());
    let film = &server.films["Paper Lantern"];
    let detail: ItemDetail = serde_json::from_value(client.item(&film.id).await.unwrap()).unwrap();
    assert_eq!((detail.card.title.as_str(), detail.card.year), ("Paper Lantern", Some(2021)));
    let version = &detail.versions[0];
    assert_eq!((version.codec_video.as_str(), version.codec_audio.as_str()), ("h264", "aac"), "{version:?}");
    assert_eq!(version.file_size, std::fs::metadata(&film.path).unwrap().len());
    assert!(near(version.duration, f64::from(LENGTH)) && version.file_id == film.file);

    let watch = client.watch(&film.id).await.unwrap();
    assert_eq!(watch.content_id, film.id);
    assert!(near(watch.versions[0].duration_seconds, f64::from(LENGTH)));
    assert_eq!(watch.versions[0].audio_tracks[0].codec.as_deref(), Some("aac"));
}

#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn direct_play_is_the_file_itself_without_a_session_header() {
    let server = server().await;
    let client = server.client(&server.owner);
    let film = &server.films["Paper Lantern"];
    let attempt = start(&client, film, 0.).await;
    describe("direct", &attempt).await;
    assert!(attempt.is_original(), "{}", attempt.plan.delivery);
    let url = attempt.stream().unwrap();
    // A bare request: no token, no profile.
    let answer = reqwest::Client::new().get(&url).header(RANGE, "bytes=1000-4999").send().await.unwrap();
    assert_eq!(answer.status().as_u16(), 206);
    assert_eq!(answer.bytes().await.unwrap(), &std::fs::read(&film.path).unwrap()[1000..5000]);
    assert_eq!(second_played(&url, 42.5, &[]), 42);
    attempt.stop(0.).await.unwrap();
}

#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn a_video_codec_the_machine_lacks_is_converted() {
    converted("Amber Relay").await;
}

#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn an_audio_codec_the_machine_lacks_is_converted() {
    converted("Cobalt Ferry").await;
}

#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn a_position_is_reached_at_the_start_after_a_cut_and_after_a_seek() {
    let server = server().await;
    let client = server.client(&server.owner);

    let film = &server.films["Paper Lantern"];
    let mut direct = start(&client, film, 42.).await;
    assert!(direct.is_original() && direct.reaches(70.));
    assert_eq!(direct.plan.timeline.player_start_seconds, 42.);
    assert!(direct.again(&Again::Lost, 55.).await.unwrap().is_none());
    describe("direct, after a cut", &direct).await;
    assert!(direct.is_original());
    assert_eq!(direct.plan.timeline.player_start_seconds, 55.);
    assert_eq!(second_shown(&direct.stream().unwrap(), 55.5), 55);
    direct.stop(0.).await.unwrap();

    for name in ["Amber Relay", "Cobalt Ferry"] {
        let film = &server.films[name];
        let mut attempt = start(&client, film, 30.).await;
        delivers(&format!("{name}, resumed"), &attempt, 30.).await;
        let reaches = attempt.reaches(80.);
        assert!(attempt.again(&Again::Moved, 80.).await.unwrap().is_none());
        println!("{name}: reaches(80) was {reaches}, progressive: {}", attempt.plan.delivery == PROGRESSIVE);
        delivers(&format!("{name}, moved"), &attempt, 80.).await;
        assert!(attempt.again(&Again::Lost, 50.).await.unwrap().is_none());
        delivers(&format!("{name}, after a cut"), &attempt, 50.).await;
        attempt.stop(0.).await.unwrap();
    }
}

#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn progress_is_kept_by_report_stop_and_catch_up() {
    let server = server().await;
    let client = server.client(&server.owner);
    let film = &server.films["Glass Harbour"];
    let mut attempt = start(&client, film, 0.).await;
    assert!(attempt.report(30., false).await.unwrap());
    assert!(attempt.report(45., false).await.unwrap());
    assert_eq!(left_at(&client, film).await, Some(45.));
    assert!(attempt.stop(60.).await.unwrap());
    let all = client.progress().await.unwrap();
    let kept = all.iter().find(|p| p.media_item_id == film.id).unwrap();
    assert_eq!((kept.position_seconds, kept.completed), (60., false));
    assert!(near(kept.duration_seconds, f64::from(LENGTH)));

    let film = &server.films["Winter Signal"];
    let item = |position_ms, ago: &str| {
        let done = Command::new("date").args(["-u", "-d", ago, "+%Y-%m-%dT%H:%M:%SZ"]).output().unwrap();
        let updated_at = String::from_utf8(done.stdout).unwrap().trim().to_owned();
        let duration_ms = i64::from(LENGTH) * 1000;
        ProgressSyncItem { media_item_id: film.id.clone(), position_ms, duration_ms, updated_at }
    };
    // Times are told to the second: what has to win is made clearly the later one.
    assert_eq!(client.catch_up(&[item(72_000, "10 minutes ago")]).await.unwrap(), [true]);
    assert_eq!(left_at(&client, film).await, Some(72.));
    // What is older than what the server knows changes nothing, and is not to be sent again.
    assert_eq!(client.catch_up(&[item(20_000, "1 hour ago")]).await.unwrap(), [true]);
    assert_eq!(left_at(&client, film).await, Some(72.));
    // Neither is a title the server does not have.
    let gone = ProgressSyncItem { media_item_id: "no-such-title".into(), ..item(30_000, "now") };
    assert_eq!(client.catch_up(&[gone, item(80_000, "now")]).await.unwrap(), [true, true]);
    assert_eq!(left_at(&client, film).await, Some(80.));
}

#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn a_rewatch_comes_back_completed_with_its_position() {
    let server = server().await;
    let client = server.client(&server.owner);
    let film = &server.films["Marble Tide"];
    let entry = async || {
        let all = client.progress().await.unwrap();
        all.into_iter().find(|p| p.media_item_id == film.id).map(|p| (p.completed, p.position_seconds))
    };
    let mut first = start(&client, film, 0.).await;
    first.report(60., false).await.unwrap();
    assert!(first.stop(118.).await.unwrap());
    let watched = entry().await;
    println!("after watching to the end: {watched:?}");
    assert!(watched.is_some_and(|(completed, _)| completed), "{watched:?}");

    let mut again = start(&client, film, 0.).await;
    again.report(40., false).await.unwrap();
    assert!(again.stop(50.).await.unwrap());
    assert_eq!(entry().await, Some((true, 50.)));
}

#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn the_same_start_asked_twice_is_one_session() {
    let server = server().await;
    let client = server.client(&server.owner);
    let asked = wanted(&server.films["Paper Lantern"], 0.);
    let first = ready(Attempt::start(&client, machine(), &asked).await.unwrap());
    let second = ready(Attempt::start(&client, machine(), &asked).await.unwrap());
    let session = first.plan.session_id.clone().unwrap();
    assert_eq!(second.plan.session_id.as_deref(), Some(session.as_str()));
    assert_eq!(second.plan.plan_id, first.plan.plan_id);
    assert!(server.listed(&session).await);
    assert_eq!(server.open_sessions().await.iter().filter(|s| **s == session).count(), 1);
    first.stop(0.).await.unwrap();
}

#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn a_stopped_session_no_longer_exists() {
    let server = server().await;
    let client = server.client(&server.owner);
    let film = &server.films["Quiet Orchard"];
    let mut attempt = start(&client, film, 0.).await;
    attempt.report(20., false).await.unwrap();
    let session = attempt.plan.session_id.clone().unwrap();
    let url = attempt.stream().unwrap();
    assert!(server.listed(&session).await, "a running session is not listed, so its absence would prove nothing");
    assert!(attempt.stop(25.).await.unwrap());

    assert!(!server.open_sessions().await.contains(&session));
    let installation = client.playback_capabilities().await.unwrap().installation_id.unwrap();
    let body = json!({ "installation_id": installation, "sequence": 9, "position": 40., "is_paused": false });
    let path = format!("/api/v2/playback/{session}/progress");
    let (status, answer) = server.admin(Method::POST, &path, Some(body)).await;
    println!("a report after the stop: {status} {}", answer["type"]);
    assert!(matches!(status, 404 | 410), "{status} {answer}");
    assert_eq!(left_at(&client, film).await, Some(25.));
    let status = reqwest::Client::new().get(&url).header(RANGE, "bytes=0-99").send().await.unwrap().status();
    println!("the stream after the stop: {status}");
    assert!(status.is_client_error(), "{status}");

    // Ended by the server, not by us: what is sent afterwards is dropped, and the client says so.
    let mut ended = start(&client, film, 25.).await;
    let session = ended.plan.session_id.clone().unwrap();
    let path = format!("/api/v2/admin/sessions/{session}/terminate");
    let (status, answer) = server.admin(Method::POST, &path, Some(json!({}))).await;
    assert_eq!(status, 200, "terminate: {answer}");
    let report = ended.report(90., false).await;
    println!("a report after the server ended it: {report:?}");
    assert!(matches!(report, Ok(false) | Err(silo::Error::Refused { status: 404 | 410, .. })), "{report:?}");
    assert!(!ended.stop(90.).await.unwrap(), "the client believes the server took a position it dropped");
    assert_eq!(left_at(&client, film).await, Some(25.));
}

/// What a profile could see of having watched something.
async fn traces(server: &Server, profile: &str, film: &Film) -> (Vec<f64>, usize, Vec<String>, Value) {
    let client = server.client(profile);
    let progress = client.progress().await.unwrap().iter().map(|p| p.position_seconds).collect();
    let history = server.read(profile, "/api/v2/history?limit=50").await["items"].as_array().unwrap().len();
    let home = client.home().await.unwrap();
    let going_on = home
        .iter()
        .filter(|s| matches!(s.section_type.as_str(), "continue_watching" | "next_up"))
        .flat_map(|s| s.items.iter().map(|i| i.content_id.clone()))
        .collect();
    let state = client.item(&film.id).await.unwrap()["user_state"].clone();
    (progress, history, going_on, state)
}

#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn a_silent_preview_leaves_no_trace_for_the_viewer() {
    let server = server().await;
    let profile = server.new_profile("Preview", None).await;
    let client = server.client(&profile);
    let film = &server.films["Tin Compass"];
    let before = traces(server, &profile, film).await;
    assert_eq!((&before.0, before.1, &before.2), (&Vec::new(), 0, &Vec::new()));

    // In the middle of the film: the case where a server has a position to keep.
    let attempt = ready(Attempt::preview(&client, machine(), &wanted(film, 30.)).await.unwrap());
    assert!(attempt.is_original(), "{}", attempt.plan.delivery);
    let session = attempt.plan.session_id.clone().unwrap();
    assert_eq!(second_shown(&attempt.stream().unwrap(), 30.5), 30);
    assert!(server.listed(&session).await, "a preview counts as a running session while it is open");
    attempt.discard().await.unwrap();

    // Some of what a stop sets off is written after its answer.
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(!server.open_sessions().await.contains(&session));
    assert_eq!(traces(server, &profile, film).await, before);

    // The one thing left: a line in the administrator's playback log, with no time watched.
    let path = format!("/api/v2/admin/playback-history?profile_id={profile}&limit=50");
    let (status, log) = server.admin(Method::GET, &path, None).await;
    assert_eq!(status, 200, "{log}");
    let entries = log["items"].as_array().unwrap();
    println!("administrator log after a preview: {}", log["items"]);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["session_id"], session.as_str());
    let year = &entries[0]["started_at"].as_str().unwrap()[..4];
    let recap = server.read(&profile, &format!("/api/v2/history/wrapped?year={year}")).await;
    println!("yearly recap after a preview: {recap}");
    assert_eq!(recap["watch_seconds"].as_f64(), Some(0.));

    // Even a position sent by mistake is not kept.
    let mut attempt = ready(Attempt::preview(&client, machine(), &wanted(film, 30.)).await.unwrap());
    attempt.report(60., false).await.unwrap();
    attempt.stop(70.).await.unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(traces(server, &profile, film).await, before);
}

/// The control for the test above: it shows that the traces are looked for where they would be.
#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn without_client_persistence_a_silent_session_leaves_its_start_position() {
    let server = server().await;
    let profile = server.new_profile("Control", None).await;
    let client = server.client(&profile);
    let film = &server.films["Salt Meridian"];
    let attempt = start(&client, film, 30.).await;
    // Nothing is reported.
    attempt.discard().await.unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    let (progress, history, going_on, state) = traces(server, &profile, film).await;
    println!("progress {progress:?}, history {history}, going on {going_on:?}, state {state}");
    assert_eq!(progress, [30.]);
    assert_eq!(history, 1);
    assert_eq!(going_on, std::slice::from_ref(&film.id));
}

#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn signing_in_from_the_browser_and_staying_signed_in() {
    let server = server().await;
    let client = Client::new(server.base.clone(), None, None, || {}).unwrap();
    let waiting = client.start_sign_in("Bunker CI").await.unwrap();
    assert_eq!(waiting.shown.len(), 9, "{}", waiting.shown);
    assert!(waiting.page.starts_with("http"), "{}", waiting.page.split('?').next().unwrap_or_default());
    assert!(matches!(client.poll_sign_in(&waiting).await.unwrap(), Poll::Pending(_)));
    let body = json!({ "code": waiting.shown.replace(' ', "-") });
    let (status, answer) = server.admin(Method::POST, "/api/v2/auth/device/approve", Some(body)).await;
    assert_eq!(status, 200, "approve: {answer}");
    tokio::time::sleep(waiting.interval).await;
    assert_eq!(client.poll_sign_in(&waiting).await.unwrap(), Poll::SignedIn);
    client.profiles().await.unwrap();

    let dropped = client.start_sign_in("Bunker CI").await.unwrap();
    client.cancel_sign_in(&dropped).await.unwrap();
    tokio::time::sleep(dropped.interval).await;
    let answer = client.poll_sign_in(&dropped).await.unwrap();
    assert!(matches!(answer, Poll::Over(_)), "{answer:?}");

    // A refused access token is renewed once, and both tokens change.
    let old = client.tokens().unwrap();
    let stale = Tokens { access: "stale".into(), refresh: old.refresh.clone() };
    let kept = Client::new(server.base.clone(), Some(stale), None, || {}).unwrap();
    kept.profiles().await.unwrap();
    assert!(kept.tokens().unwrap().refresh != old.refresh);
    kept.sign_out().await;
    assert!(!kept.signed_in());
}

#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn a_pin_locks_a_profile() {
    let server = server().await;
    let profile = server.new_profile("Locked", Some("1234")).await;
    let client = server.client(&profile);
    let locked = client.progress().await.unwrap_err();
    assert!(matches!(locked, silo::Error::Locked), "{locked}");
    assert!(client.profiles().await.unwrap().iter().any(|p| p.id == profile && p.has_pin));
    assert!(client.unlock(&profile, "9999").await.unwrap().is_none());
    let proof = client.unlock(&profile, "1234").await.unwrap();
    client.acting_as(proof).progress().await.unwrap();
}

#[tokio::test]
#[ignore = "needs a real Silo server"]
async fn everything_else_the_app_reads_is_readable() {
    let server = server().await;
    let client = server.client(&server.owner);
    let film = &server.films["Copper Vane"];

    let (tell, mut changes) = tokio::sync::mpsc::unbounded_channel();
    let listening = tokio::spawn(silo::listen(client.clone(), move |change| tell.send(change).is_ok()));
    let mut next = async |wanted: fn(&Change) -> bool| {
        let found = async {
            loop {
                let change = changes.recv().await.unwrap();
                if wanted(&change) {
                    return change;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(20), found).await.expect("no such event")
    };
    next(|c| *c == Change::Connected).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    client.set_favorite(&film.id, true).await.unwrap();
    let Change::Mark(mark) = next(|c| matches!(c, Change::Mark(_))).await else { unreachable!() };
    assert_eq!((mark.content_id.as_str(), mark.is_favorite), (film.id.as_str(), Some(true)));
    listening.abort();

    client.set_watchlist(&film.id, true).await.unwrap();
    assert!(client.watchlist().await.unwrap().iter().any(|c| c.content_id == film.id));
    assert!(client.favorites().await.unwrap().iter().any(|c| c.content_id == film.id));
    client.set_watchlist(&film.id, false).await.unwrap();
    client.set_favorite(&film.id, false).await.unwrap();
    client.set_watched(&film.id, true).await.unwrap();
    client.set_watched(&film.id, false).await.unwrap();

    let home = client.home().await.unwrap();
    println!("home sections: {:?}", home.iter().map(|s| (&s.section_type, s.items.len())).collect::<Vec<_>>());

    let series = &client.catalog("series", None).await.unwrap().items[0];
    let seasons = client.seasons(&series.content_id).await.unwrap();
    assert_eq!((seasons[0].season_number, seasons[0].episode_count), (1, 2));
    let episodes = client.episodes(&seasons[0].content_id).await.unwrap();
    assert_eq!(episodes.iter().map(|e| e.episode_number).collect::<Vec<_>>(), [1, 2]);
    let whole = client.episodes(&series.content_id).await.unwrap_err();
    assert!(matches!(whole, silo::Error::Refused { status: 404, .. }), "{whole}");
    serde_json::from_value::<ItemDetail>(client.item(&series.content_id).await.unwrap()).unwrap();
    client.watch(&episodes[0].content_id).await.unwrap();

    // The subtitles of an episode are found again in the next one by what describes them.
    let signature = SubtitleSignatureUpdate {
        source: "embedded".into(),
        language: Some("eng".into()),
        codec: Some("subrip".into()),
        label: Some("English (SDH)".into()),
        forced: false,
        hearing_impaired: true,
    };
    let wanted = SubtitlePreferenceUpdate {
        subtitle_track_index: 1,
        subtitle_language: Some("eng".into()),
        subtitle_mode: Some("always".into()),
        track_signature: Some(signature),
    };
    client.prefer_subtitle(&series.content_id, &wanted).await.unwrap();
    let kept = client.watch(&episodes[1].content_id).await.unwrap().effective_subtitle_track_signature.unwrap();
    assert_eq!((kept.label.as_deref(), kept.forced, kept.hearing_impaired), (Some("English (SDH)"), false, true));

    let detail: ItemDetail = serde_json::from_value(client.item(&film.id).await.unwrap()).unwrap();
    let actor = detail.cast.iter().find(|c| c.name == "Ada Quill").unwrap();
    let theirs = client.titles_of(actor.person_id.as_deref().unwrap()).await.unwrap();
    assert!(theirs.iter().any(|c| c.content_id == film.id));

    // This server makes no previews: its storage cannot hold them. What it asks of the question still shows.
    assert!(client.trickplay(&film.id).await.unwrap().is_none());
    let path = format!("/api/v2/watch/{}/trickplay", film.id);
    let (without, _) = server.admin(Method::GET, &path, None).await;
    let (with, answer) = server.admin(Method::GET, &format!("{path}?file_id={}", film.file), None).await;
    println!("trickplay: {without} without a file, {with} with one {}", answer["type"]);
    assert_eq!(without, 422);
    assert_ne!(with, 422);
    // Requests are off until an administrator sets them up: a refusal of its own, not an empty list.
    let requests = client.my_requests().await.unwrap_err();
    assert_eq!(requests.kind(), "capability_disabled", "{requests}");
    client.calendar("2026-01-01", "2026-01-28", Some("Europe/Paris")).await.unwrap();
    client.history(None).await.unwrap();
}
