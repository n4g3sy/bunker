//! The page of a title: its scenes, people, episodes and details. And the page of somebody.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{AnyElement, Context, IntoElement, Task, Window, canvas, div, px};
use library::db::Mark;
use library::model::Kind;
use library::sheet::{Episode, Person, SeasonState};
use library::{Art, Sheet, Title, sync};
use silo::types::MediaRequestCreate;
use ui::anim::Entrance;
use ui::theme::{Type, theme};
use ui::{Button, Caption, Look, Paragraph, Segments, Tile, art, night};

use super::front::{EDGE, LARGE, LARGE_GAP, LARGE_LINE, Shown};
use super::shelves::Line;
use super::{Screen, requests};
use crate::data;
use crate::i18n::{count, tr};
use crate::layout::{self, CARD_H, CARD_W, FACE_H, FACE_W, LEFT};
use crate::live::look::square;
use crate::state::{Page, Strip, Tab, View};

/// More seasons than this are named by their number alone.
const NAMED_SEASONS: usize = 8;
/// Height of what is over the titles of somebody.
const PERSON_HEAD: f32 = 306.;

/// The page of a title as far as it is known.
#[derive(Default)]
pub(super) struct Open {
    pub sheet: Sheet,
    /// Everything there is to know was read: tabs will not come and go.
    pub(super) ready: bool,
    /// What the cards show, to tell when they change.
    cards: (String, Option<Tab>, u32),
    pub person: Person,
    /// The episode it was opened for, until its card is there.
    pub aim: Option<String>,
    /// Its open page was seen. A drawer that comes down from another page does not show it on the way.
    pub unfolded: bool,
    /// Something of it plays as soon as its episodes are known.
    pub play: bool,
    /// The strip was opened over the film: it only has scenes, even while it leaves.
    pub strip: bool,
    /// Season being asked for.
    asking: Option<u32>,
    /// Ratings sent so far, and what makes them leave one at a time.
    rating: u64,
    rated: Arc<tokio::sync::Mutex<()>>,
    /// Height of the open page, known once it is laid out.
    height: Rc<Cell<f32>>,
    pub scroll: gpui::ScrollHandle,
    /// What came in since the page was opened, and when. None: it was seen before, and is there at once.
    pub entered: Option<Vec<(&'static str, Entrance)>>,
    /// What stood out on the pages under this one, and how far they were.
    pub under: Vec<(Option<super::walk::Id>, gpui::Point<gpui::Pixels>)>,
    /// What the server is told, one request at a time per title and mark, and where the user wants it.
    pub(super) marking: HashMap<(String, Mark), bool>,
    /// The disk read again. Apart from the reading that waits for the server, which it must not stop.
    again: Option<Task<()>>,
}

impl Screen {
    /// The title whose page is open, or whose page would open.
    pub(super) fn film(&self) -> Option<&Title> {
        self.library.titles.get(self.state.current)
    }

    /// Reads the page of the current title: what is on disk at once, then what the server says.
    pub(super) fn read_sheet(&mut self, cx: &mut Context<Self>) {
        self.read(true, cx);
    }

    /// The database changed: only the disk is read.
    pub(super) fn read_again(&mut self, cx: &mut Context<Self>) {
        if self.page.ready {
            self.read(false, cx);
        }
    }

