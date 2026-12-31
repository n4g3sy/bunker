//! Motion of controls that belongs to no screen: a thumb that slides, a tile that lifts. Screens never use this: their
//! motion comes from the state, through `layout()`.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui::{App, ElementId, Global, SharedString, Window};

use crate::spring::{Spring, Tune};

/// The time of the frame being built. The clock says when the work on a frame starts, which varies by a few
/// milliseconds; the screen shows frames at a steady pace. Motion that follows the clock shakes.
#[derive(Default)]
struct Pace {
    real: Option<Instant>,
    shown: Option<Instant>,
    /// The last intervals, in seconds, and how many were ever seen.
    recent: [f32; 9],
    count: usize,
    /// The usual interval. It is kept while nothing moves: the first images of a motion are the ones it matters most for.
    pace: f32,
}
impl Global for Pace {}

/// Share of the gap between the pace and the clock that each frame closes.
const CATCH_UP: f32 = 0.08;
/// After a longer pause the pace starts again.
const PAUSE: f32 = 0.1;

impl Pace {
    fn frame(&mut self, now: Instant) -> Instant {
        let (Some(real), Some(shown)) = (self.real.replace(now), self.shown) else {
            self.shown = Some(now);
            return now;
        };
        let since = now.saturating_duration_since(real).as_secs_f32();
        if since > PAUSE {
            self.shown = Some(now);
            return now;
        }
        // Much less than the usual interval is no missed frame: the film that gave its pace has stopped.
        if self.pace > 0. && since < self.pace * 0.6 {
            (self.pace, self.count) = (since.max(0.001), 0);
        }
        self.recent[self.count % self.recent.len()] = since;
        self.count += 1;
        if self.count.is_multiple_of(self.recent.len()) {
            let mut sorted = self.recent;
            sorted.sort_by(f32::total_cmp);
            let usual = sorted[sorted.len() / 2].max(0.001);
            // The first time, or on a screen of another frequency.
            if (usual / self.pace.max(0.0001) - 1.).abs() > 0.25 {
                self.pace = usual;
            }
        }
        let next = if self.pace == 0. {
            now
        } else {
            // More than one when frames were missed.
            let frames = (since / self.pace).round().max(1.);
            self.pace += (since / frames - self.pace) * 0.04;
            let step = self.pace * frames;
            let next = shown + Duration::from_secs_f32(step);
            let gap =
                now.saturating_duration_since(next).as_secs_f32() - next.saturating_duration_since(now).as_secs_f32();
            shown + Duration::from_secs_f32((step + gap * CATCH_UP).max(0.))
        };
        // Never back in time.
        let next = next.max(shown);
        self.shown = Some(next);
        next
    }
}

