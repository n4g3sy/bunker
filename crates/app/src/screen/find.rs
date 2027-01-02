//! The search over everything: titles, people, pages. The picture follows what is chosen.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, Focusable, MouseButton, MouseMoveEvent, Task, Window, div, px};
use library::model::Only;
use library::text::fold;
use library::{Art, Kind, Section};
use silo::together::Invite;
use ui::anim::use_spring;
use ui::spring::Tune;
use ui::theme::{Type, theme};
use ui::{TextField, art, icon};

use super::Screen;
use super::parts::{LIVE, RAIL};
use crate::data;
use crate::i18n::{count, tr};
use crate::layout::{FIND_INPUT, FIND_ROW, FIND_TOP, FIND_W};
use crate::meter;
use crate::state::{Page, View};

/// The picture follows after this long on a title.
const FOLLOW: Duration = Duration::from_millis(120);
const TITLES: usize = 4;
const PEOPLE: usize = 3;
const NAMES: usize = 2;
const LINES: usize = 8;
const PAD: f32 = 10.;

#[derive(Clone, PartialEq)]
enum What {
    Title(usize),
    Person(String),
    Page(usize),
    /// What a director made, or the titles of a genre.
    Wall(Page, Only),
    Random,
    /// One that is not in the rail.
    Dated(Page),
    Profile,
    /// Asks for the code of a room, or goes in it with the one that was typed.
    Join,
    Enter,
    /// The room this window is in.
    Company,
    /// Nothing here has this name: it can be asked for.
    Request,
}

struct Hit {
    what: What,
    name: String,
    note: String,
    art: Option<Art>,
    icon: &'static str,
}

type Somebody = (String, String, Option<Art>);

pub(super) struct Find {
    pub field: Entity<TextField>,
    hits: Vec<Hit>,
    at: usize,
    /// The field is for the code of a room.
    joining: bool,
    /// Where the user was, and the title in the picture then.
    before: Option<(View, Option<String>)>,
    people: Vec<Somebody>,
    reading: Task<()>,
    following: Task<()>,
}

impl Find {
    #[cfg(test)]
    pub fn names(&self) -> Vec<String> {
        self.hits.iter().map(|hit| hit.name.clone()).collect()
    }

    pub fn new(cx: &mut Context<Screen>) -> Self {
        Self {
            field: cx.new(|cx| TextField::new(Self::asks(false), cx)),
            hits: Vec::new(),
            at: 0,
            joining: false,
            before: None,
            people: Vec::new(),
            reading: Task::ready(()),
            following: Task::ready(()),
        }
    }

    fn asks(joining: bool) -> &'static str {
        match joining {
            true => tr("Code ou lien de la séance", "Code or link of the session"),
            false => tr("Film, série, personne", "Movie, series, person"),
        }
    }
}

