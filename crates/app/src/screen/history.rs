//! What the profile watched, last first.

use std::time::Duration;

use gpui::{AnyElement, Context, Task, Window};
use library::diary::Watched;
use library::sync;

use super::Screen;
use super::days::Days;
use crate::diary::watched;
use crate::i18n::{count, tr};
use crate::layout::Print;
use crate::state::{Page, View};

/// The older pages of the server are read this many screens before the end.
const AHEAD: f32 = 1.5;
/// Between two readings of the disk while episodes arrive.
const CALM: Duration = Duration::from_millis(400);

pub(super) struct History {
    pub days: Days,
    /// None until the disk was read.
    all: Option<Vec<Watched>>,
    /// How many films and episodes of the library are in it.
    counts: (usize, usize),
    /// The server just spoke: it may have named titles that the library does not have yet.
    told: bool,
    /// Where the next page of the server starts.
    cursor: Option<String>,
    asking: bool,
    /// What goes with the server, and what only reads the disk again.
    reading: Task<()>,
    again: Task<()>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            days: Days::new(Print::Scene),
            all: None,
            counts: (0, 0),
            told: false,
            cursor: None,
            asking: false,
            reading: Task::ready(()),
            again: Task::ready(()),
        }
    }
}

impl Screen {
    pub(super) fn enter_history(&mut self, cx: &mut Context<Self>) {
        if self.history.days.list.is_empty() {
            self.history.days.enter(0.);
        }
        self.reread_history(cx);
        self.history.cursor = None;
        self.ask_history(cx);
    }

    /// The database changed. The history is read again if it was ever opened.
    pub(super) fn refresh_history(&mut self, cx: &mut Context<Self>) {
        if self.history.all.is_some() {
            self.set_history(None);
            self.reread_history(cx);
        }
    }

    fn reread_history(&mut self, cx: &mut Context<Self>) {
        let Some(backend) = &self.backend else { return };
        let Some(db) = backend.db() else { return };
        let read = backend.run(async move {
            let read = tokio::task::spawn_blocking(move || db.watched()).await.ok()?;
            read.inspect_err(|error| log::error!("{error}")).ok()
        });
        self.history.again = cx.spawn(async move |this, cx| {
            let all = read.await.flatten();
            _ = this.update(cx, |this, cx| {
                this.set_history(Some(all.unwrap_or_default()));
                this.changed(cx);
            });
        });
    }

    /// The next page of the server, or the first one. Then the episodes it speaks of and nobody read.
    fn ask_history(&mut self, cx: &mut Context<Self>) {
        let Some(backend) = &self.backend else { return };
        let (Some(db), Some(client)) = (backend.db(), backend.client.clone().filter(|_| !self.offline)) else { return };
        let cursor = self.history.cursor.take();
        let page = {
            let (client, db) = (client.clone(), db.clone());
            backend.run(async move { sync::history(&client, &db, cursor.as_deref()).await })
        };
        self.history.asking = true;
        self.history.reading = cx.spawn(async move |this, cx| {
            let page = page.await;
            let told = this.update(cx, |this, cx| {
                this.history.asking = false;
                match page {
                    Some(Ok(next)) => this.history.cursor = next,
                    Some(Err(error)) => log::warn!("the history is not up to date: {error}"),
                    None => {}
                }
                this.history.told = true;
                this.reread_history(cx);
                let backend = this.backend.as_ref()?;
                let (tell, told) = flume::unbounded();
                _ = backend.run(async move {
                    if let Err(error) = sync::history_episodes(&client, &db, || _ = tell.send(())).await {
                        log::warn!("the episodes of the history are not up to date: {error}");
                    }
                });
                cx.notify();
                Some(told)
            });
            let Ok(Some(told)) = told else { return };
            while told.recv_async().await.is_ok() {
                cx.background_executor().timer(CALM).await;
                _ = told.drain().count();
                if this.update(cx, |this, cx| this.reread_history(cx)).is_err() {
                    return;
                }
            }
        });
    }

    fn set_history(&mut self, all: Option<Vec<Watched>>) {
        if all.is_some() {
            self.history.all = all;
        }
        let all = self.history.all.as_deref().unwrap_or_default();
        let kinds = all.iter().map(|w| self.library.find(&w.title).map(|k| self.library.titles[k].is_series()));
        let (mut counts, mut unknown) = ((0, 0), false);
        for series in kinds {
            match series {
                Some(false) => counts.0 += 1,
                Some(true) => counts.1 += 1,
                None => unknown = true,
            }
        }
        self.history.counts = counts;
        if std::mem::take(&mut self.history.told)
            && unknown
            && let Some(backend) = &self.backend
        {
            backend.show_again();
        }
        let days = watched(&self.library, all, &jiff::tz::TimeZone::system());
        let (here, known) = (self.state.page == Page::History, !self.history.days.list.is_empty());
        let at = self.history.days.set(days, self.state.at.filter(|_| here));
        if here {
            self.state.at = at;
        }
        if !known && !self.history.days.list.is_empty() {
            self.history.days.arrived();
        }
    }

    /// Reads further back when the end of what is known comes near.
    pub(super) fn follow_history(&mut self, cx: &mut Context<Self>) {
        let shown = self.state.page == Page::History && self.state.open && self.state.view == View::Home;
        if !shown || self.history.asking || self.history.cursor.is_none() {
            return;
        }
        let f = self.motion.frame;
        if self.state.sy > self.history.days.max(f) - AHEAD * f.h {
            self.ask_history(cx);
        }
    }

    pub(super) fn history_page(&self, opacity: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (films, episodes) = self.history.counts;
        let mut note = Vec::new();
        if films > 0 {
            note.push(count(films, ("film", "movie"), ("films", "movies")));
        }
        if episodes > 0 {
            note.push(count(episodes, ("épisode", "episode"), ("épisodes", "episodes")));
        }
        let head = self.dated_head(tr("Historique", "History"), note.join(", "), Vec::new(), cx);
        let empty = match self.history.all {
            Some(_) if !self.history.asking => tr("Rien n’a été vu avec ce profil", "Nothing was watched here yet"),
            _ => tr("Lecture de l’historique…", "Reading the history…"),
        };
        self.dated_page(opacity, head, Some(empty), window, cx)
    }
}
