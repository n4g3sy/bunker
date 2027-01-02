//! The picture behind everything: stills that replace each other, and the film over them.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    App, Bounds, Pixels, RenderImage, Window, canvas, div, linear_color_stop, linear_gradient, point, px, rgb, rgba,
    size,
};
use library::Art;
use ui::anim::{self, ease_out, since};
use ui::art;

use crate::layout::Box2;

const FADE: Duration = Duration::from_millis(420);
const SLIDE: Duration = Duration::from_millis(900);
/// The still before does not stay longer than this under the name of another title.
const PATIENCE: Duration = Duration::from_millis(600);

struct Still {
    title: usize,
    art: Option<Art>,
    /// -1 when it comes from the left, 1 from the right.
    side: f32,
    asked: Instant,
    /// When its image was there. Until then the one before stays.
    born: Option<Instant>,
    /// When it started to go, because the image of the next one is late. It does not come back.
    left: Option<Instant>,
}

impl Still {
    /// Asked at the size of the window: a picture that moves must not be decoded again.
    fn image(&self, window: &Window, cx: &App) -> Option<Arc<RenderImage>> {
        let view = ui::frame::view(window);
        art::get(self.art.as_ref()?, view.width.into(), view.height.into(), window, cx)
    }
}

/// The stills on screen, the last one on top.
#[derive(Default)]
pub struct Picture {
    stills: Vec<Still>,
}

impl Picture {
    pub fn show(&mut self, title: usize, art: Option<Art>, side: f32) {
        if self.stills.last().is_some_and(|s| s.title == title) {
            return;
        }
        // A quick run through the row replaces the still that was only starting to show.
        if self.stills.len() > 2 {
            self.stills.remove(1);
        }
        self.stills.push(Still { title, art, side, asked: Instant::now(), born: None, left: None });
    }

    /// The library was read again: see `State::renumber`.
    pub fn renumber(&mut self, to: impl Fn(usize) -> Option<usize>) {
        for still in &mut self.stills {
            still.title = to(still.title).unwrap_or(usize::MAX);
        }
    }

    /// Forgets the stills that are covered. Returns whether something still moves.
    pub fn step(&mut self, reduced: bool, window: &Window, cx: &App) -> bool {
        let now = anim::now(cx);
        for still in self.stills.iter_mut().filter(|s| s.born.is_none()) {
            if still.image(window, cx).is_some() {
                still.born = Some(now);
            }
        }
        // One that does not come leaves black behind the one it replaces.
        if self.stills.last().is_some_and(|s| s.born.is_none() && since(s.asked) >= PATIENCE) {
            for still in self.stills.iter_mut().filter(|s| s.born.is_some()) {
                still.left.get_or_insert(now);
            }
        }
        let over = |at: Option<Instant>, time| at.is_some_and(|at| since(at) >= time);
        if let Some(covered) = self.stills.iter().rposition(|s| s.left.is_none() && over(s.born, FADE)) {
            self.stills.drain(..covered);
        }
        self.stills.retain(|s| !over(s.left, FADE));
        // It fades in even when nothing slides.
        let time = if reduced { FADE } else { SLIDE };
        self.stills.last().is_some_and(|s| s.born.is_some() && !over(s.born, time)) || self.stills.len() > 1
    }

    /// `films` are the pictures of the film and their opacity, the last one on top.
    pub fn render(
        &self,
        b: Box2,
        films: Vec<(stage::Picture, f32)>,
        reduced: bool,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement + use<> {
        // Behind a film that covers it, a still could only show as a line at the edge.
        let covered = films.iter().any(|(_, opacity)| *opacity >= 1.);
        let layers = self.stills.iter().filter(|_| !covered).filter_map(|still| {
            let image = still.image(window, cx)?;
            let age = still.born.map_or(0., |born| since(born).as_secs_f32());
            let gone = still.left.map_or(0., |left| since(left).as_secs_f32());
            let opacity = (age / FADE.as_secs_f32()).min(1.) * (1. - gone / FADE.as_secs_f32()).max(0.);
            let slide = if reduced { 0. } else { 1. - ease_out(age / SLIDE.as_secs_f32()) };
            let (dx, grow, radius) = (still.side * 34. * slide, 1. + 0.05 * slide, b.r);
            // Where the spring is, not where the layout rounds it.
            let bounds = Bounds::new(point(px(b.x), px(b.y)), size(px(b.w), px(b.h)));
            let paint = move |_: Bounds<Pixels>, _: (), window: &mut Window, _: &mut App| {
                let bounds = bounds + point(px(0.), ui::frame::top(window));
                let natural = image.size(0);
                let (w, h) = (natural.width.0 as f32, natural.height.0.max(1) as f32);
                let ratio = (f32::from(bounds.size.width) / w).max(f32::from(bounds.size.height) / h) * grow;
                let whole = size(px(w * ratio), px(h * ratio));
                let at = point(
                    bounds.origin.x - (whole.width - bounds.size.width) / 2. + px(dx),
                    bounds.origin.y - (whole.height - bounds.size.height) / 2.,
                );
                let radii = gpui::Corners::all(px(radius));
                let place = Bounds::new(at, whole);
                let painted = window.with_exact_paint(|w| w.paint_image(bounds, place, radii, image.clone(), 0, false));
                if let Err(error) = painted {
                    log::warn!("the picture cannot be painted: {error}");
                }
            };
            Some(div().absolute().inset_0().opacity(opacity).child(canvas(|_, _, _| (), paint).size_full()))
        });
        div()
            .absolute()
            .left(px(b.x))
            .top(px(b.y))
            .w(px(b.w))
            .h(px(b.h))
            .rounded(px(b.r))
            .bg(rgb(0x000000))
            .children(layers.collect::<Vec<_>>())
            .children(films.into_iter().map(|(picture, opacity)| {
                let film = stage::film(picture, stage::Fit::Cover, px(b.r));
                div().absolute().inset_0().opacity(opacity).child(film)
            }))
    }
}

/// The only gradient of the app: it keeps the title readable. GPUI has two stops per gradient, so the left one is
/// made of two. `wide` is the share of the window that is dark all over.
pub fn shade(opacity: f32, wide: f32) -> impl IntoElement {
    let ramp = |angle, from: u32, to: u32| {
        linear_gradient(angle, linear_color_stop(rgba(from), 0.), linear_color_stop(rgba(to), 1.))
    };
    div()
        .absolute()
        .inset_0()
        .opacity(opacity)
        .child(div().absolute().left_0().top_0().h_full().w(gpui::relative(wide)).bg(ramp(90., 0x000000bb, 0x00000099)))
        .child(
            div()
                .absolute()
                .left(gpui::relative(wide))
                .top_0()
                .h_full()
                .w(gpui::relative((1. - wide).min(0.34)))
                .bg(ramp(90., 0x00000099, 0x00000000)),
        )
        .child(
            div().absolute().left_0().bottom_0().w_full().h(gpui::relative(0.62)).bg(ramp(0., 0x000000cc, 0x00000000)),
        )
}
