//! The guide: channels down the side, their programmes across, and a line at the time it is.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use feeds::Store;
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, FontWeight, ScrollEvent, ScrollStrategy, SharedString, UniformListScrollHandle, Window, div,
    px, uniform_list,
};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use tv::guide::Programme;
use ui::anim::use_opening;
use ui::theme::Type;
use ui::{icon, night};

use super::fixtures::clock;
use super::list::{Station, left};
use super::look::{around, logo, popping, press, square};
use super::{EDGE, GROUPS, Live, MENU, week};

/// Seconds in the width of one pixel: half an hour is 150 wide.
const SCALE: f32 = 12.;
const HALF: i64 = 30 * 60;
const HOUR: i64 = 2 * HALF;
const DAY: i64 = 24 * HOUR;
/// Channels, on the left.
const SIDE: f32 = 250.;
const HEAD: f32 = 36.;
const ROW: f32 = 66.;
/// Between two programmes.
const SLIT: f32 = 4.;
/// Narrower than this, only the title of a programme.
const THIN: f32 = 44.;
/// Narrower than this, only the start of a programme and not its end.
const SHORT: f32 = 150.;
/// Stations whose week is kept in memory.
const KEPT: usize = 150;

#[derive(Default)]
pub struct Guide {
    /// It is shown instead of the cards.
    pub on: bool,
    /// The time at the left edge. None: it follows the clock.
    from: Option<Timestamp>,
    /// The time that is chosen, in the row of the channel that is. None: now.
    pub at: Option<Timestamp>,
    /// The programmes of the stations that were on screen.
    known: HashMap<Station, Rc<[Programme]>>,
    asking: bool,
    /// Counts the times everything was forgotten: an answer from before is thrown away.
    turn: u32,
    pub scroll: UniformListScrollHandle,
    /// Of the programmes, in pixels.
    width: f32,
    /// The list of days is open.
    days: bool,
}

impl Guide {
    /// The guide or the playlist has changed.
    pub fn forget(&mut self) {
        self.known.clear();
        (self.asking, self.turn) = (false, self.turn + 1);
    }

    pub fn back_to_now(&mut self) {
        (self.from, self.at, self.days) = (None, None, false);
    }

    /// Returns whether the list of days was open.
    pub fn close_days(&mut self) -> bool {
        std::mem::take(&mut self.days)
    }

    fn from(&self, now: Timestamp) -> i64 {
        self.from.map_or_else(|| edge(now.as_second()), Timestamp::as_second)
    }

    fn span(&self) -> i64 {
        (self.width.max(SCALE) * SCALE) as i64
    }

    /// Shows the hours from `from`, as far as there is a guide.
    fn go(&mut self, from: i64, now: Timestamp) {
        let last = now.as_second() + 7 * DAY - self.span();
        let from = from.clamp(now.as_second() - DAY, last);
        self.from = Timestamp::from_second(from).ok();
    }

    /// Shows the hours around `start`, unless they already are.
    fn reveal(&mut self, start: i64, now: Timestamp) {
        let from = self.from(now);
        if start < from || start > from + self.span() - HALF {
            self.go(edge(start), now);
        }
    }
}

/// Where the guide starts to show `at`: on a half hour, with the one before it.
fn edge(at: i64) -> i64 {
    at - at.rem_euclid(HALF) - HALF
}

/// Where a programme is in its row: how far from the left, and how wide. None outside of it.
fn place(programme: &Programme, from: i64, width: f32) -> Option<(f32, f32)> {
    let x = |at: Timestamp| (at.as_second() - from) as f32 / SCALE;
    let (start, stop) = (x(programme.start).max(0.), x(programme.stop).min(width));
    (stop - start > SLIT).then_some((start, stop - start - SLIT))
}

/// The half hours to write above the programmes.
fn ticks(from: i64, span: i64, zone: &TimeZone) -> Vec<Timestamp> {
    let offset = |at: i64| Timestamp::from_second(at).map_or(0, |at| i64::from(zone.to_offset(at).seconds()));
    // By the clock of the user: some are a quarter of an hour off.
    let first = from + (-(from + offset(from))).rem_euclid(HALF);
    (first..from + span).step_by(HALF as usize).filter_map(|at| Timestamp::from_second(at).ok()).collect()
}

