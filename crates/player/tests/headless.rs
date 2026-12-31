//! Headless playback tests: vo=null / ao=null on a generated clip.

use flume::Receiver;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use player::{Backend, Beside, EndReason, LoadRequest, Player, PlayerConfig, PlayerEvent, SeekTo, TrackKind};

/// Generate a 3 s 320x240 clip with audio, once per test run directory.
fn clip(dir: &Path) -> Option<PathBuf> {
    let out = dir.join("clip.mkv");
    let ok = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=d=3:s=320x240:r=25"])
        .args(["-f", "lavfi", "-i", "sine=d=3", "-c:v", "mpeg4", "-c:a", "mp2"])
        .arg(&out)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let ok = ok
        || Command::new("mpv")
            .args(["--no-config", "--really-quiet", "av://lavfi:testsrc=d=3:s=320x240:r=25"])
            .arg(format!("--o={}", out.display()))
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
    ok.then_some(out)
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("player-test-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

/// Collect events until `done` accepts one (inclusive) or the timeout expires.
fn collect(rx: &Receiver<PlayerEvent>, done: impl Fn(&PlayerEvent) -> bool) -> Vec<PlayerEvent> {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut seen = Vec::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(ev) => {
                let stop = done(&ev);
                seen.push(ev);
                if stop {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    seen
}

fn fast_config() -> PlayerConfig {
    PlayerConfig {
        extra_options: vec![("untimed".into(), "yes".into())],
        allow_generated_sources: true,
        ..PlayerConfig::default()
    }
}

#[test]
fn plays_to_eof_with_events() {
    let dir = temp_dir("eof");
    let Some(file) = clip(&dir) else {
        eprintln!("skipped: neither ffmpeg nor mpv could generate a clip");
        return;
    };
    let (player, rx) = Player::new(fast_config(), Backend::Headless).expect("player");
    player.load(&LoadRequest::new(file.to_string_lossy())).expect("load");
    let events = collect(&rx, |e| matches!(e, PlayerEvent::Ended(_) | PlayerEvent::Failed(_)));

    assert!(events.contains(&PlayerEvent::Loaded), "{events:?}");
    assert!(events.iter().any(|e| matches!(e, PlayerEvent::Duration(d) if (*d - 3.0).abs() < 0.2)), "{events:?}");
    assert!(events.iter().any(|e| matches!(e, PlayerEvent::Position(_))));
    assert!(
        events.iter().any(|e| matches!(e, PlayerEvent::Tracks(t)
            if t.iter().any(|t| t.kind == TrackKind::Video && t.selected))),
        "{events:?}"
    );
    assert_eq!(events.last(), Some(&PlayerEvent::Ended(EndReason::Eof)));
    let params = events.iter().find_map(|e| match e {
        PlayerEvent::VideoParams(p) => Some(p),
        _ => None,
    });
    if let Some(p) = params {
        assert!(!p.hdr.is_hdr(), "{p:?}");
    }
}

#[test]
fn start_offset_seek_and_state() {
    let dir = temp_dir("seek");
    let Some(file) = clip(&dir) else {
        return;
    };
    let (player, rx) = Player::new(PlayerConfig::default(), Backend::Headless).expect("player");
    let mut req = LoadRequest::new(file.to_string_lossy());
    req.start = Some(1.5);
    req.paused = true;
    player.load(&req).expect("load");
    let events = collect(&rx, |e| matches!(e, PlayerEvent::Restarted));
    let first = events.iter().find_map(|e| match e {
        PlayerEvent::Position(p) => Some(*p),
        _ => None,
    });
    assert!(first.is_some_and(|p| p >= 1.4), "{events:?}");
    assert!(player.is_paused().expect("pause state"));

    player.seek(SeekTo::Absolute(0.5)).expect("seek");
    collect(&rx, |e| matches!(e, PlayerEvent::Restarted));
    assert!(player.position().is_some_and(|p| (p - 0.5).abs() < 0.2));

    let image = dir.join("image.png");
    player.camera().keep(&image).expect("image");
    assert!(std::fs::read(&image).expect("file").starts_with(b"\x89PNG"));

    player.set_volume(42.0).expect("volume");
    player.set_speed(2.0).expect("speed");
    let events = collect(&rx, |e| matches!(e, PlayerEvent::Speed(s) if (*s - 2.0).abs() < 1e-9));
    assert!(events.contains(&PlayerEvent::Volume(42.0)), "{events:?}");
    assert!(player.set_volume(500.0).is_err());
    assert!(player.set_speed(0.0).is_err());
    player.select_subtitle(None).expect("sid no");
    assert!(player.tracks().expect("tracks").iter().any(|t| t.kind == TrackKind::Video));
    assert!(player.chapters().expect("chapters").is_empty());
    player.stop().expect("stop");
}

#[test]
fn external_subtitle_is_added_and_selected() {
    let dir = temp_dir("switch");
    let Some(file) = clip(&dir) else {
        return;
    };
    let srt = dir.join("sub.srt");
    std::fs::write(&srt, "1\n00:00:00,000 --> 00:00:02,000\nhello\n").expect("write srt");
    let (player, rx) = Player::new(PlayerConfig::default(), Backend::Headless).expect("player");
    let mut req = LoadRequest::new(file.to_string_lossy());
    req.paused = true;
    req.start = Some(1.0);
    player.load(&req).expect("load");
    collect(&rx, |e| matches!(e, PlayerEvent::Restarted));
    player.add_subtitle(&srt.to_string_lossy(), Some("Test"), Some("eng")).expect("sub-add");
    let sub =
        player.tracks().expect("tracks").into_iter().find(|t| t.kind == TrackKind::Subtitle).expect("subtitle track");
    assert!(sub.external && sub.selected);
    player.set_volume(30.0).expect("volume");
}

#[test]
fn the_subtitles_next_to_a_film_come_with_it() {
    let dir = temp_dir("beside");
    let Some(file) = clip(&dir) else {
        return;
    };
    for name in ["clip.fr.srt", "clip 2.srt", "clip.1.fre.forced.srt", "other.srt"] {
        std::fs::write(dir.join(name), "1\n00:00:00,000 --> 00:00:02,000\nhello\n").expect("write srt");
    }
    let (player, rx) = Player::new(PlayerConfig::default(), Backend::Headless).expect("player");
    for (beside, count) in [(Beside::Nothing, 0), (Beside::Named, 1), (Beside::Folder, 3)] {
        let req = LoadRequest { paused: true, beside, ..LoadRequest::new(file.to_string_lossy()) };
        player.load(&req).expect("load");
        collect(&rx, |e| matches!(e, PlayerEvent::Restarted));
        let tracks = player.tracks().expect("tracks");
        let found: Vec<_> = tracks.iter().filter(|t| t.kind == TrackKind::Subtitle && t.external).collect();
        assert_eq!(found.len(), count, "{beside:?}: {found:?}");
    }
}

/// Subtitle paths and file names hold commas, spaces, `%`, `;`, `:` and `=`: every one must
/// survive `sub-add`.
#[test]
fn external_subtitle_with_awkward_name_survives_sub_add() {
    let dir = temp_dir("awkward");
    let Some(file) = clip(&dir) else {
        return;
    };
    let srt = dir.join("a, b;c%5%d e=f:g.srt");
    std::fs::write(&srt, "1\n00:00:00,000 --> 00:00:02,000\nhello\n").expect("write srt");
    let url = format!("file://{}", srt.to_string_lossy().replace('%', "%25").replace(' ', "%20"));
    let (player, rx) = Player::new(PlayerConfig::default(), Backend::Headless).expect("player");
    let mut req = LoadRequest::new(file.to_string_lossy());
    req.paused = true;
    player.load(&req).expect("load");
    collect(&rx, |e| matches!(e, PlayerEvent::Restarted));
    player.add_subtitle(&url, Some("Fr, \"forced\"; 100%"), Some("fra")).expect("sub-add");
    let external = |p: &Player| {
        p.tracks()
            .expect("tracks")
            .into_iter()
            .filter(|t| t.kind == TrackKind::Subtitle && t.external)
            .collect::<Vec<_>>()
    };
    let subs = external(&player);
    assert_eq!(subs.len(), 1, "sub-add lost the file: {subs:?}");
    assert_eq!(subs[0].title.as_deref(), Some("Fr, \"forced\"; 100%"));
}

#[test]
fn bad_url_reports_error_not_panic() {
    let (player, rx) = Player::new(PlayerConfig::default(), Backend::Headless).expect("player");
    player.load(&LoadRequest::new("/nonexistent/definitely-missing.mkv")).expect("load command itself succeeds");
    let events = collect(&rx, |e| matches!(e, PlayerEvent::Failed(_)));
    assert!(events.iter().any(|e| matches!(e, PlayerEvent::Failed(_))), "{events:?}");
    assert!(player.load(&LoadRequest::new("")).is_err());
}

#[test]
fn allowlisted_options_apply_clamp_and_refuse() {
    let (player, _rx) = Player::new(PlayerConfig::default(), Backend::Headless).expect("player");
    assert_eq!(player.set_option("sub-delay", "0.35").expect("option applied"), "0.35");
    assert_eq!(player.option("sub-delay").and_then(|v| v.parse::<f64>().ok()), Some(0.35));
    assert_eq!(player.set_option("audio-delay", "-99").expect("option applied"), "-60");
    assert_eq!(player.set_option("sub-ass-override", "force").expect("option applied"), "force");
    assert_eq!(player.set_option("sub-color", "#ffee00").expect("option applied"), "#FFEE00");
    assert_eq!(player.set_option("volume-max", "200").expect("option applied"), "200");
    player.set_volume(180.0).expect("volume above the old 130 limit");
    assert!(player.set_volume(201.0).is_err());
    player.set_speed(0.05).expect("clamped to 0.25");
    assert!((player.property("speed").and_then(|v| v.parse::<f64>().ok()).expect("speed") - 0.25).abs() < 1e-6);
    assert!(player.set_option("input-ipc-server", "/tmp/x").is_err());
    assert!(player.set_option("sub-delay", "soon").is_err());
    player.set_audio_filters(true, 40).expect("filters");
    player.set_audio_filters(false, 0).expect("filters off");
    player.set_deinterlace("video").expect("deinterlace");
    player.set_deinterlace("off").expect("deinterlace off");
    assert!(player.set_deinterlace("sideways").is_err());
    // Stats of an idle core: no panic, nothing decoded yet.
    assert!(player.stats().video_codec.is_none());
}

#[test]
fn an_output_that_is_gone_becomes_the_one_of_the_desktop() {
    let (player, _rx) = Player::new(PlayerConfig::default(), Backend::Headless).expect("player");
    let outputs = player.outputs();
    assert_eq!(outputs.list().expect("outputs")[0].name, "auto");
    outputs.choose("pulse/unplugged").expect("chosen");
    assert_eq!(player.property("audio-device").as_deref(), Some("auto"));
}

#[test]
fn stats_describe_a_playing_clip() {
    let dir = temp_dir("stats");
    let Some(file) = clip(&dir) else {
        return;
    };
    let (player, rx) = Player::new(PlayerConfig::default(), Backend::Headless).expect("player");
    let mut req = LoadRequest::new(file.to_string_lossy());
    req.paused = true;
    player.load(&req).expect("load");
    collect(&rx, |e| matches!(e, PlayerEvent::Restarted));
    let st = player.stats();
    assert_eq!(st.video_codec.as_deref().map(|c| c.contains("MPEG-4")), Some(true), "{st:?}");
    assert_eq!((st.width, st.height), (Some(320), Some(240)));
    assert!(st.container_fps.is_some_and(|f| (f - 25.0).abs() < 0.5), "{st:?}");
}
