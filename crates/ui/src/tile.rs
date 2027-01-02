//! A picture that moves: a poster, a scene. Painted where it is exactly, with its bar and its caption, all in one go, so
//! that nothing in it shakes against the rest.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Hsla, IntoElement, Pixels, RenderImage, Rgba, SharedString, Window, canvas, div, fill, point, px, size,
};

use crate::theme::{Theme, over};
use crate::{art, line};

pub struct Caption {
    pub text: SharedString,
    pub size: f32,
    /// Where it is cut.
    pub width: f32,
    /// From the top left corner of the picture.
    pub at: (f32, f32),
    pub color: Hsla,
}

pub struct Tile {
    /// In the window: left, top, width, height.
    pub place: [f32; 4],
    pub radius: f32,
    pub image: Option<Arc<RenderImage>>,
    /// What stays when the image is too tall: 0 keeps the top.
    pub keep: f32,
    /// How much was watched, from 0 to 1.
    pub progress: f32,
    /// Between the bar and the edges, and its height.
    pub bar: (f32, f32),
    pub captions: Vec<Caption>,
    /// Text is only drawn between two pixels while it moves: it is sharper on them.
    pub moving: bool,
    pub opacity: f32,
}

impl Tile {
    pub fn new(place: [f32; 4], radius: f32, image: Option<Arc<RenderImage>>) -> Self {
        Self {
            place,
            radius,
            image,
            keep: 0.5,
            progress: 0.,
            bar: (10., 4.),
            captions: Vec::new(),
            moving: false,
            opacity: 1.,
        }
    }

    /// Covers its parent, whose edges cut it. The place is one of the page all the same.
    pub fn draw(mut self, theme: &Theme) -> impl IntoElement + use<> {
        let blank = theme.tile;
        let opacity = self.opacity;
        let paint = canvas(
            |_, _, _| (),
            move |_, (), window, cx| {
                self.place[1] += f32::from(crate::frame::top(window));
                window.with_exact_paint(|window| self.paint(blank, window, cx));
                let [x, y, ..] = self.place;
                for caption in self.captions {
                    let origin = point(px(x + caption.at.0), px(y + caption.at.1));
                    let text = |window: &mut Window| {
                        line::paint(caption.text, caption.size, caption.width, caption.color, origin, window, cx);
                    };
                    if self.moving { window.with_exact_paint(text) } else { text(window) }
                }
            },
        );
        div().absolute().inset_0().opacity(opacity).child(paint.size_full())
    }

    /// Takes the place its parent gives it instead of its own, grown around its centre. Captions do not grow.
    /// `seen` learns where the picture is in the window.
    pub fn draw_within(mut self, grown: f32, seen: Rc<Cell<[f32; 4]>>, theme: &Theme) -> impl IntoElement + use<> {
        let blank = theme.tile;
        let [_, _, w, h] = self.place;
        let opacity = self.opacity;
        let paint = canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                let (x, y) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                let (dx, dy) = (w * (grown - 1.) / 2., h * (grown - 1.) / 2.);
                self.place = [x - dx, y - dy, w + 2. * dx, h + 2. * dy];
                seen.set(self.place);
                window.with_exact_paint(|window| self.paint(blank, window, cx));
                for caption in self.captions {
                    let origin = point(px(x + caption.at.0), px(y + caption.at.1));
                    line::paint(caption.text, caption.size, caption.width, caption.color, origin, window, cx);
                }
            },
        );
        paint.w(px(w)).h(px(h)).opacity(opacity)
    }

    fn paint(&self, blank: Rgba, window: &mut Window, cx: &App) {
        let [x, y, w, h] = self.place;
        let bounds = rect(x, y, w, h);
        match &self.image {
            Some(image) => art::paint_cover(bounds, self.radius, self.keep, image, blank, window, cx),
            None => window.paint_quad(fill(bounds, blank).corner_radii(px(self.radius))),
        }
        if self.progress > 0. {
            let (inset, height) = self.bar;
            let (left, top, whole) = (x + inset, y + h - inset - height, w - 2. * inset);
            let round = px(height / 2.);
            window.paint_quad(fill(rect(left, top, whole, height), over::track()).corner_radii(round));
            let done = (whole * self.progress.clamp(0., 1.)).max(height);
            window.paint_quad(fill(rect(left, top, done, height), over::text()).corner_radii(round));
        }
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(w.max(0.)), px(h.max(0.))))
}