/// `7:15 to 11:00 pm`, or `11:30 am to 1:00 pm`.
fn times(programme: &Programme) -> String {
    let (start, stop) = (clock(programme.start), clock(programme.stop));
    let start = match (start.split_once(' '), stop.split_once(' ')) {
        (Some((short, a)), Some((_, b))) if a == b => short.to_owned(),
        _ => start,
    };
    format!("{start} to {stop}")
}

fn day(at: Timestamp) -> String {
    at.to_zoned(TimeZone::system()).strftime("%a %-d %b").to_string()
}

/// The programme at `at`, or the last one before it.
fn last(programmes: &[Programme], at: Timestamp) -> Option<usize> {
    programmes.partition_point(|p| p.start <= at).checked_sub(1)
}

fn at(programmes: &[Programme], at: Timestamp) -> Option<&Programme> {
    programmes.get(last(programmes, at)?).filter(|p| p.stop > at)
}

fn is_on(programme: &Programme, now: Timestamp) -> bool {
    programme.start <= now && programme.stop > now
}

/// The time to choose for a programme.
fn moment(programme: &Programme, now: Timestamp) -> Option<Timestamp> {
    (!is_on(programme, now)).then_some(programme.start)
}

impl Live {
    pub(super) fn show_guide(&mut self, on: bool, cx: &mut Context<Self>) {
        self.guide.on = on;
        self.guide.back_to_now();
        if let Some(hot) = self.hot {
            self.guide.scroll.scroll_to_item(hot, ScrollStrategy::Center);
            self.scroll.scroll_to_item(hot / self.columns.max(1), ScrollStrategy::Center);
        }
        cx.notify();
    }

    fn programmes(&self, channel: usize) -> Option<Rc<[Programme]>> {
        self.guide.known.get(self.list.channels.get(channel)?.station.as_ref()?).cloned()
    }

