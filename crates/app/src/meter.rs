//! `BUNKER_METER=1`: prints how long frames take on the CPU, from the first element built to the last one painted,
//! and how long the user waits for the few things that should feel immediate.

use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{AnyElement, canvas, div};

/// Frames in one line of the report.
const BATCH: usize = 120;

/// When the program started.
pub static START: OnceLock<Instant> = OnceLock::new();

/// Building the elements, laying them out, painting them.
type Parts = [Duration; 3];

static FRAMES: Mutex<Vec<Parts>> = Mutex::new(Vec::new());

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("BUNKER_METER").is_some())
}

/// How long something took, or how long the user waited for it.
pub fn took(what: &str, since: Instant) {
    if on() {
        println!("{what}: {:.1} ms", since.elapsed().as_secs_f32() * 1000.);
    }
}

/// Time from one image to the next while something moves, which is what the eye sees.
#[derive(Default)]
struct Rhythm {
    last: Option<Instant>,
    gaps: Vec<f32>,
    late: usize,
    /// Of the last frame, without what the renderer does.
    work: f32,
}

static RHYTHM: Mutex<Rhythm> = Mutex::new(Rhythm { last: None, gaps: Vec::new(), late: 0, work: 0. });

/// At the start of a frame. `moves`: another one was asked for by a motion.
fn beat(started: Instant, moves: bool) {
    let mut r = RHYTHM.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(last) = r.last {
        let gap = (started - last).as_secs_f32() * 1000.;
        let mut sorted = r.gaps.clone();
        sorted.sort_by(f32::total_cmp);
        let usual = sorted.get(sorted.len() / 2).copied().unwrap_or(gap);
        if sorted.len() > 8 && gap > usual * 1.6 {
            r.late += 1;
            println!(
                "late: {gap:.1} ms instead of {usual:.1}, at {:.2} s, after {:.1} ms of work",
                START.get_or_init(Instant::now).elapsed().as_secs_f32(),
                r.work
            );
        }
        r.gaps.push(gap);
    }
    r.last = moves.then_some(started);
    if r.gaps.len() >= BATCH * 2 || !moves && r.gaps.len() > 30 {
        r.gaps.sort_by(f32::total_cmp);
        let at = |p: f32| r.gaps[((r.gaps.len() - 1) as f32 * p) as usize];
        println!(
            "rhythm: {} images, p50 {:.1} ms, p95 {:.1}, max {:.1}, {} late",
            r.gaps.len(),
            at(0.5),
            at(0.95),
            at(1.),
            r.late
        );
        (r.gaps, r.late) = (Vec::new(), 0);
    }
}

/// To be painted last. `filled`: the library is on screen. `moves`: a motion asked for the next image.
pub fn probe(started: Instant, filled: bool, moves: bool) -> Option<AnyElement> {
    static FILLED: OnceLock<()> = OnceLock::new();
    on().then(|| {
        beat(started, moves);
        if filled && FILLED.set(()).is_ok() {
            took("launch", *START.get_or_init(Instant::now));
        }
        let built = Instant::now();
        div()
            .absolute()
            .size_0()
            .child(canvas(
                |_, _, _| Instant::now(),
                move |_, placed, _, _| record([built - started, placed - built, placed.elapsed()]),
            ))
            .into_any_element()
    })
}

fn record(parts: Parts) {
    RHYTHM.lock().unwrap_or_else(std::sync::PoisonError::into_inner).work =
        parts.iter().sum::<Duration>().as_secs_f32() * 1000.;
    let mut frames = FRAMES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    frames.push(parts);
    if frames.len() == BATCH {
        let ms = |d: Duration| d.as_secs_f32() * 1000.;
        frames.sort_by_key(|parts| parts.iter().sum::<Duration>());
        let line = |name: &str, p: f32| {
            let [build, place, paint] = frames[((BATCH - 1) as f32 * p) as usize].map(ms);
            format!("{name} {:.2} ms ({build:.2} + {place:.2} + {paint:.2})", build + place + paint)
        };
        println!("frames: {}, {}, {}", line("p50", 0.5), line("p99", 0.99), line("max", 1.));
        frames.clear();
    }
}
