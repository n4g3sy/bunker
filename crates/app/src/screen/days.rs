//! Pages by day, the calendar and the history: under the name of each day, its pictures.

use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, MouseButton, MouseDownEvent, ScrollHandle, Window, div, point, px, rgba};
use jiff::Span;
use jiff::civil::Date;
use ui::theme::{Type, theme};
use ui::{art, night, night::film};

use super::Screen;
use super::front::{EDGE, Shown};
use super::posters::DECODED;
use crate::diary::{Day, Thing, day_date, day_name, month_name, short_day};
use crate::i18n::tr;
use crate::live::look::{line, press, square};
use crate::state::{Page, View};

/// The least width of a picture, its height, and what is written under it.
const POSTER: (f32, f32, f32) = (149., 211., 74.);
const SCENE: (f32, f32, f32) = (230., 136., 56.);
const GAP: f32 = 16.;
const DAY_HEAD: f32 = 50.;
const BETWEEN: f32 = 20.;

/// From this width the calendar has the seven days of a week next to one another.
const WEEK: f32 = 900.;
const CELL_GAP: f32 = 10.;
const CELL_PAD: f32 = 10.;
const CELL_HEAD: f32 = 44.;
/// A thing in such a day: its height, and the size of its picture.
const ENTRY: f32 = 74.;
const STAMP: (f32, f32) = (42., 63.);

/// The group of these pictures, for the arrows.
pub(super) const DAY: &str = "day";

#[derive(Default)]
pub(super) struct Days {
    pub list: Vec<Day>,
    pub scroll: ScrollHandle,
    /// The day that goes to the top once it is there.
    pub aim: Option<Date>,
}

impl Days {
    pub fn things(&self) -> impl Iterator<Item = &Thing> {
        self.list.iter().flat_map(|day| &day.things)
    }

    pub fn thing(&self, k: usize) -> Option<&Thing> {
        self.things().nth(k)
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.list.iter().map(|day| day.things.len()).sum()
    }

    pub fn top(&self) {
        self.scroll.set_offset(point(px(0.), px(0.)));
    }
}

impl Screen {
    pub(super) fn days(&self, page: Page) -> &Days {
        if page == Page::Calendar { &self.calendar.days } else { &self.history.days }
    }

    /// Opens the calendar or the history over where the user is.
    pub(super) fn open_dated(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragged() {
            return;
        }
        let there = self.state.view == View::Home && self.state.open && self.state.page == page;
        if !there {
            self.state.open_over(page);
        }
        window.focus(&self.focus, cx);
        self.spots.leave();
        self.days(page).top();
        match page {
            Page::Calendar => self.enter_calendar(cx),
            _ => self.enter_history(cx),
        }
        self.changed(cx);
    }

    /// The title of a picture of the open page.
    pub(super) fn dated_title(&self, k: usize) -> Option<usize> {
        self.days(self.state.page).thing(k)?.title
    }

