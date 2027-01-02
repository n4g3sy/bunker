//! The arrows on the pages made of lines: from one picture, name or row to the nearest one on that side.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{Bounds, Context, Pixels, Window, canvas, outline, px};
use ui::night;
use ui::theme::theme;

use super::Screen;
use crate::layout::{LEFT, OPEN_TOP};
use crate::state::Page;

/// A group and the thing in it.
pub(super) type Id = (&'static str, usize);
type Act = Rc<dyn Fn(&mut Screen, &mut Window, &mut Context<Screen>)>;

/// The posters that the page does not draw itself: see `posters.rs`.
const POSTERS: &str = "poster";
/// What stays visible above and below the chosen thing.
const ABOVE: f32 = 128.;
const BELOW: f32 = 84.;
/// The same above a line of the home page, for its heading.
const HEADING: f32 = 70.;
/// The mark around it.
const AWAY: f32 = 4.;
const THICK: f32 = 2.;

struct Spot {
    id: Id,
    bounds: Bounds<Pixels>,
    /// Its place in a line that goes sideways, and the distance between two.
    line: Option<(usize, f32)>,
    act: Act,
}

#[derive(Default)]
pub(super) struct Spots {
    /// Where things were in the last frame.
    seen: Rc<RefCell<Vec<Spot>>>,
    at: Option<Id>,
}

impl Spots {
    pub fn start_frame(&self) {
        self.seen.borrow_mut().clear();
    }

    /// The pointer decides again. Returns whether something was chosen.
    pub fn leave(&mut self) -> bool {
        self.at.take().is_some()
    }

    pub fn at(&self) -> Option<Id> {
        self.at
    }

    pub fn put(&mut self, at: Option<Id>) {
        self.at = at;
    }

    /// Where a thing was in the last frame.
    pub fn place(&self, id: Id) -> Option<Bounds<Pixels>> {
        self.seen.borrow().iter().find(|s| s.id == id).map(|s| s.bounds)
    }

    pub fn is_at(&self, id: Id) -> bool {
        self.at == Some(id)
    }
}

/// The nearest of `all` on a side of `from`. Up and down prefer what is in the same column.
fn nearest<T: Copy>(from: Bounds<Pixels>, all: impl Iterator<Item = (T, Bounds<Pixels>)>, key: &str) -> Option<T> {
    let gap = |a: (Pixels, Pixels), b: (Pixels, Pixels)| f32::from((b.0 - a.1).max(a.0 - b.1)).max(0.);
    let sides = |b: &Bounds<Pixels>| ((b.left(), b.right()), (b.top(), b.bottom()));
    let (x, y) = sides(&from);
    let mut best: Option<(f32, T)> = None;
    for (thing, bounds) in all {
        let (to_x, to_y) = sides(&bounds);
        // A picture that grows may cover its neighbour by a pixel.
        let slack = px(2.);
        let there = match key {
            "right" => to_x.0 >= x.1 - slack && gap(y, to_y) == 0.,
            "left" => to_x.1 <= x.0 + slack && gap(y, to_y) == 0.,
            "down" => to_y.0 >= y.1 - slack,
            _ => to_y.1 <= y.0 + slack,
        };
        if !there {
            continue;
        }
        let far = match key {
            "right" | "left" => gap(x, to_x),
            // From one line to the next first, then sideways.
            _ => gap(y, to_y) + 2. * gap(x, to_x) + 0.02 * f32::from((to_x.0 - x.0).abs()),
        };
        if best.as_ref().is_none_or(|(known, _)| far < *known) {
            best = Some((far, thing));
        }
    }
    best.map(|(_, thing)| thing)
}

impl Screen {
    /// Whether the open page is walked through like this.
    pub(super) fn walks(&self) -> bool {
        self.state.open && self.state.page == Page::Person
    }

    /// Put in a thing of a page, makes it one that the arrows reach. `line` is its place in a line that goes
    /// sideways, and the distance between two.
    pub(super) fn spot(
        &self,
        id: Id,
        radius: f32,
        line: Option<(usize, f32)>,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> gpui::AnyElement {
        let (seen, on, color) = (self.spots.seen.clone(), self.spots.is_at(id), theme(cx).fg);
        let color = if self.fronted() || self.titled() { night::ring() } else { color };
        let act: Act = Rc::new(act);
        canvas(
            move |bounds: Bounds<Pixels>, window, _| {
                let bounds = Bounds::new(ui::frame::inside(bounds.origin, window), bounds.size);
                seen.borrow_mut().push(Spot { id, bounds, line, act });
            },
            move |bounds, (), window, _| {
                if on && radius > 0. {
                    let ring = outline(bounds.dilate(px(AWAY)), color, gpui::BorderStyle::Solid);
                    window.paint_quad(ring.corner_radii(px(radius + AWAY)).border_widths(px(THICK)));
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    /// The posters of the page, which move by themselves.
    fn poster_spots(&self) -> Vec<Spot> {
        let boxed = |&title: &usize| {
            let b = self.motion.poster_box(self.motion.posters.get(&title)?);
            let bounds = Bounds::new(gpui::point(px(b.x), px(b.y)), gpui::size(px(b.w), px(b.h)));
            let act: Act = Rc::new(move |this, window, cx| this.open_title(title, window, cx));
            Some(Spot { id: (POSTERS, title), bounds, line: None, act })
        };
        self.state.list.iter().filter_map(boxed).collect()
    }

    /// Returns whether the key moved something.
    pub(super) fn walk_page(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut all = self.poster_spots();
        all.append(&mut self.spots.seen.borrow_mut());
        let here = self.spots.at.and_then(|id| all.iter().find(|s| s.id == id));
        let places = || all.iter().enumerate().map(|(k, s)| (k, s.bounds));
        let to = match (key, here) {
            ("enter", Some(spot)) => {
                let act = spot.act.clone();
                act(self, window, cx);
                return true;
            }
            ("down" | "right", None) => {
                let top = px(OPEN_TOP);
                let shown = places().filter(|(_, b)| b.top() >= top && b.left() >= px(LEFT - AWAY));
                shown
                    .min_by(|a, b| {
                        (a.1.top(), a.1.left())
                            .partial_cmp(&(b.1.top(), b.1.left()))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|(k, _)| k)
            }
            ("up" | "down" | "left" | "right", Some(spot)) => nearest(spot.bounds, places(), key),
            _ => None,
        };
        let Some(spot) = to.map(|k| &all[k]) else {
            // Above the first line there is only the way out.
            if key == "up" && here.is_some() {
                self.stand_on(None);
                self.state.sy = 0.;
                self.changed(cx);
                return true;
            }
            // Nothing else on this side.
            return here.is_some() && key != "enter";
        };
        let f = self.motion.frame;
        let (top, bottom) = (f32::from(spot.bounds.top()), f32::from(spot.bounds.bottom()));
        // Where the page is now, and not where it goes: that is where the thing was seen.
        let now = self.motion.scroll();
        let over = (top - OPEN_TOP - ABOVE).min(0.);
        let under = (bottom - (f.h - BELOW)).max(0.);
        let shift = if over < 0. { over } else { under };
        if shift != 0. {
            self.state.sy = (now + shift).clamp(0., self.page_max());
        }
        let (id, line) = (spot.id, spot.line);
        if let Some((k, step)) = line {
            let at = self.lines.entry(id.0).or_default();
            // The next one shows as well: it is where the arrow goes from there.
            let (first, last) = ((k as f32 + 1.6) * step - f.content(), k as f32 * step);
            *at = at.max(first).min(last).max(0.);
        }
        self.stand_on(Some(id));
        self.changed(cx);
        true
    }

    /// On the home page, which scrolls by itself.
    pub(super) fn walk_home(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let all = std::mem::take(&mut *self.spots.seen.borrow_mut());
        let here = self.spots.at.and_then(|id| all.iter().find(|s| s.id == id));
        let places = || all.iter().enumerate().map(|(k, s)| (k, s.bounds));
        let to = match (key, here) {
            ("enter", Some(spot)) => {
                let act = spot.act.clone();
                return act(self, window, cx);
            }
            ("enter", None) => return,
            // The first thing of the page, drawn first.
            (_, None) => all.first(),
            (_, Some(spot)) => nearest(spot.bounds, places(), key).map(|k| &all[k]),
        };
        let (page, at) = (self.scroller().bounds(), self.scroller().offset());
        let page = Bounds::new(ui::frame::inside(page.origin, window), page.size);
        let max = self.scroller().max_offset().y;
        let Some(spot) = to else {
            // Nothing above the first line but the top of the page.
            if key == "up" {
                self.scroller().set_offset(gpui::point(px(0.), px(0.)));
            }
            return;
        };
        let over = (spot.bounds.top() - page.top() - px(HEADING)).min(px(0.));
        let under = (spot.bounds.bottom() - page.bottom() + px(BELOW)).max(px(0.));
        let shift = if over < px(0.) { over } else { under };
        self.scroller().set_offset(gpui::point(px(0.), (at.y - shift).clamp(-max, px(0.))));
        let id = spot.id;
        self.stand_on(Some(id));
    }

    pub(super) fn stand_on(&mut self, at: Option<Id>) {
        self.spots.at = at;
        self.state.rail_open = false;
        self.state.hot = at.filter(|id| id.0 == POSTERS || id.0 == super::front::WALL).map(|id| id.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrows_go_to_what_is_next() {
        let at = |x: f32, y: f32, w: f32, h: f32| Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(w), px(h)));
        // Two posters, a wide row under them, and names in two columns.
        let all = [
            at(0., 0., 100., 150.),
            at(120., 0., 100., 150.),
            at(0., 200., 500., 60.),
            at(0., 300., 200., 40.),
            at(250., 300., 200., 40.),
        ];
        let go = |from: usize, key: &str| nearest(all[from], all.iter().copied().enumerate(), key);
        assert_eq!((go(0, "right"), go(1, "right"), go(1, "left")), (Some(1), None, Some(0)));
        assert_eq!((go(1, "down"), go(2, "down"), go(4, "up")), (Some(2), Some(3), Some(2)));
        assert_eq!((go(3, "right"), go(0, "up"), go(2, "up")), (Some(4), None, Some(0)));
    }
}
