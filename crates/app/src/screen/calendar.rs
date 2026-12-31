//! What comes out, four weeks at a time.

use gpui::prelude::*;
use gpui::{AnyElement, Context, Task, Window};
use jiff::civil::Date;
use library::{diary::last_day, sync};
use silo::types::CalendarEvent;
use ui::night;

use super::Screen;
use super::days::Days;
use crate::diary::{between, coming, monday};
use crate::i18n::tr;
use crate::live::look::{action, square};

pub(super) struct Calendar {
    pub days: Days,
    /// The Monday the page starts on.
    pub start: Date,
    /// None while nobody knows what comes out then.
    events: Option<Vec<CalendarEvent>>,
    asking: bool,
    reading: Task<()>,
}

impl Default for Calendar {
    fn default() -> Self {
        Self { days: Days::default(), start: this_week(), events: None, asking: false, reading: Task::ready(()) }
    }
}

fn this_week() -> Date {
    monday(jiff::Zoned::now().date(), 0)
}

impl Screen {
    pub(super) fn enter_calendar(&mut self, cx: &mut Context<Self>) {
        // It opens on today, whatever was read last.
        self.show_weeks(this_week(), cx);
    }

    /// Four weeks later or earlier.
    pub(super) fn turn_weeks(&mut self, by: i64, cx: &mut Context<Self>) {
        self.show_weeks(monday(self.calendar.start, by * 4), cx);
    }

    fn show_weeks(&mut self, start: Date, cx: &mut Context<Self>) {
        let calendar = &mut self.calendar;
        if calendar.start != start || calendar.events.is_none() {
            (calendar.start, calendar.events) = (start, None);
            calendar.days.list.clear();
        }
        calendar.days.top();
        calendar.days.aim = (start == this_week()).then(|| jiff::Zoned::now().date());
        self.spots.leave();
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
        self.changed(cx);
    }

    /// The titles of the library have other numbers, or there are other days.
    pub(super) fn refresh_weeks(&mut self) {
        let events = self.calendar.events.as_deref().unwrap_or_default();
        self.calendar.days.list = coming(&self.library, events, &jiff::tz::TimeZone::system());
    }

    pub(super) fn calendar_page(&mut self, room: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let today = jiff::Zoned::now().date();
        let start = self.calendar.start;
        let color = (night::card(), night::raised(), night::ink());
        let turn = |id: &'static str, by: i64, name: &'static str, cx: &mut Context<Self>| {
            square(id, name, if by > 0 { "right" } else { "left" }, 42., color)
                .on_click(cx.listener(move |this, _, _, cx| this.turn_weeks(by, cx)))
                .into_any_element()
        };
        let mut buttons = Vec::new();
        if start != this_week() {
            let back = action("today", tr("Aujourd’hui", "Today"), false);
            let back = back.on_click(cx.listener(|this, _, _, cx| this.show_weeks(this_week(), cx)));
            buttons.push(back.into_any_element());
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
        self.dated_page(room, head, empty, window, cx)
    }
}
