//! Lines of pictures that go sideways, on the pages of the drawer.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, Context, Hsla, IntoElement, ScrollEvent, Window, div, px};
use library::model::Only;
use library::{Art, Title};
use ui::anim::use_spring;
use ui::spring::Tune;
use ui::theme::{Type, theme};
use ui::{Button, Caption, Look, Paragraph, Tile, art};

use super::Screen;
use crate::data;
use crate::i18n::tr;
use crate::layout::RIGHT;
use crate::state::Page;

/// Height of the heading of a line, with what separates it from the pictures.
pub(super) const HEAD: f32 = 42.;
/// Room for the two captions under a picture.
const UNDER: f32 = 50.;
/// Between two pictures.
const GAP: f32 = 18.;
/// What a picture that grows needs around the line.
const BLEED: f32 = 10.;
const GROWN: f32 = 1.035;

/// The pictures of a line.
#[derive(Clone, Copy)]
pub(super) enum Size {
    /// Posters of this width.
    Poster(f32),
    /// Scenes of this width.
    Scene(f32),
}

impl Size {
    /// Width and height.
    fn picture(self) -> (f32, f32) {
        match self {
            Self::Poster(w) => (w, (w * 1.5).round()),
            Self::Scene(w) => (w, (w * 0.5625).round()),
        }
    }

    pub(super) fn height(self) -> f32 {
        self.picture().1 + UNDER
    }
}

pub(super) struct Line<'a> {
    pub id: &'static str,
    pub name: String,
    pub titles: &'a [usize],
    pub size: Size,
    /// Where all of them are.
    pub all: Option<All>,
}

pub(super) enum All {
    Wall(Only),
    History,
}

impl Screen {
    pub(super) fn line(&self, line: Line, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Line { id, name, titles, size, all } = line;
        let (w, _) = size.picture();
        let head = self.line_head(id, name, titles.len(), w, all, cx);
        let strip = self.strip(id, titles.len(), w, size.height(), window, cx, |this, k, window, cx| {
            this.picture_of(id, titles[k], k, size, window, cx)
        });
        div().child(head).child(strip).into_any_element()
    }

