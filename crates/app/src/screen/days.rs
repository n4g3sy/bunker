//! Pages by day, the calendar and the history: pictures that follow one another, each day under its own line.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, IntoElement, Window, div, px};
use ui::anim::{Entrance, use_spring};
use ui::spring::Tune;
use ui::theme::{Type, theme};
use ui::{Button, Caption, Look, Tile, art};

use super::Screen;
use crate::diary::{Day, Thing, day_date, day_name};
use crate::i18n::tr;
use crate::layout::{DATED_HEAD, Dated, Frame, LEFT, OPEN_TOP, Print, RIGHT};
use crate::state::{Page, View};

const GROWN: f32 = 1.035;
/// How far new days come from, down for a page that opens, sideways for other weeks.
const RISE: f32 = 26.;
const SLIDE: f32 = 70.;

#[derive(Default)]
pub(super) struct Days {
    pub list: Vec<Day>,
    places: Dated,
    print: Print,
    frame: Option<Frame>,
    /// Since when these days are on screen, and the side they came from.
    came: Option<(Entrance, f32)>,
}

impl Days {
    pub fn new(print: Print) -> Self {
        Self { print, ..Default::default() }
    }

    /// Other days, or the same ones read again. Returns where the picture number `at` went.
    pub fn set(&mut self, list: Vec<Day>, at: Option<usize>) -> Option<usize> {
        let id = at.and_then(|k| self.thing(k)).map(|t| t.id.clone());
        (self.list, self.frame) = (list, None);
        id.and_then(|id| self.things().position(|t| t.id == id))
    }

    pub fn enter(&mut self, side: f32) {
        self.came = Some((Entrance::now(), side));
    }

    /// The days that were waited for are there.
    pub fn arrived(&mut self) {
        self.enter(self.came.map_or(0., |(_, side)| side));
    }

    pub fn entering(&self) -> bool {
        self.came.is_some_and(|(since, _)| !since.done(1200))
    }

    /// Follows the size of the window.
    pub fn arrange(&mut self, f: Frame) {
        if self.frame != Some(f) {
            let counts: Vec<usize> = self.list.iter().map(|day| day.things.len()).collect();
            (self.places, self.frame) = (Dated::new(&counts, self.print, f), Some(f));
        }
    }

    pub fn things(&self) -> impl Iterator<Item = &Thing> {
        self.list.iter().flat_map(|day| &day.things)
    }

    pub fn thing(&self, k: usize) -> Option<&Thing> {
        self.things().nth(k)
    }

    pub fn count(&self) -> usize {
        self.list.iter().map(|day| day.things.len()).sum()
    }

    pub fn max(&self, f: Frame) -> f32 {
        self.places.max(f)
    }
}

impl Screen {
    pub(super) fn days(&self, page: Page) -> &Days {
        if page == Page::Calendar { &self.calendar.days } else { &self.history.days }
    }

    pub(super) fn arrange_days(&mut self) {
        let f = self.motion.frame;
        self.calendar.days.arrange(f);
        self.history.days.arrange(f);
        if self.state.page.is_dated() && self.state.view == View::Home {
            self.state.sy = self.state.sy.min(self.days(self.state.page).max(f));
        }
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
        match page {
            Page::Calendar => self.enter_calendar(cx),
            _ => self.enter_history(cx),
        }
        self.changed(cx);
    }

