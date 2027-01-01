//! dma-buf frame producer smoke test: needs a DRM render node with EGL/GBM, skips otherwise.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use player::dmabuf::{Frame, FrameProducer, MODIFIER_LINEAR, Studio};
use player::{Backend, LoadRequest, Player, PlayerConfig};

fn wait_frame(producer: &FrameProducer, mut accept: impl FnMut(&Frame) -> bool) -> Frame {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(frame) = producer.latest()
            && accept(&frame)
        {
            return frame;
        }
        assert!(Instant::now() < deadline, "timed out waiting for a frame");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn produces_frames_and_resizes() {
    let cfg = PlayerConfig {
        extra_options: vec![("ao".into(), "null".into())],
        allow_generated_sources: true,
        ..PlayerConfig::default()
    };
    let (player, _events) = Player::new(cfg, Backend::Embedded).unwrap();
    let producer = match FrameProducer::builder(&player).size(320, 240).build() {
        Ok(p) => p,
        Err(err) => {
            eprintln!("skipped: {err}");
            return;
        }
    };
    player
        .load(&LoadRequest { url: "av://lavfi:testsrc2=size=640x360:rate=30".into(), ..LoadRequest::default() })
        .unwrap();

    let first = wait_frame(&producer, |f| f.sequence() > 2);
    assert_eq!((first.width(), first.height()), (320, 240));
    assert!(first.stride() >= 320 * 4);
    assert_eq!(first.fourcc(), u32::from_le_bytes(*b"AB24"));

    producer.set_size(200, 100);
    let resized = wait_frame(&producer, |f| f.width() == 200);
    assert_eq!(resized.height(), 100);
    assert!(resized.sequence() > first.sequence());
}

#[test]
fn a_held_frame_is_never_written_again() {
    let cfg = PlayerConfig {
        extra_options: vec![("ao".into(), "null".into())],
        allow_generated_sources: true,
        ..PlayerConfig::default()
    };
    let (player, _events) = Player::new(cfg, Backend::Embedded).unwrap();
    let Ok(producer) = FrameProducer::builder(&player).size(64, 64).build() else {
        eprintln!("skipped");
        return;
    };
    player
        .load(&LoadRequest { url: "av://lavfi:testsrc2=size=64x64:rate=60".into(), ..LoadRequest::default() })
        .unwrap();
    let held = wait_frame(&producer, |f| f.sequence() > 2);
    let buffer = |f: &Frame| std::os::fd::AsRawFd::as_raw_fd(f.fd());
    let mut last = held.sequence();
    for _ in 0..20 {
        let next = wait_frame(&producer, |f| f.sequence() > last);
        assert_ne!(buffer(&next), buffer(&held), "frame {} took the buffer of a held one", next.sequence());
        last = next.sequence();
    }
}

#[test]
fn players_side_by_side_share_a_studio() {
    let studio = match Studio::new(None, vec![MODIFIER_LINEAR]) {
        Ok(studio) => studio,
        Err(err) => {
            eprintln!("skipped: {err}");
            return;
        }
    };
    let start = || {
        let option = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        let cfg = PlayerConfig {
            extra_options: vec![option("ao", "null"), option("video-timing-offset", "0")],
            allow_generated_sources: true,
            ..PlayerConfig::default()
        };
        let (player, _events) = Player::new(cfg, Backend::Embedded).unwrap();
        let producer = FrameProducer::builder(&player).size(320, 180).studio(studio.clone()).build().unwrap();
        player
            .load(&LoadRequest { url: "av://lavfi:testsrc2=size=640x360:rate=50".into(), ..LoadRequest::default() })
            .unwrap();
        (producer, player)
    };
    let mut all: Vec<_> = (0..4).map(|_| start()).collect();
    for (producer, _) in &all {
        wait_frame(producer, |f| f.sequence() > 2);
    }
    // One leaves and another comes: the others go on.
    drop(all.remove(1));
    all.push(start());
    let since = Instant::now();
    let before: Vec<_> = all.iter().map(|(p, _)| p.latest().map_or(0, |f| f.sequence())).collect();
    std::thread::sleep(Duration::from_secs(1));
    for ((producer, _), before) in all.iter().zip(before) {
        let drawn = wait_frame(producer, |f| f.sequence() > before).sequence() - before;
        eprintln!("{drawn} frames in {:?}", since.elapsed());
    }
}