    /// The name of a line, the way to all of it, and arrows when it does not fit.
    pub(super) fn line_head(
        &self,
        id: &'static str,
        name: String,
        count: usize,
        width: f32,
        all: Option<All>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let fg = theme(cx).fg;
        let max = self.line_max(count, width);
        let at = self.lines.get(id).copied().unwrap_or(0.).min(max);
        let page = ((self.motion.frame.content() / (width + GAP)) as usize).max(1) as f32 * (width + GAP);
        let arrow = |icon: &'static str, by: f32, off: bool, name: &str, cx: &mut Context<Self>| {
            Button::new(gpui::SharedString::from(format!("{id}-{icon}")), Look::Bare)
                .small()
                .icon(icon)
                .name(name.to_owned())
                .disabled(off)
                .on_click(cx.listener(move |this, _, _, cx| this.scroll_line(id, by, max, cx)))
        };
        div()
            .h(px(HEAD))
            .pb(px(8.))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(div().section().text_color(fg).truncate().child(name))
            .children(all.map(|all| {
                let label = match all {
                    All::Wall(_) => tr("Tout voir", "See all"),
                    All::History => tr("Historique", "History"),
                };
                Button::new(gpui::SharedString::from(format!("{id}-all")), Look::Bare).small().label(label).on_click(
                    cx.listener(move |this, _, window, cx| match &all {
                        All::Wall(only) => this.open_wall(only.clone(), window, cx),
                        All::History => this.open_dated(Page::History, window, cx),
                    }),
                )
            }))
            .child(div().flex_1())
            .when(max > 0., |d| {
                d.child(arrow("left", -page, at <= 0., tr("Avant", "Back"), cx)).child(arrow(
                    "right",
                    page,
                    at >= max,
                    tr("Suite", "More"),
                    cx,
                ))
            })
    }

    fn line_max(&self, count: usize, width: f32) -> f32 {
        (count as f32 * (width + GAP) - GAP - self.motion.frame.content()).max(0.)
    }

    fn scroll_line(&mut self, id: &'static str, by: f32, max: f32, cx: &mut Context<Self>) {
        let at = self.lines.entry(id).or_default();
        *at = (*at + by).clamp(0., max);
        cx.notify();
    }

    /// `count` things of the same width on one line. Only those that show are built.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn strip(
        &self,
        id: &'static str,
        count: usize,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
        mut build: impl FnMut(&Self, usize, &mut Window, &mut Context<Self>) -> AnyElement,
    ) -> gpui::AnyElement {
        let (step, max) = (width + GAP, self.line_max(count, width));
        // It runs under the edge of the window: that is what says that there is more.
        let room = self.motion.frame.content() + RIGHT;
        let goal = self.lines.get(id).copied().unwrap_or(0.).min(max);
        let at = use_spring((id, usize::MAX), goal, Tune::SCROLL, window, cx);
        let at = self.motion.on_pixels(at);
        let first = ((at - BLEED) / step).floor().max(0.) as usize;
        let last = (((at + room) / step).ceil() as usize).min(count);
        let things = (first..last.max(first)).map(|k| {
            let thing = build(self, k, window, cx);
            div().absolute().left(px(BLEED + k as f32 * step - at)).top(px(BLEED)).child(thing)
        });
        let things: Vec<_> = things.collect();
        div()
            .id(id)
            .relative()
            .ml(px(-BLEED))
            .mt(px(-BLEED))
            .w(px(BLEED + room))
            .h(px(BLEED + height))
            .overflow_hidden()
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(40.));
                if delta.x.abs() > delta.y.abs() {
                    cx.stop_propagation();
                    this.scroll_line(id, -f32::from(delta.x), max, cx);
                }
            }))
            .children(things)
            .into_any_element()
    }

    /// The poster of a title, or a scene of it, with its name. A click opens its page. `k` is its place in the line.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn picture_of(
        &self,
        group: &'static str,
        title: usize,
        k: usize,
        size: Size,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(film) = self.library.titles.get(title) else { return div().into_any_element() };
        let t = theme(cx);
        let (w, h) = size.picture();
        let wide = matches!(size, Size::Scene(_));
        let image = if wide { still(film) } else { film.poster.as_ref() };
        // Decoded at the size of the title page: it is there when the poster leaves for it.
        let decoded = if wide { (w, h) } else { super::posters::DECODED };
        let image = image.and_then(|a| art::get(a, decoded.0, decoded.1, window, cx));
        let missing = image.is_none();
        let hovered = window.use_keyed_state((group, title * 2), cx, |_, _| false);
        let goal = if *hovered.read(cx) { GROWN } else { 1. };
        if goal > 1. {
            self.expect(title, window, cx);
        }
        let grown = use_spring((group, title * 2 + 1), goal, Tune::PANEL, window, cx);
        let seen = window.use_keyed_state((group, title), cx, |_, _| Rc::new(Cell::new([0.; 4])));
        let seen = seen.read(cx).clone();
        let away = self.offline && !film.here;
        let mut tile = Tile::new([0., 0., w, h], tile_radius(wide), image);
        tile.progress = film.progress;
        tile.bar = (10., 4.);
        tile.opacity = if away { 0.28 } else { 1. };
        let note = if wide { scene_note(film) } else { data::under(film) };
        let caption = |text: String, size: f32, top: f32, color: gpui::Rgba| Caption {
            text: text.into(),
            size,
            width: w + 4.,
            at: (0., h + top),
            color: Hsla::from(color),
        };
        tile.captions.push(caption(film.title.clone(), 13.5, 9., t.fg));
        tile.captions.push(caption(note, 12.5, 28., t.muted));
        let place = seen.clone();
        let leave = seen.clone();
        let act = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            if !wide {
                this.motion.lift_off(title, leave.get());
            }
            this.open_title(title, window, cx);
        };
        let spot = self.spot((group, title), tile_radius(wide), Some((k, w + GAP)), cx, act);
        div()
            .id((group, title))
            .debug_selector(|| format!("{group}-{title}"))
            .role(gpui::accesskit::Role::Button)
            .aria_label(film.title.clone())
            .relative()
            .w(px(w))
            .h(px(h + UNDER - BLEED))
            .cursor_pointer()
            .on_hover(move |on, _, cx| {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *on;
                    cx.notify();
                })
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.dragged() {
                    return;
                }
                if !wide {
                    this.motion.lift_off(title, place.get());
                }
                this.open_title(title, window, cx);
            }))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_quick(title, event.position, window, cx);
                }),
            )
            .child(tile.draw_within(grown, seen, &t))
            .child(div().absolute().top_0().left_0().w(px(w)).h(px(h)).child(spot))
            // Without artwork the title says what it is.
            .when(missing && !wide, |d| {
                let name = div().absolute().top_0().left_0().w(px(w)).h(px(h)).p(px(12.));
                d.child(name.medium(14.).text_color(t.muted).child(Paragraph::new(film.title.clone(), w - 24.)))
            })
            .into_any_element()
    }
}

fn tile_radius(wide: bool) -> f32 {
    if wide { 13. } else { 11. }
}

fn scene_note(film: &Title) -> String {
    match film.progress {
        p if p > 0. && film.is_series() && film.next.is_none() => tr("Épisode en cours", "Episode in progress").into(),
        p if p > 0. => data::left(film),
        // Its next episode was not started.
        _ if film.next.is_some() => data::left(film),
        _ if film.is_series() => data::under(film),
        _ => data::ends(film.minutes),
    }
}

/// The scene where the film was left, or one from its middle.
fn still(film: &Title) -> Option<&Art> {
    let at = if film.progress > 0. { film.progress } else { 0.45 };
    let near = |s: &&library::Scene| ((s.at - at).abs() * 1000.) as u32;
    film.scenes.iter().min_by_key(near).map(|s| &s.image).or(film.backdrop.as_ref())
}