    /// The keys of these pages.
    pub(super) fn days_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let page = self.state.page;
        let days = self.days(page);
        let (at, count) = (self.state.at.filter(|&k| k < days.count()), days.count());
        let to = match (key, at) {
            ("pageup" | "pagedown", _) if page == Page::Calendar => {
                return self.turn_weeks(if key == "pagedown" { 1 } else { -1 }, None, cx);
            }
            ("pageup" | "pagedown", _) => {
                let screen = self.motion.frame.h - OPEN_TOP - DATED_HEAD;
                return self.scroll_by(if key == "pagedown" { screen } else { -screen }, cx);
            }
            ("enter", Some(k)) => return self.open_thing(k, None, window, cx),
            ("enter", None) => return,
            // One step back from the first line, as from a wall.
            ("up", None) if self.state.sy <= 0. => return self.back_up(cx),
            ("left" | "right", _) if count == 0 && page == Page::Calendar => {
                return self.turn_weeks(if key == "right" { 1 } else { -1 }, Some(key == "right"), cx);
            }
            (_, None) => self.first_thing(),
            ("right", Some(k)) if k + 1 == count && page == Page::Calendar => {
                return self.turn_weeks(1, Some(true), cx);
            }
            ("left", Some(0)) if page == Page::Calendar => return self.turn_weeks(-1, Some(false), cx),
            ("right", Some(k)) => k + 1,
            ("left", Some(k)) => k.saturating_sub(1),
            ("down", Some(k)) => days.places.next_line(k, true).unwrap_or(k),
            (_, Some(k)) => match days.places.next_line(k, false) {
                Some(above) => above,
                None => {
                    (self.state.at, self.state.sy) = (None, 0.);
                    return self.changed(cx);
                }
            },
        };
        self.lift_thing(to, cx);
    }

    /// Where the arrows start: today in the calendar, the last thing watched in the history, or what shows.
    fn first_thing(&self) -> usize {
        let days = self.days(self.state.page);
        let seen = days.places.visible(self.state.sy, self.motion.frame);
        if self.state.page == Page::History || self.state.sy > 0. {
            return seen.start;
        }
        let today = jiff::Zoned::now().date();
        let before = days.list.iter().take_while(|day| day.date < today);
        let first: usize = before.map(|day| day.things.len()).sum();
        if first < days.count() { first } else { 0 }
    }

    pub(super) fn lift_thing(&mut self, k: usize, cx: &mut Context<Self>) {
        self.arrange_days();
        let days = self.days(self.state.page);
        let k = k.min(days.count().saturating_sub(1));
        let to = days.places.follow(self.state.sy, k, self.motion.frame);
        (self.state.at, self.state.sy) = (Some(k), to);
        self.changed(cx);
    }

    /// The title of the picture that stands out, and where it is in the window.
    pub(super) fn lifted(&self) -> Option<(usize, gpui::Point<gpui::Pixels>)> {
        let (k, days) = (self.state.at?, self.days(self.state.page));
        let ((x, y), (w, h)) = (days.places.place(k), days.places.picture());
        let top = OPEN_TOP + DATED_HEAD - self.motion.scroll();
        Some((days.thing(k)?.title?, gpui::point(px(LEFT + x + w * 0.5), px(top + y + h * 0.4))))
    }

    /// `from` is where the picture is, when it goes to the page of its title.
    fn open_thing(&mut self, k: usize, from: Option<[f32; 4]>, window: &mut Window, cx: &mut Context<Self>) {
        let page = self.state.page;
        let Some(thing) = self.days(page).thing(k).cloned() else { return };
        let Some(title) = thing.title else { return };
        self.state.at = Some(k);
        if let Some(from) = from.filter(|_| page == Page::Calendar) {
            self.motion.lift_off(title, from);
        }
        self.open_title(title, window, cx);
        if let Some((season, episode)) = thing.episode {
            self.show_episode(season, episode, cx);
        }
    }

    /// `empty` is what the page says when there is nothing in it.
    pub(super) fn dated_page(
        &self,
        opacity: f32,
        head: AnyElement,
        empty: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx);
        let page = self.shown;
        let days = self.days(page);
        let scroll = self.motion.scroll();
        let seen = days.places.visible(scroll, self.motion.frame);
        let reduced = cx.reduce_motion();
        let top = days.places.line(seen.start);
        // Line after line, whether the page opens or its days change.
        let enter = |k: usize| {
            let line = days.places.line(k) - top;
            let opened = self.page_in.at(line + 1, 40, 620);
            let (came, side) = days.came.map_or((1., 0.), |(since, side)| (since.at(line, 40, 560), side));
            match reduced {
                true => (0., 0., 1.),
                false if side != 0. => (side * SLIDE * (1. - came), 0., came.min(opened)),
                false => (0., RISE * (1. - came.min(opened)), came.min(opened)),
            }
        };
        let today = jiff::Zoned::now().date();
        let mut parts: Vec<AnyElement> = Vec::new();
        let first = seen.start;
        for (run, x, y, w) in days.places.runs(seen.clone()) {
            let Some(day) = days.list.get(run.day) else { continue };
            let (dx, dy, e) = enter(run.first);
            let now = day.date == today;
            let over = div()
                .absolute()
                .left(px(x + dx))
                .top(px(y - scroll + dy))
                .w(px(w))
                .opacity(e)
                .child(div().h(px(1.)).bg(if now { t.fg } else { t.line }));
            // On its second line a day is only recalled.
            let color = if run.more { t.muted } else { t.fg };
            let named = over
                .child(div().mt(px(10.)).medium(14.5).truncate().text_color(color).child(day_name(day.date, today)))
                .child(div().body(13.5).truncate().text_color(t.muted).child(day_date(day.date, today)));
            parts.push(named.into_any_element());
        }
        for (k, thing) in days.things().enumerate().skip(first).take(seen.len()) {
            let ((x, y), (dx, dy, e)) = (days.places.place(k), enter(k));
            let picture = self.thing(page, k, thing, days.places.picture(), window, cx);
            let at = div().absolute().left(px(x + dx)).top(px(y - scroll + dy)).opacity(e);
            parts.push(at.child(picture).into_any_element());
        }
        // Said late: most of the time the days are there before anybody reads it.
        let e = if reduced { 1. } else { days.came.map_or(1., |(since, _)| since.at(5, 60, 300)) };
        let empty = empty.filter(|_| days.list.is_empty());
        let empty = empty.map(|text| {
            div().absolute().left_0().top(px(20.)).body(16.).text_color(t.muted).opacity(e).child(text.to_owned())
        });
        div()
            .absolute()
            .inset_0()
            .opacity(opacity)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(DATED_HEAD))
                    .h(px((self.motion.frame.h - OPEN_TOP - DATED_HEAD).max(0.)))
                    .overflow_hidden()
                    .child(div().absolute().left(px(LEFT)).right_0().top_0().children(parts).children(empty))
                    .child(ui::veil(scroll, cx)),
            )
            .child(head)
            .into_any_element()
    }

    /// Over the days: the way back, the name of the page, what it holds, and what changes it.
    pub(super) fn dated_head(
        &self,
        name: &str,
        note: String,
        buttons: Vec<Button>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx);
        let back = Button::new("leave", Look::Tile).small().icon("left").name(tr("Retour", "Back"));
        div()
            .absolute()
            .left(px(LEFT))
            .right(px(RIGHT))
            .top(px(26.))
            .h(px(40.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(back.on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.back_up(cx);
            })))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(12.))
                    .child(div().flex_none().page().text_color(t.fg).child(name.to_owned()))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .body(14.5)
                            .font_weight(FontWeight::NORMAL)
                            .text_color(t.muted)
                            .child(note),
                    ),
            )
            .children(buttons)
            .into_any_element()
    }

    fn thing(
        &self,
        page: Page,
        k: usize,
        thing: &Thing,
        (w, h): (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx);
        let wide = page == Page::History;
        // Always the same size: the picture stays when the window changes.
        let decoded = if wide { (320., 180.) } else { super::posters::DECODED };
        let image = thing.art.as_ref().and_then(|a| art::get(a, decoded.0, decoded.1, window, cx));
        let missing = image.is_none();
        let name = gpui::SharedString::from(format!("{}-{}", if wide { "seen" } else { "out" }, thing.id));
        let goal = if self.state.at == Some(k) && thing.title.is_some() { GROWN } else { 1. };
        let grown = use_spring(name.clone(), goal, Tune::PANEL, window, cx);
        let place = window
            .use_keyed_state(gpui::SharedString::from(format!("{name}-at")), cx, |_, _| Rc::new(Cell::new([0.; 4])));
        let place = place.read(cx).clone();
        let here = thing.title.and_then(|title| self.library.titles.get(title)).is_some_and(|film| film.here);
        let mut tile = Tile::new([0., 0., w, h], if wide { 13. } else { 11. }, image);
        tile.progress = thing.progress;
        tile.opacity = if wide && self.offline && !here { 0.28 } else { 1. };
        let mut caption = |text: String, size: f32, top: f32, color: gpui::Rgba| {
            tile.captions.push(Caption {
                text: text.into(),
                size,
                width: w + 4.,
                at: (0., h + top),
                color: color.into(),
            });
        };
        caption(thing.name.clone(), 13.5, 9., t.fg);
        match wide {
            true => caption(format!("{}, {}", thing.note, thing.time), 12.5, 28., t.muted),
            false => {
                caption(thing.note.clone(), 12.5, 28., t.muted);
                caption(thing.time.clone(), 12.5, 45., t.muted);
            }
        }
        let seen = place.clone();
        div()
            .id(name)
            .debug_selector(|| format!("day-{k}"))
            .role(gpui::accesskit::Role::Button)
            .aria_label(format!("{}, {}", thing.name, thing.note))
            .relative()
            .w(px(w))
            .h(px(h))
            .when_some(thing.title, |d, title| {
                d.cursor_pointer()
                    .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                        if this.drag.is_some() || this.state.page != page {
                            return;
                        }
                        match on {
                            true => this.state.at = Some(k),
                            false if this.state.at == Some(k) => this.state.at = None,
                            false => {}
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.dragged() {
                            this.open_thing(k, Some(place.get()), window, cx);
                        }
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_quick(title, event.position, window, cx);
                        }),
                    )
            })
            .child(tile.draw_within(grown, seen, &t))
            // Without artwork the title says what it is.
            .when(missing, |d| {
                let name = div().absolute().top_0().left_0().w(px(w)).h(px(h)).p(px(12.)).overflow_hidden();
                d.child(name.medium(14.).text_color(t.muted).child(thing.name.clone()))
            })
            .into_any_element()
    }
}