    fn open_thing(&mut self, k: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thing) = self.days(self.state.page).thing(k).cloned() else { return };
        let Some(title) = thing.title else { return };
        self.stand_on(Some((DAY, k)));
        self.open_title(title, window, cx);
        if let Some((season, episode)) = thing.episode {
            self.show_episode(season, episode, cx);
        }
    }

    /// Over the days: the name of the page, what it holds, and what changes it.
    pub(super) fn dated_head(
        &self,
        name: &'static str,
        note: String,
        buttons: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The calendar is in the menu. The history is reached from the home page.
        let back = (self.state.page == Page::History).then(|| {
            let color = (night::card(), night::raised(), night::ink());
            square("leave", tr("Retour", "Back"), "left", 42., color)
                .on_click(cx.listener(|this, _, _, cx| this.back_up(cx)))
        });
        div()
            .flex_none()
            .px(px(EDGE))
            .pt(px(8.))
            .pb(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .children(back)
            .child(div().flex_none().heading(28., "Geist T25").child(name))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .pl(px(6.))
                    .pt(px(6.))
                    .body(14.)
                    .text_color(night::muted())
                    .child(note),
            )
            .children(buttons)
            .into_any_element()
    }

    /// `empty` is what the page says when there is nothing in it.
    pub(super) fn dated_page(
        &mut self,
        room: f32,
        head: AnyElement,
        empty: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = self.state.page;
        if page == Page::Calendar && room >= WEEK && !self.calendar.days.list.is_empty() {
            return self.weeks(room, head, window, cx);
        }
        let wide = page == Page::History;
        let (least, height, words) = if wide { SCENE } else { POSTER };
        let columns = (((room + GAP) / (least + GAP)) as usize).max(1);
        // Scenes fill the line, posters keep their shape.
        let width = if wide { ((room + GAP) / columns as f32 - GAP).floor() } else { least };
        let row = height + words;
        let tall = |day: &Day| DAY_HEAD + day.things.len().div_ceil(columns) as f32 * row + BETWEEN;
        let all = if wide { &mut self.history.days } else { &mut self.calendar.days };
        // It waits for the days.
        let aim = if all.list.is_empty() { &mut None } else { &mut all.aim };
        let known = aim.take();
        let days = self.days(page);
        if let Some(date) = known {
            let before: f32 = days.list.iter().take_while(|day| day.date < date).map(tall).sum();
            days.scroll.set_offset(point(px(0.), px(-before)));
        }
        let shown = Shown::new(&days.scroll, window);
        let today = jiff::Zoned::now().date();
        let (mut top, mut first) = (0., 0);
        let mut parts = Vec::new();
        for day in &days.list {
            let whole = tall(day);
            // Far from what shows, only its room is kept.
            let part = div().flex_none().w(px(room)).h(px(whole));
            let part = if shown.near(top, whole) {
                let name = div()
                    .h(px(DAY_HEAD))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().heading(20., "Geist T18").text_color(night::ink()).child(day_name(day.date, today)))
                    .child(div().pt(px(3.)).body(14.).text_color(night::muted()).child(day_date(day.date, today)))
                    .when(day.date == today, |d| {
                        d.child(div().mt(px(3.)).size(px(7.)).rounded_full().bg(night::accent()))
                    });
                let lines = day.things.chunks(columns).enumerate().map(|(n, things)| {
                    let near = shown.near(top + DAY_HEAD + n as f32 * row, row);
                    let things = things.iter().enumerate();
                    let things =
                        things.map(|(i, one)| self.thing(first + n * columns + i, one, (width, height), window, cx));
                    let things: Vec<_> = if near { things.collect() } else { Vec::new() };
                    div().h(px(row)).flex().gap(px(GAP)).children(things)
                });
                part.child(name).children(lines.collect::<Vec<_>>())
            } else {
                part
            };
            parts.push(part);
            top += whole;
            first += day.things.len();
        }
        let empty = days.list.is_empty().then(|| div().pt(px(12.)).body(15.).text_color(night::muted()).child(empty));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(head)
            .child(
                div()
                    .id("days")
                    .track_scroll(&days.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(EDGE))
                    .pb(px(40.))
                    .flex()
                    .flex_col()
                    .children(empty)
                    .children(parts),
            )
            .into_any_element()
    }

    /// The weeks of the calendar, one under the other.
    fn weeks(&self, room: f32, head: AnyElement, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let days = &self.calendar.days;
        let width = ((room - 6. * CELL_GAP) / 7.).floor();
        let mut weeks = Vec::new();
        for week in 0..4 {
            let dates = (0..7).map(|k| self.calendar.start.saturating_add(Span::new().days(week * 7 + k)));
            let cells: Vec<_> = dates
                .map(|date| {
                    let before = days.list.iter().take_while(|day| day.date < date).map(|day| day.things.len()).sum();
                    let day = days.list.iter().find(|day| day.date == date);
                    self.cell(date, before, day.map_or(&[], |day| &day.things), width, window, cx)
                })
                .collect();
            weeks.push(div().flex_none().flex().gap(px(CELL_GAP)).children(cells));
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(head)
            .child(
                div()
                    .id("weeks")
                    .track_scroll(&days.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(EDGE))
                    .pt(px(6.))
                    .pb(px(40.))
                    .flex()
                    .flex_col()
                    .gap(px(CELL_GAP))
                    .children(weeks),
            )
            .into_any_element()
    }

    /// One day of the calendar. `first` is the number of its first thing.
    fn cell(
        &self,
        date: Date,
        first: usize,
        things: &[Thing],
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let today = jiff::Zoned::now().date();
        let (now, past) = (date == today, date < today);
        let number = div()
            .min_w(px(28.))
            .h(px(28.))
            .px(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(14.))
            .when(now, |d| d.bg(night::accent()))
            .medium(15.)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(match now {
                true => night::on_accent(),
                false if past => night::muted(),
                false => night::ink(),
            })
            .child(date.day().to_string());
        // The month is said where it starts, and on the first day of the page.
        let month = (date.day() == 1 || date == self.calendar.start).then(|| month_name(date));
        let name = div()
            .h(px(CELL_HEAD - CELL_PAD))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().body(13.).text_color(night::muted()).child(short_day(date)))
            .child(number)
            .children(month.map(|m| div().min_w_0().truncate().body(13.).text_color(night::muted()).child(m)));
        let entries: Vec<_> = things
            .iter()
            .enumerate()
            .map(|(i, thing)| self.entry(first + i, thing, width - 2. * CELL_PAD, window, cx))
            .collect();
        div()
            .flex_none()
            .w(px(width))
            .min_h(px(CELL_HEAD + ENTRY + CELL_PAD))
            .p(px(CELL_PAD))
            .rounded(px(16.))
            .bg(night::card())
            .when(past, |d| d.opacity(0.6))
            .child(name)
            .children(entries)
            .into_any_element()
    }

    fn entry(&self, k: usize, thing: &Thing, width: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let image = thing.art.as_ref().and_then(|a| art::get(a, DECODED.0, DECODED.1, window, cx));
        let picture = div().flex_none().w(px(STAMP.0)).h(px(STAMP.1)).child(art::cover(image, 7., &theme(cx)));
        let note =
            |text: String| div().body(12.).line_height(px(15.)).text_color(night::muted()).truncate().child(text);
        let words = div()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .medium(13.)
                    .line_height(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(night::ink())
                    .line_clamp(2)
                    .text_ellipsis()
                    .child(thing.name.clone()),
            )
            .child(note(thing.short.clone()))
            .children((!thing.time.is_empty()).then(|| note(thing.time.clone())));
        let row = |d: gpui::Div| d.w(px(width)).h(px(ENTRY)).py(px(5.)).flex().items_center().gap(px(9.));
        let Some(title) = thing.title else {
            return row(div()).child(picture).child(words).into_any_element();
        };
        let open = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| this.open_thing(k, window, cx);
        press((DAY, k), format!("{}, {}", thing.name, thing.note))
            .relative()
            .rounded(px(9.))
            .hover(|s| s.bg(night::raised()))
            .child(row(div()).child(picture).child(words))
            .child(self.spot((DAY, k), 9., None, cx, open))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_quick(title, ui::frame::inside(event.position, window), window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| open(this, window, cx)))
            .into_any_element()
    }

    fn thing(
        &self,
        k: usize,
        thing: &Thing,
        (w, h): (f32, f32),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let wide = self.state.page == Page::History;
        let decoded = if wide { (320., 180.) } else { DECODED };
        let image = thing.art.as_ref().and_then(|a| art::get(a, decoded.0, decoded.1, window, cx));
        // Without artwork the title says what it is.
        let name = image.is_none().then(|| {
            let name = div().absolute().inset_0().p(px(12.)).overflow_hidden().medium(14.);
            name.text_color(night::faint()).child(thing.name.clone())
        });
        let here = thing.title.and_then(|title| self.library.titles.get(title)).is_some_and(|film| film.here);
        let notes = match (wide, thing.time.is_empty()) {
            (true, _) => vec![format!("{}, {}", thing.note, thing.time)],
            (false, true) => vec![thing.note.clone()],
            (false, false) => vec![thing.note.clone(), thing.time.clone()],
        };
        let picture = div().relative().w(px(w)).h(px(h)).child(art::cover(image, 14., &theme(cx))).children(name).when(
            thing.progress > 0.,
            |d| {
                let share = line(thing.progress, 4., film::track(), film::ink());
                d.child(div().absolute().left(px(10.)).right(px(10.)).bottom(px(10.)).child(share))
            },
        );
        let words = div()
            .pt(px(9.))
            .child(
                div()
                    .medium(14.)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(night::ink())
                    .truncate()
                    .child(thing.name.clone()),
            )
            .children(notes.into_iter().map(|n| div().body(13.).text_color(night::muted()).truncate().child(n)));
        let label = format!("{}, {}", thing.name, thing.note);
        // What the library does not have cannot be opened.
        let Some(title) = thing.title else {
            return div().flex_none().w(px(w)).child(picture).child(words).into_any_element();
        };
        let open = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| this.open_thing(k, window, cx);
        let shine = div().absolute().inset_0().rounded(px(14.)).invisible().bg(rgba(0xffffff1a));
        press((DAY, k), label)
            .w(px(w))
            .rounded(px(14.))
            .group("thing")
            .when(wide && self.offline && !here, |d| d.opacity(0.35))
            .child(picture.child(shine.group_hover("thing", |s| s.visible())).child(self.spot(
                (DAY, k),
                14.,
                None,
                cx,
                open,
            )))
            .child(words)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_quick(title, ui::frame::inside(event.position, window), window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| open(this, window, cx)))
            .into_any_element()
    }
}
