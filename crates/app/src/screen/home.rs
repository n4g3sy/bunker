//! The home page of the drawer.

use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, IntoElement, Window, div, px};
use library::Art;
use ui::theme::{Type, theme};
use ui::{Button, Look, art};

use super::Screen;
use super::shelves::{All, Line, Size};
use crate::asked::Request;
use crate::data::{Home, Soon};
use crate::i18n::{count, tr};
use crate::layout::{Frame, LEFT};
use crate::state::Page;

/// Top of each section, in the page. An empty one is not shown and takes no room.
#[derive(Default)]
pub struct Sections {
    pub resume: Option<f32>,
    pub recent: Option<f32>,
    pub lists: Option<f32>,
    pub short: Option<f32>,
    pub wanted: Option<f32>,
    pub collections: Option<f32>,
    /// Top of the posters of `recent`.
    pub recent_top: f32,
    pub height: f32,
}

const FIRST: f32 = 30.;
const ROW: f32 = 68.;
const LISTED: usize = 3;
/// Cards: distance between two, and width.
const WIDE: (f32, f32) = (329., 313.);
const SMALL: f32 = 248.;
const WANTED: f32 = 144.;

pub fn sections(home: &Home, _: Frame) -> Sections {
    let mut y = FIRST;
    let mut take = |show: bool, height: f32| {
        show.then(|| {
            let top = y;
            y += height;
            top
        })
    };
    let rows = home.waiting().len().max(home.soon.len()).min(LISTED);
    let resume = take(!home.resume.is_empty(), 292.);
    let recent = take(!home.recent.is_empty(), 306.);
    let lists = take(rows > 0, 80. + ROW * rows as f32);
    let short = take(!home.short.is_empty(), 272.);
    let wanted = take(!home.wanted.is_empty(), 38. + Size::Poster(WANTED).height() + 34.);
    let collections = take(!home.collections.is_empty(), 282.);
    Sections { resume, recent, lists, short, wanted, collections, recent_top: recent.unwrap_or(0.) + 36., height: y }
}

