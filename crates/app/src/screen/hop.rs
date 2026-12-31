//! A poster that travels: from where it was pressed to the page of its title, and back.

use std::time::Instant;

use gpui::prelude::*;
use gpui::{AnyElement, Bounds, Context, Pixels, Window, div, px};
use ui::anim::MAX_STEP;
use ui::art;
use ui::spring::{Spring, Tune};
use ui::theme::Theme;

use super::Screen;
use super::walk::Id;

/// Images to wait for the place it goes back to, which is only known once the page is drawn.
const PATIENCE: u8 = 3;

pub(super) struct Hop {
    title: usize,
    /// Left, top, width, height.
    at: [Spring; 4],
    /// The picture of a page it goes back to. None: to the page of its title.
    home: Option<Id>,
    waited: u8,
    last: Option<Instant>,
}

/// Left, top, width, height.
type Rect = [f32; 4];

fn rect(b: Bounds<Pixels>) -> Rect {
    [b.left(), b.top(), b.size.width, b.size.height].map(f32::from)
}

impl Hop {
    fn new(title: usize, from: Rect, home: Option<Id>) -> Self {
        Self { title, at: from.map(|v| Spring::px(v, Tune::TITLE)), home, waited: 0, last: None }
    }

    /// The library has changed: titles have other numbers.
    pub fn renumber(self, to: impl Fn(usize) -> Option<usize>) -> Option<Self> {
        let title = to(self.title)?;
        Some(Self { title, home: self.home.map(|(group, _)| (group, title)), ..self })
    }

    fn rect(&self) -> Rect {
        self.at.map(|s| s.get())
    }

    /// Returns whether it still moves. Without a place to go to, it waits for a moment, then gives up.
    fn step(&mut self, to: Option<Rect>, now: Instant) -> bool {
        let Some(to) = to else {
            self.waited += 1;
            return self.waited < PATIENCE;
        };
        let dt = self.last.map_or(0., |last| (now - last).as_secs_f32()).min(MAX_STEP);
        self.last = Some(now);
        let mut moving = false;
        for (spring, goal) in self.at.iter_mut().zip(to) {
            spring.goal = goal;
            moving |= spring.step(dt, false);
        }
        moving
    }
}

impl Screen {
    /// A picture of a page opens its title: a poster goes there by itself.
    pub(super) fn hop_to_page(&mut self, id: Id, cx: &Context<Self>) {
        let title = id.1;
        self.homes.insert(title, id);
        let place = self.spots.place(id).filter(|b| b.size.height > b.size.width);
        self.hop = place.filter(|_| !cx.reduce_motion()).map(|b| Hop::new(title, self.hop_from(title, rect(b)), None));
    }

    /// Back from the page of `title`, which must still be the one that was drawn last.
    pub(super) fn hop_back(&mut self, title: usize, cx: &Context<Self>) {
        let from = self.hop_from(title, self.page_poster());
        // Scrolled away: nobody sees it leave.
        let seen = from[1] + from[3] > super::front::HEAD;
        let home = self.homes.get(&title).copied().filter(|_| seen && !cx.reduce_motion());
        self.hop = home.map(|home| Hop::new(title, from, Some(home)));
    }

    /// Turned back on its way, it leaves from where it is.
    fn hop_from(&self, title: usize, rest: Rect) -> Rect {
        self.hop.as_ref().filter(|h| h.title == title).map_or(rest, Hop::rect)
    }

    /// To be called before the places of the last frame are forgotten. Returns whether it moves.
    pub(super) fn step_hop(&mut self, now: Instant) -> bool {
        let Some(hop) = &self.hop else { return false };
        let on_page = self.titled() && self.state.current == hop.title;
        let (lost, to) = match hop.home {
            None => (!on_page, Some(self.page_poster())),
            Some(home) => (on_page || !(self.fronted() || self.titled()), self.spots.place(home).map(rect)),
        };
        let moving = !lost && self.hop.as_mut().is_some_and(|hop| hop.step(to, now));
        if !moving {
            self.hop = None;
        }
        moving
    }

    /// Whether the poster of the page of a title is not there yet.
    pub(super) fn hops_to_page(&self) -> bool {
        self.hop.as_ref().is_some_and(|h| h.home.is_none())
    }

    /// Whether this picture is still on its way back.
    pub(super) fn hops_to(&self, id: Id) -> bool {
        self.hop.as_ref().is_some_and(|h| h.home == Some(id))
    }

    pub(super) fn hopping(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let hop = self.hop.as_ref()?;
        let poster = self.library.titles.get(hop.title)?.poster.as_ref();
        let (w, h) = super::posters::DECODED;
        let image = poster.and_then(|a| art::get(a, w, h, window, cx));
        let [x, y, w, h] = hop.rect();
        let poster = div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h));
        Some(poster.child(art::cover(image, 15., &Theme::dark())).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn it_arrives_and_does_not_wait_for_ever() {
        let start = Instant::now();
        let to = [264., 336., 210., 297.];
        let mut hop = Hop::new(0, [600., 500., 150., 212.], None);
        let steps = (0..200).take_while(|k| hop.step(Some(to), start + Duration::from_millis(8 * k))).count();
        assert!((40..130).contains(&steps), "{steps} images");
        assert_eq!(hop.rect(), to);
        let mut lost = Hop::new(0, to, Some(("wall", 0)));
        assert_eq!((0..200).take_while(|_| lost.step(None, start)).count(), usize::from(PATIENCE) - 1);
    }
}
