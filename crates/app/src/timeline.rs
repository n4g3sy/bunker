//! The line of time of the player. It bends under the pointer; while it is dragged, the images around fan out.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{Bounds, Path, PathBuilder, Pixels, Point, Window, canvas, fill, point, px, size};
use ui::spring::{Spring, Tune};
use ui::theme::{alpha, over};

use crate::layout::{Box2, FRAME_STEP, FRAME_W};

/// The line draws itself when the film starts.
const GROW: Duration = Duration::from_millis(1400);
/// Between two seeks while it is dragged.
const SEEK: Duration = Duration::from_millis(140);
/// How far the line bends, and the spread of the bend.
const DEPTH: f32 = 13.;
const SPREAD: f32 = 5200.;
/// Where a chapter starts.
const MARK_W: f32 = 2.;
/// Images on each side of the one under the pointer.
const SIDE: i32 = 3;

pub struct Timeline {
    amount: Spring,
    at: Spring,
    bend: Spring,
    fan: Spring,
    born: Instant,
    inside: bool,
    /// Where the hand holds it, from 0 to 1.
    held: Option<f32>,
    sent: Instant,
    last: Option<Instant>,
}

/// One image over the line.
pub struct Frame {
    /// How far it is from the image under the pointer.
    pub step: i32,
    pub x: f32,
    pub rise: f32,
    pub scale: f32,
    pub opacity: f32,
    /// How far it is from the middle: the nearest is on top.
    pub depth: f32,
}

impl Timeline {
    pub fn new() -> Self {
        Self {
            amount: Spring::unit(0., Tune::LINE),
            at: Spring::px(0., Tune::LINE_AT),
            bend: Spring::unit(0., Tune::LINE_BEND),
            fan: Spring::unit(0., Tune::FAN),
            born: Instant::now(),
            inside: false,
            held: None,
            sent: Instant::now(),
            last: None,
        }
    }

    /// The pointer moved to `x`, `y`, in the window. Returns the share of the film to seek to now, when it is dragged.
    pub fn point(&mut self, x: f32, y: f32, b: Box2) -> Option<f32> {
        let inside = (b.x..b.x + b.w).contains(&x) && (b.y..b.y + b.h).contains(&y);
        if !inside && self.held.is_none() {
            self.leave();
            return None;
        }
        let along = (x - b.x).clamp(0., b.w);
        if !self.inside && self.amount.get() < 0.05 {
            self.at.jump(along);
        }
        self.inside = inside;
        (self.at.goal, self.amount.goal) = (along, 1.);
        self.bend.goal = ((y - b.y - b.h / 2.) / 16.).clamp(-1., 1.);
        let held = self.held.as_mut()?;
        *held = along / b.w.max(1.);
        let seek = (self.sent.elapsed() > SEEK).then_some(*held);
        if seek.is_some() {
            self.sent = Instant::now();
        }
        seek
    }

    pub fn leave(&mut self) {
        self.inside = false;
        (self.amount.goal, self.bend.goal) = (0., 0.);
    }

    /// True when the press is on the line, which is then held.
    pub fn press(&mut self, x: f32, y: f32, b: Box2) -> bool {
        self.point(x, y, b);
        if self.inside {
            self.held = Some((x - b.x) / b.w.max(1.));
            self.fan.goal = 1.;
        }
        self.inside
    }

    /// The hand lets go: the share of the film to seek to.
    pub fn release(&mut self) -> Option<f32> {
        let held = self.held.take()?;
        self.fan.goal = 0.;
        if !self.inside {
            self.leave();
        }
        Some(held)
    }

    pub fn held(&self) -> Option<f32> {
        self.held
    }

    /// The controls stay while the pointer is here.
    pub fn busy(&self) -> bool {
        self.inside || self.held.is_some()
    }

    /// Advances to now. Returns whether something still moves.
    pub fn step(&mut self, now: Instant, reduced: bool) -> bool {
        let dt = self.last.map_or(0., |last| (now - last).as_secs_f32()).min(ui::anim::MAX_STEP);
        let moving = [&mut self.amount, &mut self.at, &mut self.bend, &mut self.fan]
            .into_iter()
            .fold(false, |moving, spring| spring.step(dt, reduced) | moving);
        self.last = moving.then_some(now);
        moving || !reduced && self.born.elapsed() < GROW
    }

    /// The share of the film under the pointer.
    pub fn pointed(&self, b: Box2) -> f32 {
        (self.at.get() / b.w.max(1.)).clamp(0., 0.9999)
    }

    pub fn shown(&self) -> f32 {
        self.amount.alpha()
    }

    /// Middle of the images, in the window.
    pub fn center(&self, b: Box2) -> f32 {
        let edge = FRAME_W / 2. - 34.;
        b.x + self.at.get().clamp(edge, (b.w - edge).max(edge))
    }

    /// Where the images are around the pointer, which is at `sub` (−0.5 to 0.5) in the one it is on.
    pub fn frames(&self, sub: f32) -> Vec<Frame> {
        let (shown, fan) = (self.shown(), self.fan.get());
        let place = |step: i32| {
            let off = step as f32 - sub * fan;
            let depth = off.abs();
            Frame {
                step,
                x: off * FRAME_STEP * fan,
                rise: (1. - shown) * 14.,
                scale: (1. - 0.2 * depth.min(1.) - 0.05 * depth) * (0.9 + 0.1 * shown),
                opacity: if step == 0 { shown } else { shown * (fan.max(0.) * 1.6).min(1.) },
                depth,
            }
        };
        let mut frames: Vec<Frame> = (-SIDE..=SIDE).map(place).filter(|f| f.opacity > 0.01).collect();
        frames.sort_by(|a, b| b.depth.total_cmp(&a.depth));
        frames
    }