thread_local! {
    /// The same time, for what is asked without the app at hand. Only the UI thread has one.
    static FRAME: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Whether no frame was drawn for a while.
pub fn at_rest(cx: &App) -> bool {
    cx.try_global::<Pace>().and_then(|pace| pace.real).is_none_or(|real| real.elapsed().as_secs_f32() > PAUSE)
}

/// To be called once, at the start of each frame.
pub fn start_frame(cx: &mut App) {
    let now = Instant::now();
    let shown = cx.default_global::<Pace>().frame(now);
    FRAME.set(Some(shown));
}

/// How long ago `start` was, for the frame being built.
pub fn since(start: Instant) -> Duration {
    FRAME.get().unwrap_or_else(Instant::now).saturating_duration_since(start)
}

/// The time that motion follows.
pub fn now(cx: &App) -> Instant {
    cx.try_global::<Pace>().and_then(|pace| pace.shown).unwrap_or_else(Instant::now)
}

struct Moving {
    spring: Spring,
    last: Option<Instant>,
}

/// A spring that lives as long as the element `id` is drawn. It starts at rest on its first goal.
pub fn use_spring(id: impl Into<ElementId>, goal: f32, tune: Tune, window: &mut Window, cx: &mut App) -> f32 {
    use_spring_from(id, goal, goal, tune, window, cx)
}

/// The same, for something that was not drawn before: it starts at `from`.
pub fn use_spring_from(
    id: impl Into<ElementId>,
    from: f32,
    goal: f32,
    tune: Tune,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let reduced = cx.reduce_motion();
    // Pixels and ratios share this one: 0.01 is invisible for both at the sizes in use.
    let state = window.use_keyed_state(id, cx, |_, _| Moving { spring: Spring::new(from, tune, 0.01), last: None });
    let now = now(cx);
    let (value, moving) = state.update(cx, |state, _| {
        let dt = state.last.map_or(0., |last| (now - last).as_secs_f32()).min(MAX_STEP);
        state.spring.goal = goal;
        state.spring.tune = tune;
        let moving = state.spring.step(dt, reduced);
        state.last = moving.then_some(now);
        (state.spring.get(), moving)
    });
    if moving {
        window.request_animation_frame();
    }
    value
}

/// A menu or a panel that opens: how much of it shows, and how many pixels it still is from its place. It closes at once.
pub fn use_opening(id: &str, away: f32, window: &mut Window, cx: &mut App) -> (f32, f32) {
    let part = |name: &str| SharedString::from(format!("{id}-{name}"));
    let shown = use_spring_from(part("shown"), 0., 1., Tune::LEAVE, window, cx).clamp(0., 1.);
    let place = use_spring_from(part("place"), away, 0., Tune::PANEL, window, cx);
    (shown, place)
}

struct Turned {
    on: bool,
    at: Option<Instant>,
}

/// How long an icon takes to answer a press.
const POP: Duration = Duration::from_millis(260);

/// The size of an icon that has just been turned on: a little smaller, then a little larger, then as it was. It is the
/// change that shows, not the state: 1 when it is first drawn, and when it is turned off.
pub fn use_pop(id: impl Into<ElementId>, on: bool, window: &mut Window, cx: &mut App) -> f32 {
    let reduced = cx.reduce_motion();
    let state = window.use_keyed_state(id, cx, |_, _| Turned { on, at: None });
    let now = now(cx);
    let gone = state.update(cx, |state, _| {
        if state.on != on {
            (state.on, state.at) = (on, on.then_some(now));
        }
        let gone = state.at.map(|at| now.saturating_duration_since(at)).filter(|gone| *gone < POP && !reduced);
        if gone.is_none() {
            state.at = None;
        }
        gone
    });
    let Some(gone) = gone else { return 1. };
    window.request_animation_frame();
    popped(gone.as_secs_f32() / POP.as_secs_f32())
}

/// `t` from 0 to 1.
fn popped(t: f32) -> f32 {
    const PAST: f32 = 2.4;
    let left = t.clamp(0., 1.) - 1.;
    0.7 + 0.3 * (1. + (PAST + 1.) * left * left * left + PAST * left * left)
}

/// A frame never advances the motion by more than this, so that a stall does not become a jump.
pub const MAX_STEP: f32 = 0.04;

/// Something that comes in once and is not interrupted: text of a new title, lines of a new page.
#[derive(Clone, Copy, Debug)]
pub struct Entrance {
    start: Instant,
}

impl Entrance {
    pub fn now() -> Self {
        Self { start: Instant::now() }
    }

    /// Progress of the `index`-th line, from 0 to 1, eased.
    pub fn at(&self, index: usize, stagger_ms: u64, length_ms: u64) -> f32 {
        let gone = since(self.start).saturating_sub(Duration::from_millis(stagger_ms * index as u64));
        ease_out(gone.as_secs_f32() / (length_ms as f32 / 1000.))
    }

    /// The one of something that follows others by `ms`.
    pub fn after(ms: u64) -> Self {
        Self { start: Instant::now() + Duration::from_millis(ms) }
    }

    pub fn done(&self, after_ms: u64) -> bool {
        self.start.elapsed() > Duration::from_millis(after_ms)
    }
}

/// `cubic-bezier(.16, 1, .3, 1)`: leaves fast, lands softly.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let bezier = |a: f32, b: f32, s: f32| {
        let r = 1. - s;
        3. * r * r * s * a + 3. * r * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0., 1.);
    for _ in 0..16 {
        let middle = (low + high) / 2.;
        if bezier(0.16, 0.3, middle) < t { low = middle } else { high = middle }
    }
    bezier(1., 1., (low + high) / 2.)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{Pace, ease_out, popped};

    #[test]
    fn an_uneven_clock_gives_an_even_pace() {
        let start = Instant::now();
        let mut pace = Pace::default();
        let at = |ms: f32| start + Duration::from_secs_f32(ms / 1000.);
        // 120 Hz, and a start of the work that varies by up to 3 ms.
        let shake = [0., 2., 1., 3., 1.5, 0.5, 2.5];
        let shown: Vec<Instant> = (0..200).map(|i| pace.frame(at(i as f32 * 8.33 + shake[i % 7]))).collect();
        for (i, pair) in shown.windows(2).enumerate().skip(40) {
            let step = (pair[1] - pair[0]).as_secs_f32() * 1000.;
            assert!((step - 8.33).abs() < 1.2, "frame {i} moves by {step} ms");
        }
        let late = at(199. * 8.33).max(shown[199]) - at(199. * 8.33).min(shown[199]);
        assert!(late < Duration::from_millis(6), "{late:?}");
        // A missed frame is not a slower motion.
        let next = pace.frame(at(201. * 8.33 + 2.));
        assert!(next - shown[199] > Duration::from_millis(13));
    }

    #[test]
    fn a_motion_after_a_film_goes_at_the_pace_of_the_screen() {
        let start = Instant::now();
        for (before, screen) in (95..105).flat_map(|n| [(n, 8.33_f32), (n, 16.67)]) {
            let mut pace = Pace::default();
            let mut ms = 0.;
            let mut frame = |wait: f32| {
                ms += wait;
                pace.frame(start + Duration::from_secs_f32(ms / 1000.))
            };
            (0..before).for_each(|_| _ = frame(41.7));
            let mut last = frame(2000.);
            for i in 0..60 {
                let next = frame(screen);
                let step = (next - last).as_secs_f32() * 1000.;
                assert!((step - screen).abs() < screen * 0.3, "{before} images, then frame {i} moves by {step} ms");
                last = next;
            }
        }
    }

    #[test]
    fn an_icon_pops_a_little_past_its_size() {
        let sizes: Vec<f32> = (0..=20).map(|i| popped(i as f32 / 20.)).collect();
        assert!((sizes[0] - 0.7).abs() < 0.001 && (sizes[20] - 1.).abs() < 0.001);
        let largest = sizes.iter().copied().fold(0., f32::max);
        assert!((1.02..1.08).contains(&largest), "{largest}");
    }

    #[test]
    fn eases_from_start_to_end() {
        assert!(ease_out(0.).abs() < 0.001 && (ease_out(1.) - 1.).abs() < 0.001);
        assert!(ease_out(0.2) > 0.6, "most of the way is done early");
        assert!((0..100).all(|i| ease_out(i as f32 / 100.) <= ease_out((i + 1) as f32 / 100.) + 1e-4));
    }
}