    pub(super) fn walk_guide(&mut self, key: &str, cx: &mut Context<Self>) {
        let (Some(end), now) = (self.shown.len().checked_sub(1), Timestamp::now()) else { return };
        let hot = self.hot.unwrap_or(0).min(end);
        if matches!(key, "left" | "right") {
            self.hot = Some(hot);
            let Some(programmes) = self.shown.get(hot).and_then(|k| self.programmes(*k)) else { return };
            let from = self.guide.at.unwrap_or(now);
            let next = programmes.partition_point(|p| p.start <= from);
            let to = match (key, next) {
                ("right", next) => Some(next),
                // Out of a gap, to what was on before it.
                (_, next) if at(&programmes, from).is_none() => next.checked_sub(1),
                (_, next) => next.checked_sub(2),
            };
            if let Some(programme) = to.and_then(|k| programmes.get(k)) {
                self.guide.at = moment(programme, now);
                self.guide.reveal(programme.start.as_second(), now);
            }
        } else {
            let to = match key {
                "down" => self.hot.map_or(0, |k| k + 1),
                "up" => hot.saturating_sub(1),
                "pagedown" => hot + 8,
                "pageup" => hot.saturating_sub(8),
                "end" => end,
                _ => 0,
            };
            self.hot = Some(to.min(end));
            // A long programme can have started before the hours on screen: the next row is chosen where one looks.
            let (from, chosen) = (self.guide.from(now), self.guide.at.unwrap_or(now).as_second());
            if !(from..from + self.guide.span()).contains(&chosen) {
                self.guide.at = Timestamp::from_second(from).ok();
            }
            self.guide.scroll.scroll_to_item(to.min(end), ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// Plays the channel that is chosen, unless what is chosen is not on now.
    pub(super) fn watch_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&channel) = self.shown.get(self.hot.unwrap_or(0)) else { return };
        let (now, programmes) = (Timestamp::now(), self.programmes(channel));
        let chosen = programmes.as_ref().and_then(|p| at(p, self.guide.at.unwrap_or(now)));
        if chosen.is_none_or(|p| is_on(p, now)) {
            self.watch(channel, window, cx);
        }
    }

    /// Reads the programmes of the channels on screen that are not known yet.
    fn learn(&mut self, rows: Range<usize>, cx: &mut Context<Self>) {
        if self.guide.asking {
            return;
        }
        let shown = self.shown.get(rows).unwrap_or_default();
        let seen: HashSet<_> = shown.iter().filter_map(|k| self.list.channels.get(*k)?.station.clone()).collect();
        let new: Vec<_> = seen.iter().filter(|s| !self.guide.known.contains_key(*s)).cloned().collect();
        if new.is_empty() {
            return;
        }
        if self.guide.known.len() + new.len() > KEPT {
            self.guide.known.retain(|station, _| seen.contains(station));
        }
        self.guide.asking = true;
        let (file, turn) = (self.file.clone(), self.guide.turn);
        let work = self.run_blocking(move || {
            let store = Store::open(&file)?;
            let read = |station: Station| {
                let mut programmes = store.programmes(station.0, &station.1, week())?;
                programmes.iter_mut().for_each(|p| (p.categories, p.icon) = (Vec::new(), None));
                Ok((station, programmes))
            };
            new.into_iter().map(read).collect::<feeds::Result<Vec<_>>>()
        });
        cx.spawn(async move |this, cx| {
            let read = work.await;
            _ = this.update(cx, |this, cx| {
                if this.guide.turn != turn {
                    return;
                }
                this.guide.asking = false;
                match read {
                    Ok(read) => {
                        this.guide.known.extend(read.into_iter().map(|(station, p)| (station, p.into())));
                        cx.notify();
                    }
                    Err(error) => log::warn!("the guide cannot be read: {error}"),
                }
            });
        })
        .detach();
    }

    // ---- drawing -------------------------------------------------------------------------

    pub(super) fn guide_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        self.guide.width = (f32::from(window.viewport_size().width) - MENU - GROUPS - SIDE).max(HOUR as f32 / SCALE);
        let now = Timestamp::now();
        let (from, span) = (self.guide.from(now), self.guide.span());
        let rows = uniform_list(
            "guide",
            self.shown.len(),
            cx.processor(move |this: &mut Self, range: Range<usize>, window, cx| {
                this.learn(range.clone(), cx);
                range.map(|k| this.guide_row(k, from, now, window, cx)).collect::<Vec<_>>()
            }),
        );
        let past = (now.as_second() - from) as f32 / SCALE;
        let here = (0.0..self.guide.width).contains(&past).then_some(past);
        let line = here.map(|x| {
            div()
                .absolute()
                .left(px(SIDE + x - 1.))
                .top(px(HEAD - 7.))
                .bottom_0()
                .w(px(2.))
                .bg(gpui::Rgba { a: 0.65, ..night::live() })
        });
        let badge = here.map(|x| {
            div()
                .absolute()
                .left(px((SIDE + x - 25.).max(SIDE)))
                .top(px(7.))
                .w(px(50.))
                .h(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .bg(night::live())
                .medium(12.5)
                .font_weight(FontWeight::BOLD)
                .child(clock(now).split(' ').next().unwrap_or_default().to_owned())
        });
        let hours = ticks(from, span, &TimeZone::system()).into_iter().filter_map(|tick| {
            let x = (tick.as_second() - from) as f32 / SCALE;
            // Not under the time it is, and not cut at the edge.
            let free = here.is_none_or(|now| x + 60. < now - 25. || x > now + 30.) && x + 60. < self.guide.width;
            free.then(|| div().absolute().left(px(SIDE + x)).top(px(9.)).child(clock(tick)))
        });
        let head = div()
            .flex_none()
            .h(px(HEAD))
            .relative()
            .border_b_1()
            .border_color(night::line())
            .body(13.)
            .text_color(night::muted())
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let by = event.delta.pixel_delta(px(40.));
                this.pan(f32::from(if by.x.abs() > by.y.abs() { by.x } else { by.y }), cx);
            }))
            .child(self.hours_bar(from, cx))
            .children(hours.collect::<Vec<_>>());
        let empty = self.nothing(cx);
        let chosen = self.chosen(now, window, cx);
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.bar(window, cx))
            .children(self.note().map(|note| note.flex_none().px(px(EDGE)).pb(px(12.))))
            .children(chosen)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .border_t_1()
                    .border_color(night::line())
                    .child(head)
                    .children(empty)
                    .child(rows.track_scroll(&self.guide.scroll).flex_1().min_h_0())
                    .children(line)
                    .children(badge)
                    .children(self.days_menu(now, window, cx)),
            )
    }

    fn pan(&mut self, by: f32, cx: &mut Context<Self>) {
        let now = Timestamp::now();
        self.guide.go(self.guide.from(now) - (by * SCALE) as i64, now);
        cx.notify();
    }

    /// The day, and the buttons to look at other hours.
    fn hours_bar(&self, from: i64, cx: &mut Context<Self>) -> impl IntoElement {
        let small = |id: &'static str, name: &'static str| {
            press(id, name)
                .h(px(26.))
                .px(px(6.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(8.))
                .hover(|s| s.bg(night::raised()))
        };
        let step = |id, name, glyph, way: i64, cx: &mut Context<Self>| {
            small(id, name).child(icon(glyph, 15., night::muted())).on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                let now = Timestamp::now();
                this.guide.go(this.guide.from(now) + way * 2 * HOUR, now);
                cx.notify();
            }))
        };
        let day = Timestamp::from_second(from).map(day).unwrap_or_default();
        div()
            .absolute()
            .left(px(EDGE - 6.))
            .top(px(5.))
            .flex()
            .items_center()
            .child(small("guide-days", "Choose a day").child(day).child(icon("fold", 14., night::faint())).on_click(
                cx.listener(|this, _, _, cx| {
                    this.guide.days = !this.guide.days;
                    cx.notify();
                }),
            ))
            .child(step("guide-earlier", "Earlier", "left", -1, cx))
            .child(step("guide-later", "Later", "right", 1, cx))
            .children(self.guide.from.map(|_| {
                small("guide-now", "Back to now").text_color(night::ink()).child("Now").on_click(cx.listener(
                    |this, _, window, cx| {
                        window.focus(&this.focus, cx);
                        this.guide.back_to_now();
                        cx.notify();
                    },
                ))
            }))
    }

    fn days_menu(&self, now: Timestamp, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown = Timestamp::from_second(self.guide.from(now)).ok().map(day);
        let days = (-1..7).filter_map(|k| {
            let at = now.checked_add(SignedDuration::from_hours(24 * k)).ok()?;
            let name: SharedString = match k {
                -1 => "Yesterday".into(),
                0 => "Today".into(),
                1 => "Tomorrow".into(),
                _ => day(at).into(),
            };
            let here = shown.as_ref() == Some(&day(at));
            let row = press(("guide-day", (k + 1) as usize), name.clone())
                .h(px(38.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(10.))
                .hover(|s| s.bg(night::control()))
                .medium(14.)
                .text_color(night::ink())
                .child(div().flex_1().child(name))
                .children(here.then(|| icon("check", 16., night::ink())))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.guide.back_to_now();
                    if k != 0 {
                        this.guide.go(edge(at.as_second()), now);
                    }
                    cx.notify();
                }));
            Some(row)
        });
        let days: Vec<_> = days.collect();
        self.guide.days.then(|| {
            let (shown, away) = use_opening("days", 8., window, cx);
            div()
                .absolute()
                .left(px(EDGE - 8.))
                .top(px(HEAD + 4. - away))
                .opacity(shown)
                .w(px(200.))
                .p(px(8.))
                .rounded(px(16.))
                .bg(night::raised())
                .border_1()
                .border_color(night::line())
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.guide.days = false;
                    cx.notify();
                }))
                .children(days)
                .into_any_element()
        })
    }

    /// What is chosen, in full.
    fn chosen(&self, now: Timestamp, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let &channel = self.shown.get(self.hot.unwrap_or(0))?;
        let item = self.list.channels.get(channel)?;
        let programmes = self.programmes(channel);
        let programme = programmes.as_ref().and_then(|p| at(p, self.guide.at.unwrap_or(now)));
        let on = programme.is_none_or(|p| is_on(p, now));
        let (title, more): (SharedString, String) = match programme {
            Some(p) => {
                let date = if day(p.start) == day(now) { String::new() } else { format!("{}, ", day(p.start)) };
                let rest = if on { format!(", {}", left(p, now)) } else { String::new() };
                (p.title.clone().into(), format!("{}, {date}{}{rest}", item.name, times(p)))
            }
            None if item.station.is_some() && programmes.is_none() => (item.name.clone(), String::new()),
            None if item.station.is_some() => (item.name.clone(), "The guide lists nothing at this time".into()),
            None => (item.name.clone(), "No guide for this channel".into()),
        };
        let about = programme.and_then(|p| match (&p.subtitle, &p.about) {
            (Some(name), Some(about)) => Some(format!("{name}. {about}")),
            (one, other) => one.clone().or_else(|| other.clone()),
        });
        let picture = logo(item.logo.as_ref(), 88., 64., window, cx);
        let glyph = picture.is_none().then(|| icon("live", 28., night::faint()));
        let watch = on.then(|| {
            press("guide-watch", "Watch")
                .h(px(42.))
                .px(px(18.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(12.))
                .bg(night::ink())
                .hover(|s| s.bg(night::muted()))
                .medium(14.5)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(night::bg())
                .child(icon("play", 16., night::bg()))
                .child("Watch")
                .on_click(cx.listener(move |this, _, window, cx| this.watch(channel, window, cx)))
        });
        let starred = self.stars.contains(&channel);
        let (name, glyph_star) =
            if starred { ("Remove from favourites", "star") } else { ("Add to favourites", "unstar") };
        let ink = if starred { night::warning() } else { night::ink() };
        let glyph_star = popping(format!("pop-{channel}"), starred, icon(glyph_star, 20., ink));
        let star = around("guide-star", name, glyph_star, 42., (night::control(), night::raised()))
            .on_click(cx.listener(move |this, _, _, cx| this.star(channel, cx)));
        let (name, eye) = match self.away.channels.contains(&channel) {
            true => ("Show channel", "uneye"),
            false => ("Hide channel", "eye"),
        };
        let hide = square("guide-hide", name, eye, 42., (night::control(), night::raised(), night::ink()))
            .on_click(cx.listener(move |this, _, _, cx| this.hide(channel, cx)));
        let panel = div()
            .flex_none()
            .h(px(126.))
            .mx(px(EDGE))
            .mb(px(14.))
            .px(px(20.))
            .flex()
            .items_center()
            .gap(px(20.))
            .rounded(px(18.))
            .bg(night::card())
            .child(
                div()
                    .w(px(112.))
                    .h(px(88.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(14.))
                    .bg(night::raised())
                    .children(picture)
                    .children(glyph),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .medium(20.)
                            .font_weight(FontWeight::BOLD)
                            .text_color(night::ink())
                            .truncate()
                            .child(title),
                    )
                    .child(div().body(14.).text_color(night::muted()).truncate().child(more))
                    .children(about.map(|about| {
                        div().max_w(px(720.)).body(13.5).text_color(night::faint()).line_clamp(2).child(about)
                    })),
            )
            .child(div().flex_none().flex().gap(px(8.)).children(watch).child(hide).child(star));
        Some(panel.into_any_element())
    }

    fn guide_row(
        &self,
        k: usize,
        from: i64,
        now: Timestamp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = div().w_full().h(px(ROW)).flex().border_b_1().border_color(gpui::rgba(0xffffff0a));
        let Some((channel, item)) = self.shown.get(k).and_then(|c| Some((*c, self.list.channels.get(*c)?))) else {
            return row.into_any_element();
        };
        let hot = self.hot.unwrap_or(0) == k;
        let picture = logo(item.logo.as_ref(), 40., 34., window, cx);
        let glyph = picture.is_none().then(|| icon("live", 18., night::faint()));
        let side = div()
            .w(px(SIDE))
            .h_full()
            .flex_none()
            .pl(px(EDGE - 8.))
            .pr(px(6.))
            .flex()
            .items_center()
            .child(
                press(("guide-channel", k), item.name.clone())
                    .tab_stop(false)
                    .flex_1()
                    .min_w_0()
                    .h(px(56.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(11.))
                    .rounded(px(12.))
                    .hover(|s| s.bg(night::card()))
                    .when(self.away.channels.contains(&channel), |d| d.opacity(super::hide::DIM))
                    .children(
                        item.number
                            .clone()
                            .map(|n| div().w(px(28.)).flex_none().body(12.5).text_color(night::faint()).child(n)),
                    )
                    .child(
                        div()
                            .w(px(52.))
                            .h(px(46.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(11.))
                            .bg(night::raised())
                            .children(picture)
                            .children(glyph),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .medium(13.5)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(night::ink())
                            .line_height(px(17.))
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(item.name.clone()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.watch(channel, window, cx))),
            )
            .children(self.choosing.then(|| self.eye_button(("guide-eye", k), channel, 30., cx)))
            .child(self.star_button(("guide-star", k), channel, 30., cx));
        let width = self.guide.width;
        let mut blocks = Vec::new();
        match self.programmes(channel) {
            Some(programmes) => {
                let time = self.guide.at.unwrap_or(now);
                for (n, programme) in programmes.iter().enumerate() {
                    if let Some(place) = place(programme, from, width) {
                        let chosen = hot && programme.start <= time && programme.stop > time;
                        blocks.push(self.block((k, n), programme, place, chosen, now, cx));
                    }
                }
                if blocks.is_empty() {
                    blocks.push(self.blank(k, "The guide lists nothing at this time", hot, cx));
                }
            }
            None if item.station.is_none() => blocks.push(self.blank(k, "No guide for this channel", hot, cx)),
            None => {}
        }
        let programmes = div().relative().flex_1().min_w_0().h_full().overflow_hidden().children(blocks);
        row.on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
            let by = event.delta.pixel_delta(px(40.));
            // With Shift, a wheel turns the hours too.
            let across = by.x.abs() > by.y.abs();
            if across || event.modifiers.shift {
                cx.stop_propagation();
                this.pan(f32::from(if across { by.x } else { by.y }), cx);
            }
        }))
        .child(side)
        .child(programmes)
        .into_any_element()
    }

    /// The row of a channel without programmes.
    fn blank(&self, k: usize, text: &'static str, chosen: bool, cx: &mut Context<Self>) -> AnyElement {
        press(("guide-blank", k), text)
            .tab_stop(false)
            .absolute()
            .left_0()
            .top(px(4.))
            .w(px(self.guide.width - EDGE))
            .h(px(57.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded(px(11.))
            .when(chosen, |d| d.border_2().border_color(night::ink()))
            .body(13.5)
            .text_color(night::faint())
            .child(text)
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                this.choose(k, this.guide.at, event.click_count(), window, cx);
            }))
            .into_any_element()
    }

    fn choose(&mut self, k: usize, at: Option<Timestamp>, clicks: usize, window: &mut Window, cx: &mut Context<Self>) {
        (self.hot, self.guide.at) = (Some(k), at);
        window.focus(&self.focus, cx);
        if clicks == 2 {
            self.watch_chosen(window, cx);
        }
        cx.notify();
    }

    fn block(
        &self,
        (k, n): (usize, usize),
        programme: &Programme,
        (x, width): (f32, f32),
        chosen: bool,
        now: Timestamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let over = programme.stop <= now;
        let (back, ink, faint) = match is_on(programme, now) {
            true => (night::control(), night::ink(), night::muted()),
            false if over => (gpui::rgb(0x151619), night::faint(), night::faint()),
            false => (night::card(), night::ink(), night::muted()),
        };
        let to = moment(programme, now);
        let time = if width < SHORT { clock(programme.start) } else { times(programme) };
        press(("programme", k * 4096 + n), programme.title.clone())
            .tab_stop(false)
            .absolute()
            .left(px(x))
            .top(px(4.))
            .w(px(width))
            .h(px(57.))
            .px(px(if width < THIN { 4. } else { 10. }))
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(2.))
            .overflow_hidden()
            .rounded(px(11.))
            .bg(back)
            .border_2()
            .border_color(if chosen { night::ink() } else { back })
            .hover(|s| s.bg(night::raised()))
            .when(width >= THIN, |d| {
                d.child(
                    div()
                        .w_full()
                        .medium(14.)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink)
                        .truncate()
                        .child(programme.title.clone()),
                )
                .child(div().w_full().body(12.5).text_color(faint).truncate().child(time))
            })
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                this.choose(k, to, event.click_count(), window, cx);
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn programme(start: &str, stop: &str) -> Programme {
        Programme {
            start: time(start),
            stop: time(stop),
            title: "P".into(),
            subtitle: None,
            about: None,
            categories: Vec::new(),
            icon: None,
        }
    }

    #[test]
    fn a_programme_is_as_wide_as_it_is_long() {
        let from = time("2026-12-21T08:00:00Z").as_second();
        let place = |start, stop| place(&programme(start, stop), from, 600.);
        assert_eq!(place("2026-12-21T08:30:00Z", "2026-12-21T09:30:00Z"), Some((150., 296.)));
        // What started before is cut at the edge, and what goes on after it too.
        assert_eq!(place("2026-12-21T07:00:00Z", "2026-12-21T08:30:00Z"), Some((0., 146.)));
        assert_eq!(place("2026-12-21T07:00:00Z", "2026-12-21T12:00:00Z"), Some((0., 596.)));
        assert_eq!(place("2026-12-21T07:00:00Z", "2026-12-21T08:00:00Z"), None);
        assert_eq!(place("2026-12-21T10:00:00Z", "2026-12-21T11:00:00Z"), None);
    }

    #[test]
    fn the_hours_are_those_of_the_clock_on_the_wall() {
        let from = time("2026-12-21T08:10:00Z").as_second();
        let first = |zone: &TimeZone| ticks(from, HOUR, zone)[0];
        assert_eq!(first(&TimeZone::UTC), time("2026-12-21T08:30:00Z"));
        // Nepal is five hours and three quarters ahead.
        let nepal = TimeZone::fixed(jiff::tz::Offset::from_seconds(20700).unwrap());
        assert_eq!(first(&nepal), time("2026-12-21T08:15:00Z"));
        assert_eq!(edge(time("2026-12-21T08:40:00Z").as_second()), time("2026-12-21T08:00:00Z").as_second());
    }

    #[test]
    fn what_is_on_at_a_time() {
        let day = [
            programme("2026-12-21T08:00:00Z", "2026-12-21T09:00:00Z"),
            programme("2026-12-21T10:00:00Z", "2026-12-21T11:00:00Z"),
        ];
        assert_eq!(at(&day, time("2026-12-21T07:00:00Z")), None);
        assert_eq!(at(&day, time("2026-12-21T08:00:00Z")), Some(&day[0]));
        assert_eq!(at(&day, time("2026-12-21T09:00:00Z")), None);
        assert_eq!(at(&day, time("2026-12-21T10:59:00Z")), Some(&day[1]));
        assert_eq!(moment(&day[1], time("2026-12-21T10:30:00Z")), None);
        assert_eq!(moment(&day[1], time("2026-12-21T09:30:00Z")), Some(day[1].start));
    }

    #[test]
    fn the_guide_stays_within_the_days_it_has() {
        let now = time("2026-12-21T08:40:00Z");
        let mut guide = Guide { width: 600., ..Guide::default() };
        assert_eq!(guide.from(now), time("2026-12-21T08:00:00Z").as_second());
        guide.go(0, now);
        assert_eq!(guide.from(now), time("2026-12-20T08:40:00Z").as_second());
        guide.go(i64::MAX, now);
        assert_eq!(guide.from(now) + guide.span(), time("2026-12-28T08:40:00Z").as_second());
        // It moves only when it has to.
        guide.back_to_now();
        guide.reveal(time("2026-12-21T09:00:00Z").as_second(), now);
        assert!(guide.from.is_none());
        guide.reveal(time("2026-12-21T12:00:00Z").as_second(), now);
        assert_eq!(guide.from(now), time("2026-12-21T11:30:00Z").as_second());
    }
}
