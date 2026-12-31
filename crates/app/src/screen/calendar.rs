//! What comes out, four weeks at a time.

use gpui::{AnyElement, Context, Task, Window};
use jiff::civil::Date;
use library::{diary::last_day, sync};
use silo::types::CalendarEvent;
use ui::{Button, Look};

use super::Screen;
use super::days::Days;
use crate::diary::{between, coming, monday};
use crate::i18n::tr;
use crate::layout::Print;
use crate::state::Page;

pub(super) struct Calendar {
    pub days: Days,
    /// The Monday the page starts on.
    pub start: Date,
    /// None while nobody knows what comes out then.
    events: Option<Vec<CalendarEvent>>,
    /// The picture to lift once the days are there: the first one, or the last.
    lift: Option<bool>,
    asking: bool,
    reading: Task<()>,
}

impl Default for Calendar {
    fn default() -> Self {
        Self {
            days: Days::new(Print::Poster),
            start: this_week(),
            events: None,
            lift: None,
            asking: false,
            reading: Task::ready(()),
        }
    }
}

fn this_week() -> Date {
    monday(jiff::Zoned::now().date(), 0)
}

impl Screen {
    pub(super) fn enter_calendar(&mut self, cx: &mut Context<Self>) {
        // It opens on today, whatever was read last.
        self.show_weeks(this_week(), 0., None, cx);
    }

    /// Four weeks later or earlier. `lift` stands the first picture out, or the last.
    pub(super) fn turn_weeks(&mut self, by: i64, lift: Option<bool>, cx: &mut Context<Self>) {
        self.show_weeks(monday(self.calendar.start, by * 4), by as f32, lift, cx);
    }

    fn show_weeks(&mut self, start: Date, side: f32, lift: Option<bool>, cx: &mut Context<Self>) {
        let calendar = &mut self.calendar;
        if calendar.start != start || calendar.events.is_none() {
            (calendar.start, calendar.events) = (start, None);
            calendar.days.set(Vec::new(), None);
            calendar.days.enter(side);
        }
        calendar.lift = lift;
        (self.state.sy, self.state.at) = (0., None);
        self.motion.sy.jump(0.);
        self.read_weeks(cx);
        self.changed(cx);
    }

    /// What is on disk at once, then what the server says.
    fn read_weeks(&mut self, cx: &mut Context<Self>) {
        let Some(backend) = &self.backend else { return };
        let Some(db) = backend.db() else { return };
        let start = self.calendar.start;
        let read = move |db: library::Db| async move {
            let read = tokio::task::spawn_blocking(move || db.period(start)).await.ok()?;
            read.inspect_err(|error| log::error!("{error}")).ok()?
        };
        let first = backend.run(read(db.clone()));
        let second = backend.client.clone().filter(|_| !self.offline).map(|client| {
            backend.run(async move {
                if let Err(error) = sync::period(&client, &db, start).await {
                    log::warn!("the calendar is not up to date: {error}");
                }
                read(db).await
            })
        });
        self.calendar.asking = second.is_some();
        self.calendar.reading = cx.spawn(async move |this, cx| {
            let events = first.await.flatten();
            _ = this.update(cx, |this, cx| this.set_weeks(events, cx));
            let Some(second) = second else { return };
            let events = second.await.flatten();
            _ = this.update(cx, |this, cx| {
                this.calendar.asking = false;
                this.set_weeks(events, cx);
            });
        });
    }

    fn set_weeks(&mut self, events: Option<Vec<CalendarEvent>>, cx: &mut Context<Self>) {
        if events.is_some() {
            self.calendar.events = events;
        }
        self.refresh_weeks();
        let count = self.calendar.days.count();
        if self.state.page == Page::Calendar
            && count > 0
            && let Some(first) = self.calendar.lift.take()
        {
            self.lift_thing(if first { 0 } else { count - 1 }, cx);
        }
        self.changed(cx);
    }

    /// The titles of the library have other numbers, or there are other days.
    pub(super) fn refresh_weeks(&mut self) {
        let events = self.calendar.events.as_deref().unwrap_or_default();
        let days = coming(&self.library, events, &jiff::tz::TimeZone::system());
        let (here, known) = (self.state.page == Page::Calendar, !self.calendar.days.list.is_empty());
        let at = self.calendar.days.set(days, self.state.at.filter(|_| here));
        if here {
            self.state.at = at;
        }
        // The first days of a page come in. Those read again stay.
        if !known && !self.calendar.days.list.is_empty() {
            self.calendar.days.arrived();
        }
    }

    pub(super) fn calendar_page(&self, opacity: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let today = jiff::Zoned::now().date();
        let start = self.calendar.start;
        let turn = |id: &'static str, by: i64, name: &str, cx: &mut Context<Self>| {
            // As the arrows of a line of pictures: the one that goes back to the page before is not the same thing.
            Button::new(id, Look::Bare)
                .small()
                .icon(if by > 0 { "right" } else { "left" })
                .name(name.to_owned())
                .on_click(cx.listener(move |this, _, _, cx| this.turn_weeks(by, None, cx)))
        };
        let mut buttons = Vec::new();
        if start != this_week() {
            let side = if start > this_week() { -1. } else { 1. };
            buttons.push(
                Button::new("today", Look::Bare)
                    .small()
                    .label(tr("Aujourd’hui", "Today"))
                    .on_click(cx.listener(move |this, _, _, cx| this.show_weeks(this_week(), side, None, cx))),
            );
        }
        buttons.push(turn("weeks-before", -1, tr("Quatre semaines avant", "Four weeks earlier"), cx));
        buttons.push(turn("weeks-after", 1, tr("Quatre semaines après", "Four weeks later"), cx));
        let note = between(start, last_day(start), today);
        let head = self.dated_head(tr("Calendrier", "Calendar"), note, buttons, cx);
        let empty = match &self.calendar.events {
            Some(_) => tr("Rien ne sort ces semaines-là", "Nothing comes out in these weeks"),
            None if self.calendar.asking => tr("Lecture du calendrier…", "Reading the calendar…"),
            None => tr("Ces semaines ne sont pas sur ce PC", "These weeks are not on this PC"),
        };
        self.dated_page(opacity, head, Some(empty), window, cx)
    }
}