impl Screen {
    /// Opens the search on what was typed.
    pub(super) fn open_find(&mut self, typed: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.state.view, View::Home | View::Title) {
            return;
        }
        let current = self.library.titles.get(self.state.current).map(|t| t.id.clone());
        self.find.before = Some((self.state.view, current));
        self.state.view = View::Find;
        (self.state.rail_open, self.state.hot, self.state.hot_card) = (false, None, None);
        (self.hover, self.hovered) = (None, None);
        self.ask_find(false, typed, cx);
        window.focus(&self.find.field.focus_handle(cx), cx);
        // Even when the text did not change.
        self.find_typed(cx);
        self.changed(cx);
    }

    /// The view that the search is over.
    pub(super) fn found_from(&self) -> View {
        self.find.before.as_ref().map_or(View::Home, |(view, _)| *view)
    }

    /// What the field is for.
    fn ask_find(&mut self, joining: bool, typed: &str, cx: &mut Context<Self>) {
        self.find.joining = joining;
        self.find.field.update(cx, |field, cx| {
            field.set_placeholder(Find::asks(joining));
            field.set_text(typed.to_owned(), cx);
        });
    }

    /// Back to where the search was opened from. What follows shows it.
    fn leave_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((view, current)) = self.find.before.take() else { return };
        self.find.following = Task::ready(());
        self.state.view = view;
        if let Some(title) = current.and_then(|id| self.library.find(&id)) {
            self.state.current = title;
        } else if view == View::Title {
            self.state.back();
        }
        window.focus(&self.focus, cx);
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_find(window, cx);
        self.side = 0.;
        self.changed(cx);
    }

    pub(super) fn find_typed(&mut self, cx: &mut Context<Self>) {
        if self.state.view != View::Find {
            return;
        }
        let query = self.find.field.read(cx).text().trim().to_owned();
        self.find.people.clear();
        self.find.at = 0;
        self.list_hits(&query);
        self.follow_hit(cx);
        self.find.reading = Task::ready(());
        if query.is_empty() || self.find.joining {
            return;
        }
        let Some(backend) = &self.backend else {
            self.find.people = self.sample_people(&query);
            return self.list_hits(&query);
        };
        let Some(db) = backend.db() else { return };
        let asked = query.clone();
        let read =
            backend.run(async move { tokio::task::spawn_blocking(move || db.people(&asked, PEOPLE)).await.ok()?.ok() });
        self.find.reading = cx.spawn(async move |this, cx| {
            let people = read.await.flatten().unwrap_or_default();
            _ = this.update(cx, |this, cx| {
                this.find.people = people;
                this.list_hits(&query);
                this.follow_hit(cx);
                cx.notify();
            });
        });
    }

    /// The library was read again: its titles have new numbers.
    pub(super) fn find_again(&mut self, cx: &mut Context<Self>) {
        if self.state.view == View::Find {
            let query = self.find.field.read(cx).text().trim().to_owned();
            self.list_hits(&query);
        }
    }

    fn sample_people(&self, query: &str) -> Vec<Somebody> {
        let query = fold(query);
        let mut people: Vec<Somebody> = Vec::new();
        for member in self.library.sheets.values().flat_map(|s| &s.cast) {
            if fold(&member.name).contains(&query) && !people.iter().any(|p| p.0 == member.id) {
                people.push((member.id.clone(), member.name.clone(), member.photo.clone()));
            }
        }
        people.sort_by(|a, b| a.1.cmp(&b.1));
        people.truncate(PEOPLE);
        people
    }

    fn list_hits(&mut self, query: &str) {
        let since = std::time::Instant::now();
        let invite = Invite::read(query).filter(|_| self.together.can.join && self.together.party.is_none());
        let enter = Hit {
            what: What::Enter,
            name: tr("Rejoindre la séance", "Join the session").to_owned(),
            note: match &invite {
                Some(Invite::Code(code)) => code.clone(),
                _ => tr("Lien", "Link").to_owned(),
            },
            art: None,
            icon: "people",
        };
        // A link is nothing else. A code can be a word.
        if self.find.joining || matches!(invite, Some(Invite::Token(_))) {
            (self.find.at, self.find.hits) = (0, invite.map(|_| enter).into_iter().collect());
            return;
        }
        let q = fold(query);
        let titles = &self.library.titles;
        let found: Vec<usize> = if q.is_empty() {
            self.library.resume.iter().copied().take(TITLES).collect()
        } else {
            // Those that start with it first, then those that have a word that does.
            let inside = format!(" {q}");
            let rank = |i: &usize| {
                let name = &titles[*i].folded;
                if name.starts_with(&q) { 0 } else { 2 - name.contains(&inside) as u8 }
            };
            let mut all: Vec<usize> = (0..titles.len()).filter(|&i| titles[i].folded.contains(&q)).collect();
            all.sort_by_key(rank);
            all.truncate(TITLES);
            all
        };
        let titles = found.into_iter().map(|i| {
            let t = &titles[i];
            let note = match (t.is_series(), t.year) {
                (true, _) => tr("Série", "Series").to_owned(),
                (_, 0) => String::new(),
                (_, year) => year.to_string(),
            };
            Hit { what: What::Title(i), name: t.title.clone(), note, art: t.poster.clone(), icon: "film" }
        });
        let people = self.find.people.iter().map(|(id, name, photo)| Hit {
            what: What::Person(id.clone()),
            name: name.clone(),
            note: tr("Distribution", "Cast").to_owned(),
            art: photo.clone(),
            icon: "heart",
        });
        let names = self.named(&q);
        let plain =
            |what, name: &str, note: &str, icon| Hit { what, name: name.into(), note: note.into(), art: None, icon };
        let mut actions: Vec<Hit> = RAIL
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, &(icon, fr, en))| plain(What::Page(i), tr(fr, en), tr("Page", "Page"), icon))
            .collect();
        let page = tr("Page", "Page");
        actions.push(plain(What::Dated(Page::Calendar), tr("Calendrier", "Calendar"), page, "calendar"));
        actions.push(plain(What::Dated(Page::History), tr("Historique", "History"), page, "history"));
        let action = tr("Action", "Action");
        actions.push(plain(What::Random, tr("Un film au hasard", "A random movie"), action, "shuffle"));
        if self.client().is_some() {
            actions.push(plain(What::Profile, tr("Changer de profil", "Switch profile"), action, "home"));
        }
        if self.together.party.is_some() {
            actions.push(plain(What::Company, tr("Séance en cours", "Current session"), action, "people"));
        } else if self.together.can.join {
            actions.push(plain(What::Join, tr("Rejoindre une séance", "Join a session"), action, "people"));
        }
        actions.retain(|a| fold(&a.name).contains(&q));
        let mut hits: Vec<Hit> = titles.chain(names).chain(people).chain(actions).take(LINES).collect();
        if hits.is_empty() {
            hits.extend(invite.map(|_| enter));
            let name = format!("{} « {query} »", tr("Demander", "Request"));
            hits.push(plain(What::Request, &name, tr("Pas dans ta bibliothèque", "Not in your library"), "inbox"));
        }
        // More lines may come above the chosen one.
        let chosen = self.find.hits.get(self.find.at).map(|h| h.what.clone()).filter(|_| self.find.at > 0);
        self.find.at = chosen.and_then(|c| hits.iter().position(|h| h.what == c)).unwrap_or(0);
        self.find.hits = hits;
        meter::took("search", since);
    }

    /// The directors and the genres whose name has a word that starts with `q`.
    fn named(&self, q: &str) -> Vec<Hit> {
        if q.chars().count() < 2 {
            return Vec::new();
        }
        let inside = format!(" {q}");
        let starts = |name: &str| {
            let name = fold(name);
            name.starts_with(q) || name.contains(&inside)
        };
        let films = [
            (Page::Films, Section::Films, ("film", "movie"), ("films", "movies")),
            (Page::Series, Section::Series, ("série", "series"), ("séries", "series")),
            (Page::Anime, Section::Anime, ("animé", "anime title"), ("animés", "anime titles")),
        ];
        let (mut makers, mut genres) = (Vec::new(), Vec::new());
        for (page, kind, one, many) in films {
            let hit = |only, name: &str, titles: &[usize], icon| Hit {
                what: What::Wall(page, only),
                name: name.to_owned(),
                note: count(titles.len(), one, many),
                art: None,
                icon,
            };
            for (name, titles) in self.library.makers(kind).iter().filter(|(name, _)| starts(name)) {
                makers.push(hit(Only { maker: Some(name.clone()), ..Only::default() }, name, titles, "film"));
            }
            for (name, titles) in self.library.genres(kind).iter().filter(|(name, _)| starts(data::genre(name))) {
                let only = Only { genre: Some(name.clone()), ..Only::default() };
                genres.push(hit(only, data::genre(name), titles, "grid"));
            }
        }
        makers.truncate(NAMES);
        genres.truncate(NAMES);
        makers.into_iter().chain(genres).collect()
    }

    /// The page of a film nobody has seen here yet, never the one that is open.
    pub(super) fn open_random(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let all = |new: bool| -> Vec<usize> {
            let titles = self.library.titles.iter().enumerate();
            let wanted = titles.filter(|(i, t)| {
                let started = t.seen || t.progress > 0.;
                t.kind == kind && *i != self.state.current && self.playable(t) && !(new && started)
            });
            wanted.map(|(i, _)| i).collect()
        };
        let mut found = all(true);
        if found.is_empty() {
            found = all(false);
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        if let Some(&title) = found.get(now.subsec_micros() as usize % found.len().max(1)) {
            self.open_title(title, window, cx);
        }
    }

    fn follow_hit(&mut self, cx: &mut Context<Self>) {
        self.find.following = match self.find.hits.get(self.find.at).map(|h| &h.what) {
            Some(&What::Title(_)) => cx.spawn(async move |this, cx| {
                cx.background_executor().timer(FOLLOW).await;
                _ = this.update(cx, |this, cx| {
                    let Some(&What::Title(title)) = this.find.hits.get(this.find.at).map(|h| &h.what) else { return };
                    if this.state.view == View::Find && this.state.current != title {
                        this.state.current = title;
                        this.side = 0.;
                        this.changed(cx);
                    }
                });
            }),
            _ => Task::ready(()),
        };
    }

    fn mark_hit(&mut self, k: usize, cx: &mut Context<Self>) {
        if k != self.find.at {
            self.find.at = k;
            self.follow_hit(cx);
            cx.notify();
        }
    }

    /// Returns whether the key means something.
    pub(super) fn find_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let count = self.find.hits.len().max(1);
        match key {
            "escape" => self.close_find(window, cx),
            "down" => self.mark_hit((self.find.at + 1) % count, cx),
            "up" => self.mark_hit((self.find.at + count - 1) % count, cx),
            "enter" => self.run_hit(self.find.at, window, cx),
            _ => return false,
        }
        true
    }

    fn run_hit(&mut self, k: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hit) = self.find.hits.get(k) else { return };
        let what = hit.what.clone();
        let query = self.find.field.read(cx).text().trim().to_owned();
        match what {
            What::Join => {
                self.ask_find(true, "", cx);
                return self.find_typed(cx);
            }
            // The field stays until the room answers: a wrong letter is quickly changed.
            What::Enter => {
                return Invite::read(&query).into_iter().for_each(|invite| self.join_room(invite, window, cx));
            }
            _ => self.leave_find(window, cx),
        }
        match what {
            What::Title(title) => self.open_title(title, window, cx),
            What::Person(id) => {
                let known = self.find.people.iter().find(|p| p.0 == id).cloned();
                if let Some((id, name, photo)) = known {
                    self.open_person(id, name, photo, cx);
                }
            }
            What::Wall(page, only) => {
                self.go(page, window, cx);
                self.open_wall(only, window, cx);
            }
            What::Random => self.open_random(Kind::Film, window, cx),
            What::Page(LIVE) => self.open_live(window, cx),
            What::Page(i) => self.go(Page::from_tab(i), window, cx),
            What::Dated(page) => self.open_dated(page, window, cx),
            What::Profile => self.change_profile(window, cx),
            What::Company => self.unfold_company(cx),
            What::Request => self.search_requests(&query, window, cx),
            What::Join | What::Enter => {}
        }
    }

    pub(super) fn find_panel(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // It is there with the key that asks for it, and only its leaving is seen.
        let opacity = if self.state.view == View::Find { 1. } else { self.motion.find.alpha() };
        // Drawn from the first frame: a field that is not there loses the keyboard.
        if opacity < 0.02 && self.state.view != View::Find {
            return None;
        }
        let t = theme(cx);
        let f = self.motion.frame;
        let find = &self.find;
        let width = FIND_W.min(f.w - 48.);
        let goal = FIND_INPUT + find.hits.len() as f32 * FIND_ROW + PAD;
        let height = use_spring("find-height", goal, Tune::PANEL, window, cx);
        // The arrows move it many times a minute: it does not travel.
        let mark = find.at as f32 * FIND_ROW;
        let mut lines = Vec::new();
        for (k, hit) in find.hits.iter().enumerate() {
            let image = hit.art.as_ref().map(|a| art::get(a, 200., 300., window, cx));
            let image = match image {
                Some(image) => div().flex_none().w(px(30.)).h(px(44.)).child(art::cover(image, 5., &t)),
                None => {
                    let icon = icon(hit.icon, 20., t.muted);
                    div().flex_none().w(px(30.)).flex().justify_center().child(icon)
                }
            };
            let line = div()
                .id(("hit", k))
                .debug_selector(|| format!("hit-{k}"))
                .role(gpui::accesskit::Role::ListBoxOption)
                .aria_label(hit.name.clone())
                .relative()
                .flex()
                .items_center()
                .gap(px(14.))
                .w_full()
                .h(px(FIND_ROW))
                .px(px(14.))
                .cursor_pointer()
                .child(image)
                .child(div().flex_1().min_w_0().medium(15.).truncate().text_color(t.fg).child(hit.name.clone()))
                .child(div().flex_none().body(13.5).text_color(t.muted).child(hit.note.clone()))
                // Only when the pointer moves: lines that come under it do not take the choice from the keyboard.
                .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, cx| {
                    let at = ui::frame::inside(event.position, window);
                    if at != this.pointer {
                        this.pointer = at;
                        this.mark_hit(k, cx);
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| this.run_hit(k, window, cx)));
            lines.push(line);
        }
        let mark = (!lines.is_empty())
            .then(|| div().absolute().left_0().right_0().top(px(mark)).h(px(FIND_ROW)).rounded(px(13.)).bg(t.tile));
        let panel = div()
            .id("find")
            .absolute()
            .left(px((f.w - width) / 2.))
            .top(px(FIND_TOP))
            .w(px(width))
            .h(px(height))
            .rounded(px(22.))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .shadow_2xl()
            .overflow_hidden()
            .opacity(opacity)
            // While it leaves, a click is for what is under it.
            .when(self.state.view == View::Find, |d| {
                d.occlude().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            })
            .child(
                div()
                    .h(px(FIND_INPUT))
                    .px(px(24.))
                    .flex()
                    .items_center()
                    .body(20.)
                    .text_color(t.fg)
                    .child(div().w_full().child(find.field.clone())),
            )
            .child(div().relative().mx(px(PAD)).children(mark).children(lines));
        Some(panel.into_any_element())
    }
}