    /// The line itself. `share` is how much was watched, `marks` are where the chapters start.
    pub fn line(&self, b: Box2, share: f32, marks: Vec<f32>, reduced: bool) -> impl IntoElement + Styled + use<> {
        let grown = ui::anim::since(self.born).as_secs_f32() / GROW.as_secs_f32();
        let grown = if reduced { 1. } else { 1. - (1. - grown.min(1.)).powi(3) };
        let (share, amount) = (self.held.unwrap_or(share).clamp(0., 1.), self.amount.get());
        let (at, bend) = (self.at.get(), self.bend.get());
        let paint = move |bounds: Bounds<Pixels>, (): (), window: &mut Window, _: &mut gpui::App| {
            let w = b.w;
            let middle = b.h / 2.;
            let y = move |x: f32| {
                let ends = (x / 40.).min((w - x) / 40.).clamp(0., 1.);
                middle + bend * amount * DEPTH * (-(x - at).powi(2) / SPREAD).exp() * ends
            };
            let on = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
            let width = 4. + amount.max(0.) * 2.;
            // Flat, it is a rectangle: nothing to compute.
            let flat = (bend * amount).abs() < 0.01;
            let mut draw = |to: f32, color| {
                let to = to.max(4.);
                if flat {
                    let line =
                        Bounds::new(on(3. - width / 2., middle - width / 2.), size(px(to - 3. + width), px(width)));
                    window.paint_quad(fill(line, color).corner_radii(px(width / 2.)));
                } else if let Some(path) = curve(to, width, &y, &on) {
                    window.paint_path(path, color);
                }
            };
            draw((w - 3.) * grown, alpha(over::text(), 0.3));
            draw(share * w * grown, over::text());
            // A chapter starts at a cut in the line: a dark notch on the part that was seen, a light one on the rest.
            for x in marks.iter().map(|mark| mark * w).filter(|x| *x < w * grown) {
                let color = if x < share * w { over::panel() } else { over::text() };
                let notch = Bounds::new(on(x - MARK_W / 2., y(x) - width / 2.), size(px(MARK_W), px(width)));
                window.paint_quad(fill(notch, alpha(color, 0.8)));
            }
            let knob = (share * w * grown).clamp(6., w - 6.);
            let r = 3. + 5. * amount.clamp(0., 1.15);
            let round = Bounds::new(on(knob - r, y(knob) - r), size(px(2. * r), px(2. * r)));
            window.paint_quad(fill(round, over::text()).corner_radii(px(r)));
        };
        canvas(|_, _, _| (), paint).absolute().left(px(b.x)).top(px(b.y)).w(px(b.w)).h(px(b.h))
    }
}

/// The outline of a line `width` thick, from its start to `to`, with round ends.
fn curve(to: f32, width: f32, y: &impl Fn(f32) -> f32, on: &impl Fn(f32, f32) -> Point<Pixels>) -> Option<Path> {
    const STEP: f32 = 4.;
    let r = width / 2.;
    let steps = ((to - 3.) / STEP).ceil().max(1.) as usize;
    let along = |i: usize| (3. + i as f32 * STEP).min(to);
    let mut path = PathBuilder::fill();
    path.move_to(on(3., y(3.) - r));
    (1..=steps).for_each(|i| path.line_to(on(along(i), y(along(i)) - r)));
    let round = |path: &mut PathBuilder, x: f32, to: f32, side: f32| {
        // Two quarters, as a curve can turn.
        let k = r * 0.5523;
        path.cubic_bezier_to(on(x + side * r, to), on(x + side * k, to - side * r), on(x + side * r, to - side * k));
        path.cubic_bezier_to(on(x, to + side * r), on(x + side * r, to + side * k), on(x + side * k, to + side * r));
    };
    round(&mut path, to, y(to), 1.);
    (0..steps).rev().for_each(|i| path.line_to(on(along(i), y(along(i)) + r)));
    round(&mut path, 3., y(3.), -1.);
    path.close();
    path.build().map_err(|error| log::debug!("the line of time: {error}")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: Box2 = Box2 { x: 44., y: 796., w: 1352., h: 26., r: 0. };

    fn settle(line: &mut Timeline) {
        for spring in [&mut line.amount, &mut line.at, &mut line.bend, &mut line.fan] {
            spring.jump(spring.goal);
        }
    }

    #[test]
    fn a_drag_goes_on_outside_of_the_line() {
        let mut line = Timeline::new();
        assert!(!line.press(700., 500., B), "that is the film");
        assert!(line.press(44. + 676., 809., B));
        assert_eq!(line.held(), Some(0.5));
        line.point(4000., 100., B);
        assert_eq!(line.held(), Some(1.));
        assert!(line.busy());
        assert_eq!(line.release(), Some(1.));
        assert!(!line.busy());
        assert_eq!(line.release(), None);
    }

    #[test]
    fn one_image_follows_the_pointer_and_seven_the_hand() {
        let mut line = Timeline::new();
        assert!(line.frames(0.).is_empty());
        line.point(720., 809., B);
        settle(&mut line);
        assert_eq!(line.frames(0.2).len(), 1);
        line.press(720., 809., B);
        settle(&mut line);
        let frames = line.frames(0.);
        assert_eq!((frames.len(), frames[6].step), (7, 0), "the one under the pointer is drawn last");
        assert_eq!(frames.iter().find(|f| f.step == 1).map(|f| f.x), Some(FRAME_STEP));
    }
}