    fn read(&mut self, ask: bool, cx: &mut Context<Self>) {
        let Some(title) = self.film().cloned() else { return };
        if self.page.sheet.id != title.id {
            self.page.sheet = Sheet { id: title.id.clone(), ..Default::default() };
            self.page.ready = false;
        }
        let Some(backend) = &self.backend else {
            if let Some(sheet) = self.library.sheets.get(&title.id) {
                (self.page.sheet, self.page.ready) = (sheet.clone(), true);
            }
            return;
        };
        let Some(db) = backend.db() else { return };
        let client = backend.client.clone().filter(|_| ask && !self.offline);
        let read = {
            let title = title.clone();
            move |db: library::Db| async move {
                let read = tokio::task::spawn_blocking(move || db.sheet(&title)).await;
                read.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string()))
            }
        };
        let first = backend.run(read.clone()(db.clone()));
        let second = client.zip(title.silo.clone()).map(|(client, id)| {
            let kind = title.kind;
            backend.run(async move {
                if let Err(error) = sync::sheet(&client, &db, &id, kind).await {
                    log::warn!("the page of a title is not up to date: {error}");
                }
                read(db).await
            })
        });
        // A title that was never read has no director and no logo yet: the library has them once the page is read.
        let unknown = title.by.is_empty();
        let reading = cx.spawn(async move |this, cx| {
            let alone = second.is_none();
            if let Some(sheet) = first.await {
                let known = this.update(cx, |this, cx| this.set_sheet(sheet, alone, cx));
                if known.is_err() {
                    return;
                }
            }
            let Some(second) = second else { return };
            if let Some(sheet) = second.await {
                _ = this.update(cx, |this, cx| {
                    this.set_sheet(sheet, true, cx);
                    if let Some(backend) = this.backend.as_ref().filter(|_| unknown) {
                        backend.show_again();
                    }
                });
            }
        });
        if ask {
            self.reading = reading;
        } else {
            self.page.again = Some(reading);
        }
    }

    fn set_sheet(&mut self, sheet: Result<Sheet, String>, last: bool, cx: &mut Context<Self>) {
        match sheet {
            Ok(sheet) if sheet.id == self.page.sheet.id => {
                self.page.ready = last || sheet.read;
                self.page.sheet = sheet;
            }
            Ok(_) => return,
            Err(error) => {
                log::error!("{error}");
                self.page.ready |= last;
            }
        }
        self.changed(cx);
    }

    /// What the cards are, once it is known.
    pub(super) fn tab(&self) -> Option<Tab> {
        let sheet = &self.page.sheet;
        let film = self.film()?;
        if film.is_series() {
            return Some(Tab::Episodes);
        }
        match self.page.ready {
            true if !sheet.scenes.is_empty() => Some(Tab::Scenes),
            // Over a film, the cards are places in it.
            true if !sheet.cast.is_empty() && self.state.view != View::Play => Some(Tab::Cast),
            _ => None,
        }
    }

    /// The season on screen: the one chosen, the one to go on with, or the first there is.
    pub(super) fn season(&self) -> Option<&library::sheet::Season> {
        let seasons = &self.page.sheet.seasons;
        let named = |number: u32| seasons.iter().find(|s| s.number == number);
        let next = self.film().and_then(|f| f.next.as_ref()).map(|n| n.season);
        let here = || seasons.iter().find(|s| s.state == SeasonState::Here);
        self.state.season.and_then(named).or_else(|| next.and_then(named)).or_else(here).or(seasons.first())
    }

    pub(super) fn episodes(&self) -> impl Iterator<Item = &Episode> {
        let season = self.season().map(|s| s.number);
        self.page.sheet.episodes.iter().filter(move |e| Some(e.season) == season)
    }

    /// Counts the cards again. Called when anything they depend on may have changed.
    pub(super) fn refresh_cards(&mut self) {
        let Some(film) = self.film() else { return };
        let (series, next) = (film.is_series(), film.next.clone());
        if film.id != self.page.sheet.id {
            return;
        }
        let tab = self.tab();
        let season = self.season().map_or(0, |s| s.number);
        let count = match tab {
            Some(Tab::Episodes) => self.episodes().count(),
            Some(Tab::Scenes) => self.page.sheet.scenes.len(),
            Some(Tab::Cast) => self.page.sheet.cast.len(),
            None => 0,
        };
        let cards = (self.page.sheet.id.clone(), tab, season);
        let mut strip = Strip { count, people: tab == Some(Tab::Cast), ..self.state.strip };
        if cards != self.page.cards {
            self.page.cards = cards;
            strip.version += 1;
        }
        let f = self.motion.frame;
        let fresh = strip.version != self.state.strip.version || self.state.strip.count == 0;
        if fresh && series && self.state.tx == 0. && next.as_ref().is_some_and(|n| n.season == season) {
            // The episode to go on with is in view.
            let at = self.episodes().position(|e| Some(&e.id) == next.as_ref().map(|n| &n.id)).unwrap_or(0);
            let step = layout::card_step(false);
            if (at + 1) as f32 * step > f.content() {
                self.state.tx = (at as f32 - 1.) * step;
            }
        }
        let aimed = |id: &String| self.episodes().position(|e| e.id == *id).filter(|_| series);
        if let Some(k) = self.page.aim.as_ref().and_then(aimed) {
            self.page.aim = None;
            self.state.hot_card = Some(k);
            self.state.tx = (k as f32 - 1.) * layout::card_step(false);
        }
        self.state.strip = strip;
        if self.page.ready || count > 0 {
            self.state.tx = self.state.tx.clamp(0., layout::cards_max(strip, f));
        }
    }

    /// The title was opened for one of its episodes.
    pub(super) fn show_episode(&mut self, season: u32, episode: String, cx: &mut Context<Self>) {
        self.state.season = Some(season);
        self.page.aim = Some(episode);
        self.changed(cx);
    }

    pub(super) fn scroll_cards(&mut self, by: f32, cx: &mut Context<Self>) {
        self.state.tx = (self.state.tx + by).clamp(0., layout::cards_max(self.state.strip, self.motion.frame));
        self.changed(cx);
    }

    /// Moves the lifted card with the arrows, and keeps it in view.
    pub(super) fn walk_cards(&mut self, forward: bool, cx: &mut Context<Self>) {
        let strip = self.state.strip;
        if strip.count == 0 {
            return;
        }
        let at = match (self.state.hot_card, forward) {
            (None, _) => 0,
            (Some(k), true) => (k + 1).min(strip.count - 1),
            (Some(k), false) => k.saturating_sub(1),
        };
        self.state.hot_card = Some(at);
        let (step, f) = (layout::card_step(strip.people), self.motion.frame);
        let left = at as f32 * step;
        let edge = left + step - f.content();
        self.state.tx = self.state.tx.min(left).max(edge).clamp(0., layout::cards_max(strip, f));
        self.changed(cx);
    }

    /// Whether the episodes of this title are not known yet.
    pub(super) fn unread(&self) -> bool {
        !self.page.ready
    }

    pub(super) fn open_card(&mut self, k: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(film) = self.film() else { return };
        let playable = self.playable(film);
        if film.is_series() {
            let Some(what) = self.episodes().nth(k).filter(|_| playable).map(|e| self.episode_of(film, e)) else {
                return;
            };
            if !self.state.mini && self.playing.as_ref().is_some_and(|p| p.what == what) {
                return self.show_scenes(false, cx);
            }
            self.fly(k);
            return self.play(what, None, window, cx);
        }
        if self.tab() == Some(Tab::Scenes) {
            let Some(at) = self.page.sheet.scenes.get(k).map(|s| f64::from(s.at)) else { return };
            self.fly(k);
            if let Some(length) = self.playing.as_ref().filter(|_| self.plays_here()).map(|p| p.duration()) {
                if self.state.mini {
                    self.grow_film(window, cx);
                }
                self.show_scenes(false, cx);
                self.seek(at * length, cx);
            } else if let Some(what) = self.what(self.state.current).filter(|_| playable) {
                let at = at * f64::from(what.minutes) * 60.;
                self.play(what, Some(at), window, cx);
            } else {
                self.flight = None;
            }
        } else if self.tab() == Some(Tab::Cast)
            && let Some(member) = self.page.sheet.cast.get(k)
        {
            let (id, name, photo) = (member.id.clone(), member.name.clone(), member.photo.clone());
            self.open_person(id, name, photo, cx);
        }
    }

    pub(super) fn open_person(&mut self, id: String, name: String, photo: Option<Art>, cx: &mut Context<Self>) {
        self.page.person = Person { id: id.clone(), name, photo, titles: vec![] };
        self.state.open_person(id);
        self.front.person.set_offset(gpui::point(px(0.), px(0.)));
        self.spots.leave();
        self.read_person(cx);
        self.changed(cx);
    }

    /// Reads whose page is open, from the disk and then from the server.
    pub(super) fn read_person(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.state.person.clone() else { return };
        let Some(backend) = &self.backend else {
            self.page.person = self.library.person(&id).unwrap_or_default();
            return;
        };
        let Some(db) = backend.db() else { return };
        let read = {
            let id = id.clone();
            move |db: library::Db| async move { tokio::task::spawn_blocking(move || db.person(&id)).await.ok()?.ok()? }
        };
        let first = backend.run(read.clone()(db.clone()));
        let second = backend.client.clone().filter(|_| !self.offline).map(|client| {
            backend.run(async move {
                if let Err(error) = sync::person(&client, &db, &id).await {
                    log::warn!("the titles of a person are not up to date: {error}");
                }
                read(db).await
            })
        });
        self.reading = cx.spawn(async move |this, cx| {
            let set = |this: &mut Self, person: Option<Option<Person>>, cx: &mut Context<Self>| {
                let Some(person) = person.flatten() else { return };
                if this.state.person.as_ref() == Some(&person.id) {
                    this.page.person = person;
                    this.changed(cx);
                }
            };
            let person = first.await;
            _ = this.update(cx, |this, cx| set(this, person, cx));
            let Some(second) = second else { return };
            let person = second.await;
            _ = this.update(cx, |this, cx| set(this, person, cx));
        });
    }

    // ---- marks and requests --------------------------------------------------------------

    /// Turns a mark of the current title on or off. It shows at once, and goes back if the server says no.
    pub(super) fn mark(&mut self, mark: Mark, cx: &mut Context<Self>) {
        self.mark_title(self.state.current, mark, cx);
    }

    pub(super) fn mark_title(&mut self, title: usize, mark: Mark, cx: &mut Context<Self>) {
        let Some(title) = self.library.titles.get_mut(title) else { return };
        let before = title.clone();
        let flag = match mark {
            Mark::Wanted => &mut title.wanted,
            Mark::Liked => &mut title.liked,
            Mark::Seen => &mut title.seen,
        };
        *flag = !*flag;
        let on = *flag;
        if mark == Mark::Seen {
            title.progress = 0.;
            title.next = None;
        }
        cx.notify();
        let Some(backend) = &self.backend else { return };
        let Some(id) = before.silo.clone() else {
            // Only this PC has it: nobody else is told.
            return backend.change(move |db| db.mark(&before.id, mark, on));
        };
        let (Some(client), Some(db)) = (backend.client.clone(), backend.db()) else { return };
        // A request is on its way: the next one leaves after it, if it is still needed.
        if self.page.marking.insert((id.clone(), mark), on).is_none() {
            self.send_mark(client, db, id, before, mark, on, cx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn send_mark(
        &mut self,
        client: silo::Client,
        db: library::Db,
        id: String,
        before: Title,
        mark: Mark,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(backend) = &self.backend else { return };
        let sent = {
            let (client, db, id) = (client.clone(), db.clone(), id.clone());
            backend.run(async move {
                match mark {
                    Mark::Wanted => client.set_watchlist(&id, on).await,
                    Mark::Liked => client.set_favorite(&id, on).await,
                    Mark::Seen => client.set_watched(&id, on).await,
                }?;
                let kept = tokio::task::spawn_blocking(move || db.mark(&id, mark, on)).await;
                if let Ok(Err(error)) = kept {
                    log::error!("{error}");
                }
                Ok::<_, silo::Error>(())
            })
        };
        let viewer = self.viewer;
        cx.spawn(async move |this, cx| {
            let sent = sent.await;
            _ = this.update(cx, |this, cx| {
                if this.viewer != viewer {
                    return;
                }
                let wanted = this.page.marking.remove(&(id.clone(), mark)).unwrap_or(on);
                match sent {
                    Some(Ok(())) if wanted != on => {
                        this.page.marking.insert((id.clone(), mark), wanted);
                        this.send_mark(client, db, id, before, mark, wanted, cx);
                    }
                    Some(Ok(())) => {
                        // The library may have been read again in between, without it.
                        if let Some(k) = this.library.find(&before.id) {
                            let title = &mut this.library.titles[k];
                            match mark {
                                Mark::Wanted => title.wanted = on,
                                Mark::Liked => title.liked = on,
                                Mark::Seen => (title.seen, title.progress, title.next) = (on, 0., None),
                            }
                            cx.notify();
                        }
                    }
                    Some(Err(error)) => {
                        log::warn!("a mark was refused: {error}");
                        if wanted == on {
                            this.unmark(&before, mark, !on);
                        }
                        this.silo_failed(
                            tr("Silo n’a pas enregistré. Réessaie.", "Silo did not save it. Try again."),
                            &error,
                            cx,
                        );
                    }
                    _ => {}
                }
            });
        })
        .detach();
    }

    /// Puts one mark back. The others may have changed since.
    fn unmark(&mut self, before: &Title, mark: Mark, was: bool) {
        let Some(k) = self.library.find(&before.id) else { return };
        let title = &mut self.library.titles[k];
        match mark {
            Mark::Wanted => title.wanted = was,
            Mark::Liked => title.liked = was,
            Mark::Seen => {
                title.seen = was;
                (title.progress, title.next) = (before.progress, before.next.clone());
            }
        }
    }

    /// Marks episodes of the open page. Same: at once, and back if the server says no.
    pub(super) fn mark_episodes(&mut self, mut ids: Vec<String>, on: bool, cx: &mut Context<Self>) {
        // One seen already and told again would count as one more play, and lose where it is being watched again.
        ids.retain(|id| self.page.sheet.episodes.iter().any(|e| e.id == *id && e.seen != on));
        // The one on screen stays, wherever the series goes on.
        self.state.season = self.season().map(|s| s.number);
        let before: Vec<Episode> = self.page.sheet.episodes.iter().filter(|e| ids.contains(&e.id)).cloned().collect();
        for episode in self.page.sheet.episodes.iter_mut().filter(|e| ids.contains(&e.id)) {
            (episode.seen, episode.progress) = (on, 0.);
        }
        cx.notify();
        let Some(backend) = &self.backend else { return };
        let Some(db) = backend.db() else { return };
        let client = backend.client.clone().filter(|_| self.film().is_some_and(|f| f.silo.is_some()));
        let turns = self.page.rated.clone();
        let sent = backend.run(async move {
            let _turn = turns.lock().await;
            // By as many as the server takes at once: what it saved before a refusal is written here too.
            for part in ids.chunks(silo::marks::TOGETHER).map(<[String]>::to_vec) {
                if let Some(client) = &client {
                    let known = db.on_server(&part).unwrap_or_else(|error| {
                        log::error!("{error}");
                        part.clone()
                    });
                    client.set_all_watched(&known, on).await?;
                }
                let (db, now) = (db.clone(), jiff::Timestamp::now().to_string());
                if let Ok(Err(error)) = tokio::task::spawn_blocking(move || db.mark_episodes(&part, on, &now)).await {
                    log::error!("{error}");
                }
            }
            Ok::<_, silo::Error>(())
        });
        let viewer = self.viewer;
        cx.spawn(async move |this, cx| {
            let Some(sent) = sent.await else { return };
            _ = this.update(cx, |this, cx| {
                if this.viewer != viewer {
                    return;
                }
                // Which episode comes next is read again.
                this.backend.iter().for_each(|b| b.show_again());
                let Err(error) = sent else { return };
                log::warn!("episodes were not marked: {error}");
                for was in before {
                    if let Some(episode) = this.page.sheet.episodes.iter_mut().find(|e| e.id == was.id) {
                        *episode = was;
                    }
                }
                this.silo_failed(
                    tr("Silo n’a pas enregistré. Réessaie.", "Silo did not save it. Try again."),
                    &error,
                    cx,
                );
            });
        })
        .detach();
    }

    /// Takes a title out of the row of what to go on with, until it is played again.
    pub(super) fn dismiss(&mut self, title: usize, cx: &mut Context<Self>) {
        let Some(film) = self.library.titles.get(title) else { return };
        let (key, silo) = (film.id.clone(), film.silo.clone());
        let Some(backend) = &self.backend else { return };
        let Some(db) = backend.db() else { return };
        let client = backend.client.clone().zip(silo.clone());
        let sent = backend.run(async move {
            if let Some((client, id)) = client {
                client.dismiss(&id).await?;
            }
            let id = silo.unwrap_or(key);
            if let Ok(Err(error)) = tokio::task::spawn_blocking(move || db.dismiss(&id)).await {
                log::error!("{error}");
            }
            Ok::<_, silo::Error>(())
        });
        cx.spawn(async move |this, cx| {
            let Some(sent) = sent.await else { return };
            _ = this.update(cx, |this, cx| match sent {
                Ok(()) => this.backend.iter().for_each(|b| b.show_again()),
                Err(error) => {
                    log::warn!("a title stays in the row: {error}");
                    this.silo_failed(
                        tr("Silo n’a pas enregistré. Réessaie.", "Silo did not save it. Try again."),
                        &error,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    /// Asks for a season. This may start a download: only ever on a click.
    pub(super) fn request_season(&mut self, season: u32, cx: &mut Context<Self>) {
        if self.page.asking.is_some() {
            return;
        }
        let Some(film) = self.film().cloned() else { return };
        let Some(backend) = &self.backend else { return self.asked(&film.id, season, cx) };
        let (Some(client), Some(db), Some(id)) = (backend.client.clone(), backend.db(), film.silo.clone()) else {
            return;
        };
        self.page.asking = Some(season);
        cx.notify();
        let title = film.clone();
        let sent = backend.run(async move {
            let tmdb = db.tmdb(&id).ok().flatten().and_then(|t| t.parse().ok()).ok_or(silo::Error::NotSilo)?;
            let wanted = MediaRequestCreate {
                media_type: "series".into(),
                tmdb_id: tmdb,
                title: title.title,
                year: Some(title.year).filter(|y| *y > 0),
                poster_path: None,
                seasons: vec![season],
            };
            requests::send(&client, &db, &wanted).await?;
            if let Err(error) = db.ask(&id, season) {
                log::error!("{error}");
            }
            Ok::<_, silo::Error>(())
        });
        cx.spawn(async move |this, cx| {
            let sent = sent.await;
            _ = this.update(cx, |this, cx| {
                this.page.asking = None;
                match sent {
                    Some(Ok(())) => {
                        if let Some(backend) = &this.backend {
                            backend.show_again();
                        }
                        this.asked(&film.id, season, cx);
                    }
                    Some(Err(error)) => {
                        log::warn!("a request was refused: {error}");
                        this.silo_failed(requests::refusal(&error), &error, cx);
                    }
                    None => {}
                }
            });
        })
        .detach();
    }

    fn asked(&mut self, title: &str, season: u32, cx: &mut Context<Self>) {
        if self.page.sheet.id == title
            && let Some(season) = self.page.sheet.seasons.iter_mut().find(|s| s.number == season)
        {
            season.state = SeasonState::Requested;
        }
        self.changed(cx);
    }

    /// What the user thinks of the current title, from 1 to 10. 0 takes it back.
    pub(super) fn rate(&mut self, rated: u8, cx: &mut Context<Self>) {
        let current = self.state.current;
        let Some(title) = self.library.titles.get_mut(current) else { return };
        let before = std::mem::replace(&mut title.rated, rated);
        let (key, silo) = (title.id.clone(), title.silo.clone());
        cx.notify();
        let Some(backend) = &self.backend else { return };
        let Some(id) = silo else { return backend.change(move |db| db.rate(&key, rated)) };
        let (Some(client), Some(db)) = (backend.client.clone(), backend.db()) else { return };
        self.page.rating += 1;
        let (turn, viewer) = (self.page.rating, self.viewer);
        let last = self.page.rated.clone();
        let sent = backend.run(async move {
            // One after the other: the last one asked for must be the last one told.
            let _turn = last.lock().await;
            client.rate(&id, Some(rated).filter(|r| *r > 0)).await?;
            if let Ok(Err(error)) = tokio::task::spawn_blocking(move || db.rate(&id, rated)).await {
                log::error!("{error}");
            }
            Ok::<_, silo::Error>(())
        });
        cx.spawn(async move |this, cx| {
            let Some(sent) = sent.await else { return };
            _ = this.update(cx, |this, cx| {
                if this.viewer != viewer || this.page.rating != turn {
                    return;
                }
                if let Some(k) = this.library.find(&key) {
                    // The library may have been read again in between, without it.
                    this.library.titles[k].rated = if sent.is_ok() { rated } else { before };
                    cx.notify();
                }
                let Err(error) = sent else { return };
                log::warn!("a rating was refused: {error}");
                this.silo_failed(
                    tr("Silo n’a pas enregistré. Réessaie.", "Silo did not save it. Try again."),
                    &error,
                    cx,
                );
            });
        })
        .detach();
    }

    // ---- the open page -------------------------------------------------------------------

    /// Opens the page of the title over its picture, or closes it.
    pub(super) fn unfold(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.state.view != View::Title || open == self.state.open || open && !self.page.ready {
            return;
        }
        (self.state.open, self.state.ly) = (open, 0.);
        self.last_wheel = Instant::now();
        self.changed(cx);
    }

    pub(super) fn low_max(&self) -> f32 {
        let f = self.motion.frame;
        (self.low_top() + self.page.height.get() + 60. - (f.h - layout::TITLE_TOP)).max(0.)
    }

    fn low_top(&self) -> f32 {
        if self.tab().is_some() { layout::LOW_TOP } else { 72. }
    }

    /// Everything else there is to say, under the cards.
    pub(super) fn low_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.motion.frame;
        // Only what shows is built: at rest the page is under the window.
        if self.state.view != View::Title || self.motion.drawer_top() + self.low_top() > f.h {
            return None;
        }
        if !self.page.unfolded && self.drag.is_none() {
            return None;
        }
        let film = self.film().filter(|film| film.id == self.page.sheet.id && self.page.ready)?;
        let t = theme(cx);
        let sheet = &self.page.sheet;
        let mut parts: Vec<AnyElement> = vec![self.about(film, cx)];
        if self.tab() != Some(Tab::Cast) && !sheet.cast.is_empty() {
            let count = sheet.cast.len();
            let head = self.line_head("cast", tr("Distribution", "Cast").to_owned(), count, layout::MEMBER_W, cx);
            let strip = self.strip("cast", count, layout::MEMBER_W, FACE_H, window, cx, |this, k, window, cx| {
                let member = &this.page.sheet.cast[k];
                let who = member.clone();
                div()
                    .id(("member", k))
                    .debug_selector(|| format!("member-{k}"))
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(member.name.clone())
                    .relative()
                    .w(px(layout::MEMBER_W))
                    .h(px(FACE_H))
                    .rounded(px(12.))
                    .tab_index(0)
                    .focus_visible(|s| s.bg(t.raised))
                    .cursor_pointer()
                    .child(face(member, 0., 0., 1., window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.dragged() {
                            this.open_person(who.id.clone(), who.name.clone(), who.photo.clone(), cx);
                        }
                    }))
                    .into_any_element()
            });
            parts.push(div().child(head).child(strip).into_any_element());
        }
        let other = |k: &usize| *k != self.state.current;
        let maker = film.makers().next().map(str::to_owned);
        let of_maker: Vec<usize> = maker.as_ref().map_or_else(Vec::new, |name| {
            let all = self.library.titles.iter().enumerate();
            all.filter(|(_, title)| title.makers().any(|m| m == name)).map(|(k, _)| k).filter(other).collect()
        });
        if let Some(name) = maker.filter(|_| !of_maker.is_empty()) {
            let name = format!("{} {name}", tr("De", "By"));
            let line = Line { id: "same-maker", name, titles: &of_maker, width: 144. };
            parts.push(self.line(line, window, cx));
        }
        let similar: Vec<usize> =
            sheet.similar.iter().filter_map(|id| self.library.on_silo(id)).filter(other).collect();
        if !similar.is_empty() {
            let name = tr("Dans le même esprit", "In the same spirit").to_owned();
            let line = Line { id: "similar", name, titles: &similar, width: 144. };
            parts.push(self.line(line, window, cx));
        }
        let within: Vec<usize> = (0..self.home.collections.len())
            .filter(|&k| self.home.collections[k].titles.contains(&self.state.current))
            .collect();
        if !within.is_empty() {
            let names = within.into_iter().map(|k| {
                let c = &self.home.collections[k];
                div()
                    .id(("within", k))
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .cursor_pointer()
                    .tab_index(0)
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(c.name.clone())
                    .rounded(px(8.))
                    .focus_visible(|s| s.bg(t.raised))
                    .group("within")
                    .child(
                        div()
                            .heading(24., "Geist T25")
                            .line_height(px(40.))
                            .text_color(t.muted)
                            .group_hover("within", |s| s.text_color(t.fg))
                            .child(c.name.clone()),
                    )
                    .child(div().body(13.5).text_color(t.muted).child(c.titles.len().to_string()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.dragged() {
                            this.open_collection(k, window, cx);
                        }
                    }))
            });
            let names: Vec<_> = names.collect();
            let head = div().h(px(38.)).section().text_color(t.fg).child(tr("Collections", "Collections"));
            let all = div().flex().flex_wrap().gap_x(px(28.)).children(names);
            parts.push(div().child(head).child(all).into_any_element());
        }
        if !film.is_series() {
            let head = div().h(px(38.)).section().text_color(t.fg).child(tr("Fichier", "File"));
            let facts = data::details(film, &sheet.facts).into_iter().map(|(name, value)| {
                div()
                    .w(px(((f.content() - 4. * 28.) / 5.).floor()))
                    .child(div().body(13.5).text_color(t.muted).child(name))
                    .child(div().mt(px(2.)).medium(14.5).text_color(t.fg).truncate().child(value))
            });
            let facts: Vec<_> = facts.collect();
            let all = div().flex().flex_wrap().gap_x(px(28.)).gap_y(px(18.)).children(facts);
            parts.push(div().child(head).child(all).into_any_element());
        }
        let height = self.page.height.clone();
        let measure = canvas(move |bounds, _, _| height.set(bounds.size.height.into()), |_, (), _, _| ());
        let page = div()
            .absolute()
            .left(px(LEFT))
            .top(px(self.low_top() - self.motion.low()))
            .w(px(f.content()))
            .opacity(self.motion.scene_head.alpha())
            .flex()
            .flex_col()
            .gap(px(40.))
            .child(measure.absolute().size_full())
            .children(parts);
        Some(page.into_any_element())
    }

    /// The story on the left, who made it on the right.
    fn about(&self, film: &Title, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx);
        let tagline = Some(self.page.sheet.tagline.clone()).filter(|text| !text.is_empty());
        let wide = (self.motion.frame.content() - layout::ABOUT_FACTS - 60.).min(680.);
        let story = div()
            .flex_none()
            .w(px(wide))
            .children(tagline.map(|text| {
                div().mb(px(10.)).heading(21., "Geist T25").line_height(px(28.)).text_color(t.fg).child(text)
            }))
            .child(
                div()
                    .body(15.5)
                    .line_height(px(25.))
                    .text_color(t.fg)
                    .child(Paragraph::new(film.overview.clone(), wide)),
            );
        let facts = data::about(film, &self.page.sheet).into_iter().map(|(name, value)| {
            div()
                .flex()
                .gap(px(16.))
                .child(div().flex_none().w(px(120.)).body(14.5).text_color(t.muted).child(name))
                .child(div().flex_1().min_w_0().medium(14.5).text_color(t.fg).child(value))
        });
        let facts = div()
            .flex_none()
            .w(px(layout::ABOUT_FACTS))
            .flex()
            .flex_col()
            .gap(px(7.))
            .children(facts.collect::<Vec<_>>());
        div().flex().justify_between().gap(px(60.)).child(story).child(facts).into_any_element()
    }

    // ---- drawing -------------------------------------------------------------------------

    /// What the drawer shows under a title, except the cards.
    pub(super) fn title_low(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let opacity = self.motion.scene_head.alpha();
        let film = self.film().filter(|f| opacity > 0.02 && f.id == self.page.sheet.id)?;
        let t = theme(cx);
        let screen = cx.entity().downgrade();
        let scroll = self.motion.low();
        let mut low = div()
            .absolute()
            .left(px(LEFT))
            .top(px(-scroll))
            .w(px(self.motion.frame.content()))
            .h_full()
            .opacity(opacity);
        let head = |segments: Segments| {
            div().absolute().left_0().top(px(20.)).flex().items_center().gap(px(10.)).child(segments)
        };
        let heading =
            |name: &str| div().absolute().left_0().top(px(25.)).section().text_color(t.fg).child(name.to_owned());
        if self.page.strip && !film.is_series() {
            return Some(low.child(heading(tr("Scènes", "Scenes"))).into_any_element());
        }
        let open = self.state.open;
        if self.state.view == View::Title && self.page.ready {
            let (label, icon) = match open {
                true => (tr("Replier", "Fold"), "fold"),
                false => (tr("Toute la fiche", "Full page"), "up"),
            };
            let unfold = Button::new("unfold", Look::Bare)
                .label(label)
                .icon(icon)
                .small()
                .on_click(cx.listener(move |this, _, _, cx| this.unfold(!open, cx)));
            low = low.child(div().absolute().right_0().top(px(21.)).child(unfold));
        }
        if film.is_series() {
            let seasons = &self.page.sheet.seasons;
            let current = self.season()?;
            let at = seasons.iter().position(|s| s.number == current.number).unwrap_or(0);
            let named = seasons.len() <= NAMED_SEASONS;
            let names: Vec<String> = seasons.iter().map(|s| season_name(s.number, named)).collect();
            let all: Vec<String> = self.episodes().map(|e| e.id.clone()).collect();
            let seen = !all.is_empty() && self.episodes().all(|e| e.seen);
            let whole = (!all.is_empty() && self.state.view == View::Title).then(|| {
                let name = match seen {
                    true => tr("Marquer la saison non vue", "Mark the season as not watched"),
                    false => tr("Marquer la saison vue", "Mark the season as watched"),
                };
                Button::new("season-seen", Look::Tile)
                    .small()
                    .icon("check")
                    .name(name)
                    .on(seen)
                    .disabled(self.offline)
                    .on_click(cx.listener(move |this, _, _, cx| this.mark_episodes(all.clone(), !seen, cx)))
            });
            let head = |segments| head(segments).children(whole);
            low = low.child(head(Segments::new("seasons", names, at, move |i, _, cx| {
                _ = screen.update(cx, |this, cx| {
                    this.state.season = this.page.sheet.seasons.get(i).map(|s| s.number);
                    (this.state.tx, this.state.hot_card) = (0., None);
                    this.changed(cx);
                });
            })));
            let (number, state) = (current.number, current.state);
            let text = match state {
                SeasonState::Here => return Some(low.into_any_element()),
                SeasonState::Requested => format!("{} {}", season_name(number, true), tr("demandée", "requested")),
                SeasonState::Missing if crate::i18n::french() => format!("La saison {number} n’est pas sur Silo"),
                SeasonState::Missing => format!("Season {number} is not on Silo"),
            };
            low = low.child(div().absolute().left_0().top(px(98.)).body(16.).text_color(t.fg).child(text));
            if state == SeasonState::Missing {
                let ask = Button::new("ask", Look::Primary)
                    .label(tr("Demander", "Request"))
                    .disabled(self.offline || self.page.asking.is_some())
                    .on_click(cx.listener(move |this, _, _, cx| this.request_season(number, cx)));
                low = low.child(div().absolute().left_0().top(px(132.)).child(ask));
            }
            return Some(low.into_any_element());
        }
        let name = match self.tab()? {
            Tab::Cast => tr("Distribution", "Cast"),
            _ => tr("Scènes", "Scenes"),
        };
        Some(low.child(heading(name)).into_any_element())
    }

    /// The cards under a title. They come from under the window, as posters do.
    pub(super) fn cards(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        // The open page scrolls: they go under the edge of the drawer.
        let edge = if self.state.view == View::Title { self.motion.drawer_top() + layout::GRIP } else { 0. };
        let cards = self.all_cards(edge, window, cx);
        let f = self.motion.frame;
        let clip = div().absolute().left_0().top(px(edge)).w(px(f.w)).h(px((f.h - edge).max(0.))).overflow_hidden();
        (!cards.is_empty()).then(|| clip.children(cards))
    }

    /// `edge` is the top of what holds them.
    fn all_cards(&self, edge: f32, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let f = self.motion.frame;
        let shown = |k: usize| {
            let (x, y) = (self.motion.card_x(k), self.motion.card_y(k)?);
            (x < f.w && x + CARD_W > 0. && y < f.h && y + CARD_H + 40. > edge).then_some((
                k,
                x,
                y,
                self.motion.cards[k].scale.get(),
            ))
        };
        let places: Vec<_> = (0..self.motion.cards.len()).filter_map(shown).collect();
        let sheet = &self.page.sheet;
        if self.state.strip.people {
            let faces = places
                .into_iter()
                .filter_map(|(k, x, y, s)| Some(face(sheet.cast.get(k)?, x, y - edge, s, window, cx)));
            return faces.collect();
        }
        let minutes = self.film().map_or(0., |f| f.minutes);
        let moving = |k: usize| !(self.motion.cards[k].y.at_rest() && self.motion.cards[k].scale.at_rest());
        let episodes: Vec<&Episode> = self.episodes().collect();
        let cards = places.into_iter().filter_map(|(k, x, y, s)| {
            if let Some(e) = episodes.get(k) {
                let progress = if e.seen { 1. } else { e.progress };
                return Some(still(
                    e.image.as_ref(),
                    format!("{}. {}", e.number, e.name),
                    progress,
                    x,
                    y,
                    s,
                    moving(k),
                    window,
                    cx,
                ));
            }
            let scene = sheet.scenes.get(k)?;
            Some(still(
                Some(&scene.image),
                library::text::clock(scene.at * minutes * 60.),
                0.,
                x,
                y,
                s,
                moving(k),
                window,
                cx,
            ))
        });
        cards.collect()
    }

    pub(super) fn person_front(&self, room: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let person = &self.page.person;
        let titles = &self.state.starring;
        let films = titles.iter().filter_map(|&k| self.library.titles.get(k)).all(|t| t.kind == Kind::Film);
        let (one, many) =
            if films { (("film", "movie"), ("films", "movies")) } else { (("titre", "title"), ("titres", "titles")) };
        let note = format!("{} {}", count(titles.len(), one, many), tr("dans ta bibliothèque", "in your library"));
        let photo = person.photo.as_ref().and_then(|a| art::get(a, 270., 405., window, cx));
        let back = square("back", tr("Retour", "Back"), "left", 42., (night::card(), night::raised(), night::ink()));
        let who = div()
            .min_w_0()
            .child(div().heading(36., "Geist T35").truncate().text_color(night::ink()).child(person.name.clone()))
            .when(!titles.is_empty(), |d| d.child(div().mt(px(6.)).body(15.).text_color(night::muted()).child(note)));
        let head = div()
            .h(px(PERSON_HEAD))
            .pt(px(8.))
            .flex()
            .gap(px(24.))
            .child(back.on_click(cx.listener(|this, _, _, cx| this.back_up(cx))))
            .child(div().flex_none().w(px(180.)).h(px(270.)).child(art::cover(photo, 16., &theme(cx))))
            .child(div().flex_1().min_w_0().h(px(270.)).flex().items_center().child(who));
        let columns = (((room + LARGE_GAP) / (LARGE.0 + LARGE_GAP)) as usize).max(1);
        let gap = if columns > 1 { (room - columns as f32 * LARGE.0) / (columns - 1) as f32 } else { 0. };
        let shown = Shown::new(&self.front.person, window);
        let lines = titles.chunks(columns).enumerate().map(|(k, line)| {
            let posters: Vec<_> = match shown.near(PERSON_HEAD + k as f32 * LARGE_LINE, LARGE_LINE) {
                true => line.iter().map(|&t| self.front_poster("starring", t, LARGE, window, cx)).collect(),
                false => Vec::new(),
            };
            div().flex_none().h(px(LARGE_LINE)).flex().gap(px(gap)).children(posters)
        });
        let lines: Vec<_> = lines.collect();
        div()
            .id("person")
            .track_scroll(&self.front.person)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(EDGE))
            .pb(px(40.))
            .child(div().w(px(room)).flex().flex_col().child(head).children(lines))
            .into_any_element()
    }

    /// The titles of the person whose page is open, by their number.
    pub(super) fn refresh_person(&mut self) {
        if self.state.page == Page::Person && self.state.view == View::Home {
            self.state.starring = self.page.person.titles.iter().filter_map(|key| self.library.find(key)).collect();
        }
    }
}

pub(super) fn season_name(number: u32, named: bool) -> String {
    match number {
        0 => tr("Bonus", "Specials").to_owned(),
        n if named => format!("{} {n}", tr("Saison", "Season")),
        n => n.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn still(
    image: Option<&Art>,
    caption: String,
    progress: f32,
    x: f32,
    y: f32,
    scale: f32,
    moving: bool,
    window: &Window,
    cx: &Context<Screen>,
) -> AnyElement {
    let t = theme(cx);
    let image = image.and_then(|a| art::get(a, CARD_W, CARD_H, window, cx));
    let (dx, dy) = (CARD_W * (scale - 1.) / 2., CARD_H * (scale - 1.) / 2.);
    let mut tile = Tile::new([x - dx, y - dy, CARD_W + 2. * dx, CARD_H + 2. * dy], 12., image);
    tile.progress = progress;
    tile.moving = moving;
    tile.captions.push(Caption {
        text: caption.into(),
        size: 13.,
        width: CARD_W - 2.,
        at: (1. + dx, 126. + dy),
        color: t.fg.into(),
    });
    tile.draw(&t).into_any_element()
}

fn face(
    member: &library::sheet::Member,
    x: f32,
    y: f32,
    scale: f32,
    window: &Window,
    cx: &Context<Screen>,
) -> AnyElement {
    let t = theme(cx);
    let image = member.photo.as_ref().and_then(|a| art::get(a, 270., 405., window, cx));
    let (dx, dy) = (FACE_W * (scale - 1.) / 2., FACE_H * (scale - 1.) / 2.);
    div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .child(
            div()
                .absolute()
                .left(px(-dx))
                .top(px(-dy))
                .w(px(FACE_W + 2. * dx))
                .h(px(FACE_H + 2. * dy))
                .child(art::cover_at(image, 12., 0.2, &t)),
        )
        .child(
            div()
                .absolute()
                .left(px(FACE_W + 12.))
                .top(px(4.))
                .w(px(layout::MEMBER_W - FACE_W - 12.))
                .child(
                    div()
                        .medium(14.)
                        .line_height(px(17.5))
                        .text_color(t.fg)
                        .child(Paragraph::new(member.name.clone(), layout::MEMBER_W - FACE_W - 12.).lines(2)),
                )
                .child(
                    div()
                        .mt(px(3.))
                        .body(13.)
                        .line_height(px(17.))
                        .text_color(t.muted)
                        .child(Paragraph::new(member.role.clone(), layout::MEMBER_W - FACE_W - 12.).lines(3)),
                ),
        )
        .into_any_element()
}