impl Screen {
    pub(super) fn home_page(
        &self,
        opacity: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let f = self.motion.frame;
        let s = sections(&self.home, f);
        let fg = theme(cx).fg;
        let mut line = 0;
        let reduced = cx.reduce_motion();
        // Each block comes in a little after the one before.
        let mut block = |x: f32, y: f32, content: AnyElement| {
            let e = if reduced { 1. } else { self.page_in.at(line + 2, 18, 620) };
            line += 1;
            div().absolute().left(px(x)).top(px(y + 26. * (1. - e))).opacity(e).child(content).into_any_element()
        };
        let heading =
            |text: &str| div().section().text_color(fg).whitespace_nowrap().child(text.to_owned()).into_any_element();
        let mut out = Vec::new();
        if let Some(y) = s.resume {
            let name = tr("Reprendre", "Continue").to_owned();
            let (titles, size) = (&self.home.resume, Size::Scene(WIDE.1));
            let line = Line { id: "resume", name, titles, size, all: Some(All::History) };
            out.push(block(0., y - 6., self.line(line, window, cx)));
        }
        if let Some(y) = s.recent {
            out.push(block(0., y, heading(tr("Ajoutés récemment", "Recently added"))));
        }
        if let Some(y) = s.lists {
            let half = (f.content() - 60.) / 2.;
            // What is alone starts on the left.
            let right = if self.home.waiting().is_empty() { 0. } else { half + 60. };
            if !self.home.waiting().is_empty() {
                out.push(block(0., y, heading(tr("Tes demandes", "Your requests"))));
                let rows = self.home.waiting().iter().take(LISTED).enumerate();
                let last = self.home.waiting().len().min(LISTED) - 1;
                let rows = rows
                    .map(|(i, r)| self.request_line(("request", i), r, i == last, false, window, cx))
                    .collect::<Vec<_>>();
                out.push(block(0., y + 32., div().w(px(half)).children(rows).into_any_element()));
            }
            if !self.home.soon.is_empty() {
                let all = Button::new("soon-all", Look::Bare)
                    .small()
                    .label(tr("Tout voir", "See all"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_dated(Page::Calendar, window, cx)));
                let name = heading(tr("Bientôt", "Coming soon"));
                // The button is taller than the name: its middle is the one of the name.
                let head = div().h(px(25.)).flex().items_center().gap(px(4.)).child(name).child(all);
                out.push(block(right, y, head.into_any_element()));
                let last = self.home.soon.len().min(LISTED) - 1;
                let rows = self.home.soon.iter().take(LISTED).enumerate();
                let rows = rows
                    .map(|(i, r)| self.opens(("soon", i), r.title, self.soon_row(r, i == last, window, cx), cx))
                    .collect::<Vec<_>>();
                out.push(block(right, y + 32., div().w(px(half)).children(rows).into_any_element()));
            }
        }
        if let Some(y) = s.short {
            let name = tr("Moins de 1 h 45, pour ce soir", "Under 1h 45m, for tonight").to_owned();
            let line = Line { id: "short", name, titles: &self.home.short, size: Size::Scene(SMALL), all: None };
            out.push(block(0., y - 6., self.line(line, window, cx)));
        }
        if let Some(y) = s.wanted {
            let name = tr("À voir", "Watchlist").to_owned();
            let line = Line { id: "to-see", name, titles: &self.home.wanted, size: Size::Poster(WANTED), all: None };
            out.push(block(0., y - 6., self.line(line, window, cx)));
        }
        if let Some(y) = s.collections {
            out.push(block(0., y, heading(tr("Collections", "Collections"))));
            for (i, c) in self.home.collections.iter().take(f.cards(WIDE.0)).enumerate() {
                let t = theme(cx);
                let posters = c.titles.iter().take(3).map(|&title| {
                    let image =
                        self.library.titles[title].poster.as_ref().and_then(|a| art::get(a, 200., 300., window, cx));
                    div().w(px(101.)).h(px(151.)).child(art::cover(image, 9., &t))
                });
                let films = c.titles.iter().all(|&title| !self.library.titles[title].is_series());
                let card = div()
                    .id(("collection-card", i))
                    .debug_selector(|| format!("collection-card-{i}"))
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(c.name.clone())
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.dragged() {
                            this.open_collection(i, window, cx);
                        }
                    }))
                    .w(px(WIDE.1))
                    .child(div().relative().w_full().flex().gap(px(5.)).children(posters.collect::<Vec<_>>()).child(
                        self.spot(("collection", i), 9., None, cx, move |this, window, cx| {
                            this.open_collection(i, window, cx);
                        }),
                    ))
                    .child(div().mt(px(10.)).medium(14.5).text_color(t.fg).truncate().child(c.name.clone()))
                    .child(div().body(13.5).text_color(t.muted).child(count(
                        c.titles.len(),
                        if films { ("film", "movie") } else { ("titre", "title") },
                        if films { ("films", "movies") } else { ("titres", "titles") },
                    )));
                out.push(block(i as f32 * WIDE.0, y + 38., card.into_any_element()));
            }
        }
        div()
            .absolute()
            .left(px(LEFT))
            .top(px(-self.motion.scroll()))
            .w(px(f.content()))
            .h(px(s.height))
            .opacity(opacity)
            .children(out)
    }

    fn row_of(&self, art: Option<&Art>, last: bool, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let t = theme(cx);
        let image = art.and_then(|a| art::get(a, 200., 300., window, cx));
        div()
            .relative()
            .flex()
            .items_center()
            .gap(px(14.))
            .h(px(ROW))
            .w_full()
            .when(!last, |d| d.border_b_1().border_color(t.line))
            .child(div().flex_none().w(px(36.)).h(px(54.)).child(art::cover(image, 6., &t)))
    }

    pub(super) fn request_row(&self, r: &Request, last: bool, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let t = theme(cx);
        self.row_of(r.art.as_ref(), last, window, cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium(14.5).text_color(t.fg).truncate().child(r.name.clone()))
                    .child(div().body(14.5).text_color(t.muted).truncate().child(r.status.clone()))
                    .children(r.done.map(|done| {
                        div()
                            .mt(px(8.))
                            .h(px(4.))
                            .w(px(240.))
                            .rounded(px(2.))
                            .bg(t.tile)
                            .child(div().h_full().w(gpui::relative(done.clamp(0., 1.))).rounded(px(2.)).bg(t.fg))
                    })),
            )
            .children(r.done.map(|done| {
                div()
                    .mono(12.5)
                    .font_weight(FontWeight::NORMAL)
                    .text_color(t.muted)
                    .child(format!("{:.0} %", done * 100.))
            }))
    }

    fn soon_row(&self, r: &Soon, last: bool, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let t = theme(cx);
        self.row_of(r.art.as_ref(), last, window, cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium(14.5).text_color(t.fg).truncate().child(r.name.clone()))
                    .child(div().body(14.5).text_color(t.muted).truncate().child(r.note.clone())),
            )
            .child(div().flex_none().body(14.5).text_color(t.muted).child(r.date.clone()))
    }

    /// A row that opens the page of its title, when the library has it.
    pub(super) fn opens(
        &self,
        id: (&'static str, usize),
        title: Option<usize>,
        row: gpui::Div,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(title) = title else { return row.into_any_element() };
        let spot = self.spot(id, 8., None, cx, move |this, window, cx| this.open_title(title, window, cx));
        row.id(id)
            .cursor_pointer()
            .child(spot)
            .on_click(cx.listener(move |this, _, window, cx| {
                if !this.dragged() {
                    this.open_title(title, window, cx);
                }
            }))
            .into_any_element()
    }
}
