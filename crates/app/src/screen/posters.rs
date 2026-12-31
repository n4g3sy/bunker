//! Posters: in the row, in a page of the drawer or travelling between them.

use gpui::prelude::*;
use gpui::{AnyElement, Context, IntoElement, Rgba, Window, div, px};
use ui::theme::{Type, theme};
use ui::{Caption, Paragraph, Tile, art};

use super::Screen;
use crate::data;
use crate::layout::{self, POSTER_H};
use crate::motion::Poster;
use crate::state::{Page, View};

/// Posters are decoded once, at their largest size: the one of the title page.
pub(super) const DECODED: (f32, f32) = (200., 300.);

impl Screen {
    pub(super) fn posters(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let f = self.motion.frame;
        // What goes under the edge of the open drawer is hidden by it.
        let top = self.motion.on_pixels(self.motion.drawer.get() + self.motion.clip.get()).max(0.);
        let mut shown: Vec<(usize, &Poster)> =
            self.motion.posters.iter().map(|(&title, poster)| (title, poster)).collect();
        // The ones that stand out are above, and the order never depends on the map.
        let above = |title| self.state.view == View::Title && title == self.state.current;
        shown.sort_by(|(a, p), (b, q)| {
            above(*a).cmp(&above(*b)).then(p.scale.get().total_cmp(&q.scale.get())).then(b.cmp(a))
        });
        let posters: Vec<AnyElement> =
            shown.into_iter().filter_map(|(title, poster)| self.poster(title, poster, top, window, cx)).collect();
        div()
            .absolute()
            .left_0()
            .top(px(top))
            .w(px(f.w))
            .h(px((f.h - top).max(0.)))
            .overflow_hidden()
            .children(posters)
            .when(self.shown.is_wall() || self.state.open, |d| d.child(ui::veil(self.motion.scroll(), cx)))
    }

    fn poster(
        &self,
        title: usize,
        poster: &Poster,
        top: f32,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let f = self.motion.frame;
        let t = theme(cx);
        let b = self.motion.poster_box(poster);
        let opacity = poster.opacity.alpha();
        if opacity < 0.02 || b.x > f.w || b.x + b.w < 0. || b.y > f.h || b.y + b.h + 40. < top {
            return None;
        }
        let film = self.library.titles.get(title)?;
        let s = poster.scale.get();
        let image = film.poster.as_ref().and_then(|a| art::get(a, DECODED.0, DECODED.1, window, cx));
        let missing = image.is_none() && poster.caption.alpha() < 0.5;
        let caption = poster.caption.alpha();
        let walled = self.shown.is_wall();
        let wide = match self.shown {
            Page::Person | Page::Collections => layout::SHELF_W,
            _ if walled => self.motion.wall.width(),
            _ => layout::POSTER_W,
        };
        let away = self.offline && !film.here;
        let mut tile = Tile::new([b.x, b.y, b.w, b.h], b.r, image);
        tile.progress = film.progress;
        tile.bar = (8. * s, 4. * s);
        tile.moving = poster.moving();
        // What cannot be played now steps back.
        tile.opacity = opacity * if away { 0.28 } else { 1. };
        if caption > 0.02 {
            tile.captions.push(Caption {
                text: film.title.clone().into(),
                size: 13.,
                // A hair more than the poster: a title that just fits is not cut.
                width: wide + 6.,
                at: (0., POSTER_H * s + 9.),
                color: Rgba { a: t.fg.a * caption, ..t.fg }.into(),
            });
            if walled {
                tile.captions.push(Caption {
                    text: data::under(film).into(),
                    size: 12.5,
                    width: wide,
                    at: (0., POSTER_H * s + 28.),
                    color: Rgba { a: t.muted.a * caption, ..t.muted }.into(),
                });
            }
        }
        // Without artwork the title says what it is.
        let name = missing.then(|| {
            let at = div().absolute().left(px(b.x)).top(px(b.y - top)).w(px(b.w)).h(px(b.h)).p(px(12.));
            at.opacity(opacity).medium(14.).text_color(t.muted).child(Paragraph::new(film.title.clone(), b.w - 24.))
        });
        let element = div().absolute().inset_0().child(tile.draw(&t)).children(name);
        Some(element.into_any_element())
    }
}
