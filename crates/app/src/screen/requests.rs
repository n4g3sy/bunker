//! Asking for what the library does not have. Sending may start a download on the server: only ever on a click.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, Focusable, SharedString, Task, Window, div, px};
use library::{Art, Db, Remote, sync};
use silo::Client;
use silo::types::{
    DiscoverSection, MediaRequestCreate, RequestMediaDetail, RequestMediaResult, RequestMediaSeason, RequestMediaState,
};
use ui::anim::{Entrance, use_spring};
use ui::spring::Tune;
use ui::theme::{Type, alpha, mix, theme};
use ui::{Button, Look, Paragraph, TextField, art, icon};

use super::Screen;
use crate::asked::{Leave, Mark, Request, Stage};
use crate::backend::Account;
use crate::i18n::{count, tr};
use crate::layout::{self, ASK_H, ASK_HEAD, ASK_PITCH, ASK_TOP, ASK_W, Asks, Frame, LEFT, RIGHT};
use crate::state::Page as Open;

/// The server is asked once the user stops typing, or stops on a title.
const TYPING: Duration = Duration::from_millis(300);
const RESTING: Duration = Duration::from_millis(120);
const FIELD_W: f32 = 340.;

/// A title of the world: `movie` or `series`, and its TMDB identifier.
type Key = (String, i64);

pub(super) struct Page {
    pub field: Entity<TextField>,
    query: String,
    /// Who the answers are for: a profile may not see everything.
    of: Option<Account>,
    /// What the server proposes, and what it found.
    proposed: Vec<RequestMediaResult>,
    /// The themes of what is proposed, and how many titles each has.
    themes: Vec<(String, usize)>,
    /// The theme that is shown to its end.
    whole: Option<usize>,
    found: Vec<RequestMediaResult>,
    /// The answer to the current query is there.
    ready: bool,
    problem: Option<&'static str>,
    reading: Task<()>,
    chosen: Option<Key>,
    /// The request that is looked at, by its identifier.
    pub opened: Option<String>,
    /// Something is being done with it.
    pub acting: bool,
    detail: Option<RequestMediaDetail>,
    asking: Task<()>,
    picked: BTreeSet<u32>,
    sending: bool,
    /// Height of the column on the right, once drawn.
    tall: Rc<Cell<f32>>,
    pub entered: Entrance,
}

impl Page {
    pub fn new(cx: &mut Context<Screen>) -> Self {
        let placeholder = tr("Chercher un film ou une série", "Search for a movie or a series");
        Self {
            field: cx.new(|cx| TextField::new(placeholder, cx)),
            query: String::new(),
            of: None,
            proposed: Vec::new(),
            themes: Vec::new(),
            whole: None,
            found: Vec::new(),
            ready: false,
            problem: None,
            reading: Task::ready(()),
            chosen: None,
            opened: None,
            acting: false,
            detail: None,
            asking: Task::ready(()),
            picked: BTreeSet::new(),
            sending: false,
            tall: Rc::default(),
            entered: Entrance::now(),
        }
    }

    fn list(&self) -> &[RequestMediaResult] {
        if self.query.is_empty() { &self.proposed } else { &self.found }
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.list().len()
    }

    fn at(&self) -> Option<usize> {
        let (kind, id) = self.chosen.as_ref()?;
        self.list().iter().position(|r| r.tmdb_id == *id && r.media_type == *kind)
    }

    pub fn arranged(&self, f: Frame) -> Asks {
        if self.query.is_empty() {
            let groups: Vec<usize> = self.themes.iter().map(|t| t.1).collect();
            Asks::new(&groups, true, self.whole, f)
        } else {
            Asks::new(&[self.found.len()], false, None, f)
        }
    }

    /// A title is in the first theme that has it. Nothing to ask for: a film that is here, a series that is whole.
    fn propose(&mut self, sections: Vec<DiscoverSection>) {
        (self.proposed, self.themes, self.whole) = (Vec::new(), Vec::new(), None);
        for section in sections {
            let before = self.proposed.len();
            for one in section.results {
                let known = self.proposed.iter().any(|p| (p.tmdb_id, &p.media_type) == (one.tmdb_id, &one.media_type));
                if !known && one.request.reason.as_deref() != Some("already_available") {
                    self.proposed.push(one);
                }
            }
            if self.proposed.len() > before {
                self.themes.push((theme_name(&section.key, section.title), self.proposed.len() - before));
            }
        }
    }

    /// How far the column on the right scrolls.
    pub fn aside_max(&self, room: f32) -> f32 {
        (ASK_TOP + self.tall.get() + 24. - room).max(0.)
    }
}

/// The server names its own themes in English.
fn theme_name(key: &str, title: String) -> String {
    let known = match key {
        "trending_movies" => tr("Films du moment", "Trending movies"),
        "trending_series" => tr("Séries du moment", "Trending series"),
        "popular_movies" => tr("Films populaires", "Popular movies"),
        "popular_series" => tr("Séries populaires", "Popular series"),
        "upcoming_movies" => tr("Films à venir", "Upcoming movies"),
        "on_air_series" => tr("Séries en cours de diffusion", "Series on air"),
        _ => return title,
    };
    known.to_owned()
}

/// What an answer of the server is for.
enum Answer {
    Themes(Vec<DiscoverSection>),
    Found(Vec<RequestMediaResult>),
}

/// Whether a season can still be asked for.
fn open(season: &RequestMediaSeason) -> bool {
    season.availability != "available" && !season.requested
}

/// Why a title cannot be asked for.
fn reason(state: &RequestMediaState) -> &'static str {
    match state.reason.as_deref() {
        Some("already_available") => tr("Déjà sur Silo", "Already on Silo"),
        Some("already_requested") => tr("Déjà demandé", "Already requested"),
        Some("quota_exceeded") => tr("Tu as atteint ta limite de demandes", "You have reached your request limit"),
        Some("requests_disabled") => tr("Les demandes sont fermées", "Requests are closed"),
        Some("blocked") => tr("Ton profil ne peut pas demander ce titre", "Your profile cannot request this title"),
        _ => tr("Ce titre ne peut pas être demandé", "This title cannot be requested"),
    }
}

#[cfg(test)]
impl Page {
    pub fn described(&self) -> bool {
        self.detail.is_some()
    }
}

/// Sends a request. One title has one request at a time: a refusal for that reason may be about this very one, whose
/// answer was lost.
pub(super) async fn send(client: &Client, db: &Db, wanted: &MediaRequestCreate) -> silo::Result<()> {
    if let Err(error) = client.request(wanted).await {
        if !matches!(error, silo::Error::Refused { status: 409, .. }) {
            return Err(error);
        }
        let known = client.request_detail(&wanted.media_type, &wanted.tmdb_id.to_string()).await?;
        let asked = |n: &u32| known.seasons.iter().any(|s| s.season_number == *n && s.requested);
        if !known.request.requested_by_viewer || !wanted.seasons.iter().all(asked) {
            return Err(error);
        }
    }
    read_again(client, db).await;
    Ok(())
}

async fn read_again(client: &Client, db: &Db) {
    if let Err(error) = sync::requests(client, db).await {
        log::warn!("requests not up to date: {error}");
    }
}

fn hide(db: &Db, id: &str) {
    if let Err(error) = sync::hide_request(db, id) {
        log::error!("{error}");
    }
}

pub(super) fn refusal(error: &silo::Error) -> &'static str {
    match error {
        silo::Error::Refused { status: 409, .. } => {
            tr("Déjà demandé ou déjà sur Silo.", "Already requested, or already on Silo.")
        }
        silo::Error::Refused { status: 429, .. } => {
            tr("Tu as atteint ta limite de demandes.", "You have reached your request limit.")
        }
        // The answer is lost, and the request perhaps not.
        silo::Error::Offline => {
            tr("Silo n’a pas répondu. Regarde les demandes en cours.", "Silo did not answer. Check the requests.")
        }
        _ => tr("La demande n’est pas partie. Réessaie.", "Request not sent. Try again."),
    }
}

fn leave_label(leave: Leave) -> &'static str {
    match leave {
        Leave::Cancel => tr("Annuler la demande", "Cancel the request"),
        Leave::Forget => tr("Supprimer", "Delete"),
        Leave::Hide { .. } => tr("Retirer de la liste", "Remove from the list"),
    }
}

fn poster(path: Option<&str>) -> Option<Art> {
    silo::requests::poster(path?).map(|address| Art::Silo(Remote(address)))
}

impl Screen {
    pub(super) fn open_requests(&mut self, cx: &mut Context<Self>) {
        let account = self.backend.as_ref().and_then(|b| b.account.clone());
        if self.asks.of != account {
            let field = self.asks.field.clone();
            self.asks = Page { field, of: account, ..Page::new(cx) };
        }
        self.asks.entered = Entrance::now();
        self.unchoose(cx);
        self.look_for_requests(Duration::ZERO, cx);
    }

    pub(super) fn asks_typed(&mut self, cx: &mut Context<Self>) {
        let query = self.asks.field.read(cx).text().trim().to_owned();
        if query == self.asks.query {
            return;
        }
        self.asks.query = query;
        self.state.sy = 0.;
        self.unchoose(cx);
        self.look_for_requests(TYPING, cx);
    }

    pub(super) fn look_for_requests(&mut self, wait: Duration, cx: &mut Context<Self>) {
        self.asks.ready = false;
        let query = self.asks.query.clone();
        let Some(client) = self.client() else {
            self.asks.problem = Some(tr("Les demandes passent par un serveur Silo", "Requests need a Silo server"));
            return;
        };
        self.asks.reading = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let work = async move {
                match query.is_empty() {
                    true => client.suggestions().await.map(Answer::Themes),
                    false => client.search_requests(&query).await.map(Answer::Found),
                }
            };
            let Ok(Some(answer)) = this.update(cx, |this, _| Some(this.backend.as_ref()?.run(work))) else { return };
            let Some(answer) = answer.await else { return };
            _ = this.update(cx, |this, cx| {
                let page = &mut this.asks;
                page.ready = true;
                page.problem = match answer {
                    Ok(Answer::Themes(sections)) => {
                        page.propose(sections);
                        None
                    }
                    Ok(Answer::Found(list)) => {
                        page.found = list;
                        None
                    }
                    Err(error) => {
                        log::warn!("requests cannot be read: {error}");
                        Some(match error {
                            silo::Error::Refused { status: 403 | 404, .. } => {
                                tr("Les demandes sont fermées", "Requests are closed")
                            }
                            silo::Error::Offline => tr("Silo ne répond pas", "Silo does not answer"),
                            _ => tr("Les demandes ne se lisent pas", "Requests cannot be read"),
                        })
                    }
                };
                this.changed(cx);
            });
        });
    }

    fn unchoose(&mut self, cx: &mut Context<Self>) {
        let page = &mut self.asks;
        (page.chosen, page.detail, page.asking) = (None, None, Task::ready(()));
        page.opened = None;
        page.picked.clear();
        page.entered = Entrance::now();
        self.state.aside = 0.;
        self.changed(cx);
    }

    fn choose_request(&mut self, k: usize, cx: &mut Context<Self>) {
        let Some(one) = self.asks.list().get(k) else { return };
        let key = (one.media_type.clone(), one.tmdb_id);
        let again = self.asks.chosen.as_ref() == Some(&key);
        self.unchoose(cx);
        if again {
            return;
        }
        self.asks.chosen = Some(key.clone());
        // Asked for already: how far it is says more than the button that cannot be used.
        if let Some(known) = self.home.requests.iter().find(|r| r.key == key && r.stage == Stage::Coming) {
            self.asks.opened = Some(known.id.clone());
            return cx.notify();
        }
        let Some(client) = self.client() else { return };
        self.asks.asking = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESTING).await;
            let work = async move { client.request_detail(&key.0, &key.1.to_string()).await };
            let Ok(Some(answer)) = this.update(cx, |this, _| Some(this.backend.as_ref()?.run(work))) else { return };
            let Some(answer) = answer.await else { return };
            _ = this.update(cx, |this, cx| match answer {
                Ok(detail) => {
                    // What is missing is what the user came for. Not the specials, nor what is only announced: a
                    // request for it would stay open, and hold back the next one.
                    let today = jiff::Zoned::now().date().to_string();
                    let aired = |s: &&RequestMediaSeason| s.air_date.as_ref().is_some_and(|date| *date <= today);
                    let missing = detail.seasons.iter().filter(|s| s.season_number > 0 && open(s)).filter(aired);
                    this.asks.picked = missing.map(|s| s.season_number).collect();
                    this.asks.detail = Some(detail);
                    cx.notify();
                }
                Err(error) => {
                    log::warn!("a title cannot be read: {error}");
                    this.unchoose(cx);
                    this.complain(tr("Ce titre ne se lit pas. Réessaie.", "This title cannot be read. Try again."), cx);
                }
            });
        });
        cx.notify();
    }

    /// Shows a request, from its line.
    pub(super) fn open_request(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // What arrived is there to be watched.
        let known = self.home.requests.iter().find(|r| r.id == id && r.stage == Stage::Here);
        if let Some(title) = known.and_then(|r| r.title) {
            return self.open_title(title, window, cx);
        }
        if !(self.state.open && self.state.page == Open::Requests) {
            self.go(Open::Requests, window, cx);
        }
        self.unchoose(cx);
        self.asks.opened = Some(id.to_owned());
        cx.notify();
    }

    fn opened_request(&self) -> Option<&Request> {
        let id = self.asks.opened.as_ref()?;
        self.home.requests.iter().find(|r| r.id == *id)
    }

    /// The requests were read again: the one that was looked at may be gone.
    pub(super) fn follow_opened(&mut self, cx: &mut Context<Self>) {
        if self.asks.opened.is_some() && self.opened_request().is_none() {
            self.unchoose(cx);
        }
    }

    /// Takes a request back, or off the list.
    fn drop_request(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(leave) = self.home.requests.iter().find(|r| r.id == id).map(|r| r.leave) else { return };
        let id = id.to_owned();
        let refused = |error: &silo::Error| match error {
            // Whatever became of it, the list was read again.
            silo::Error::Refused { status: 409, .. } => {
                tr("Trop tard : la demande a déjà avancé.", "Too late: the request has moved on.")
            }
            silo::Error::Offline => tr("Silo ne répond pas.", "Silo does not answer."),
            _ => tr("Silo a refusé. Réessaie.", "Silo refused. Try again."),
        };
        self.act_on_request(cx, refused, async move |client, db| {
            match leave {
                Leave::Cancel => {
                    let done = client.cancel_request(&id).await;
                    // Even refused: it went further than what is on screen.
                    read_again(&client, &db).await;
                    return done;
                }
                Leave::Forget => match client.remove_request(&id).await {
                    // Gone already.
                    Ok(()) | Err(silo::Error::Refused { status: 404, .. }) => read_again(&client, &db).await,
                    // A part of it arrived: the server keeps it.
                    Err(silo::Error::Refused { status: 409, .. }) => hide(&db, &id),
                    Err(error) => return Err(error),
                },
                Leave::Hide { .. } => hide(&db, &id),
            }
            Ok(())
        });
    }

    /// Sends again a request that failed.
    fn request_again(&mut self, cx: &mut Context<Self>) {
        let Some((id, wanted)) = self.opened_request().and_then(|r| Some((r.id.clone(), r.again.clone()?))) else {
            return;
        };
        self.act_on_request(cx, refusal, async move |client, db| {
            send(&client, &db, &wanted).await?;
            // The new one takes its place.
            if let Err(error) = client.remove_request(&id).await {
                log::warn!("a failed request stays: {error}");
                hide(&db, &id);
            }
            read_again(&client, &db).await;
            Ok(())
        });
    }

    fn act_on_request<F>(
        &mut self,
        cx: &mut Context<Self>,
        refused: fn(&silo::Error) -> &'static str,
        act: impl FnOnce(Client, Db) -> F,
    ) where
        F: Future<Output = silo::Result<()>> + Send + 'static,
    {
        let Some(backend) = self.backend.as_ref().filter(|_| !self.asks.acting) else { return };
        let Some((client, db)) = backend.client.clone().zip(backend.db()) else { return };
        self.asks.acting = true;
        let done = backend.run(act(client, db));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = done.await;
            _ = this.update(cx, |this, cx| {
                this.asks.acting = false;
                if let Some(backend) = &this.backend {
                    backend.show_requests();
                }
                if let Some(Err(error)) = done {
                    log::warn!("a request cannot be changed: {error}");
                    this.complain(refused(&error), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show_hidden_requests(&mut self, cx: &mut Context<Self>) {
        self.act_on_request(cx, refusal, async move |_, db| {
            if let Err(error) = sync::show_hidden(&db) {
                log::error!("{error}");
            }
            Ok(())
        });
    }

    fn send_request(&mut self, cx: &mut Context<Self>) {
        let Some(detail) = self.asks.detail.clone().filter(|_| !self.asks.sending) else { return };
        let Some(backend) = &self.backend else { return };
        let Some((client, db)) = backend.client.clone().zip(backend.db()) else { return };
        let wanted = MediaRequestCreate {
            media_type: detail.media_type,
            tmdb_id: detail.tmdb_id,
            title: detail.title,
            year: detail.year,
            poster_path: detail.poster_path,
            seasons: self.asks.picked.iter().copied().collect(),
        };
        let key = (wanted.media_type.clone(), wanted.tmdb_id);
        self.asks.sending = true;
        cx.notify();
        let sent = backend.run(async move {
            send(&client, &db, &wanted).await?;
            // The page of the series says it too.
            for season in detail.library_content_id.iter().flat_map(|id| wanted.seasons.iter().map(move |s| (id, *s))) {
                if let Err(error) = db.ask(season.0, season.1) {
                    log::error!("{error}");
                }
            }
            Ok::<_, silo::Error>(())
        });
        cx.spawn(async move |this, cx| {
            let sent = sent.await;
            _ = this.update(cx, |this, cx| {
                this.asks.sending = false;
                match sent {
                    Some(Ok(())) => {
                        if let Some(backend) = &this.backend {
                            backend.show_again();
                        }
                        if this.asks.chosen.as_ref() == Some(&key) {
                            this.unchoose(cx);
                        }
                    }
                    Some(Err(error)) => {
                        log::warn!("a request was refused: {error}");
                        this.complain(refusal(&error), cx);
                    }
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Goes back one step inside the page. Returns whether there was one.
    pub(super) fn leave_request(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.asks.chosen.is_some() || self.asks.opened.is_some() {
            self.unchoose(cx);
        } else if !self.asks.field.read(cx).text().is_empty() {
            self.asks.field.update(cx, |field, cx| field.set_text("", cx));
            window.focus(&self.focus, cx);
        } else {
            return false;
        }
        true
    }

    pub(super) fn requests_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let f = self.motion.frame;
        let asks = self.asks.arranged(f);
        let Some(first) = asks.spots.first().map(|s| s.0) else { return };
        let to = match (key, self.asks.at()) {
            ("enter", _) => return,
            ("up", None) => return self.close(window, cx),
            (_, None) => first,
            (_, Some(k)) => match asks.next(k, key) {
                Some(to) => to,
                None => return self.unchoose(cx),
            },
        };
        if Some(to) != self.asks.at() {
            self.choose_request(to, cx);
        }
        self.state.sy = asks.follow(self.state.sy, to, f);
        self.changed(cx);
    }

    /// Opens the requests on a search.
    pub(super) fn search_requests(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.go(Open::Requests, window, cx);
        self.asks.field.update(cx, |field, cx| field.set_text(query.to_owned(), cx));
        window.focus(&self.asks.field.focus_handle(cx), cx);
    }

    // ---- drawing -------------------------------------------------------------------------

    pub(super) fn requests_page(&self, opacity: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx);
        let f = self.motion.frame;
        let page = &self.asks;
        let list = page.list();
        let columns = layout::ask_columns(f);
        let wide = columns as f32 * ASK_PITCH.0 - (ASK_PITCH.0 - ASK_W);
        let sy = self.motion.scroll();
        let chosen = page.at();
        let mut posters = Vec::new();
        let asks = page.arranged(f);
        for (k, x, y) in asks.visible(sy, f) {
            posters.push(self.ask_poster(k, &list[k], (x, y - sy), chosen, window, cx));
        }
        if page.query.is_empty() {
            posters.extend((0..page.themes.len()).map(|g| self.ask_theme(g, asks.heads[g] - sy, columns, cx)));
        }
        let name = match page.problem {
            Some(problem) if list.is_empty() || !page.query.is_empty() => problem.to_owned(),
            _ if page.ready && list.is_empty() && !page.query.is_empty() => {
                format!("{} « {} »", tr("Aucun résultat pour", "Nothing for"), page.query)
            }
            _ => tr("Demandes", "Requests").to_owned(),
        };
        // Above few posters, the heading takes the room there is before the column.
        let head_w = if columns < 3 { f.content() - layout::aside_w(f) - 35. } else { wide };
        let field = FIELD_W.min(head_w - 170.).max(150.);
        let head = div()
            .absolute()
            .left(px(LEFT))
            .top(px(26.))
            .w(px(head_w))
            .h(px(40.))
            .flex()
            .items_center()
            .gap(px(20.))
            .child(div().flex_1().min_w_0().page().truncate().text_color(t.fg).child(name))
            // Nobody to ask without a server.
            .children(self.client().is_some().then(|| {
                div()
                    .flex_none()
                    .w(px(field))
                    .h(px(40.))
                    .px(px(14.))
                    .rounded(px(12.))
                    .bg(t.raised)
                    .border_1()
                    .border_color(t.line)
                    .body(15.)
                    .text_color(t.fg)
                    .child(page.field.clone())
            }));
        // The lines go under the search, not over it.
        let below = |x: f32, w: f32| {
            div().absolute().left(px(x)).top(px(ASK_HEAD)).w(px(w)).h(px(f.h - ASK_HEAD)).overflow_hidden()
        };
        let aside_w = layout::aside_w(f);
        let aside = f.w - RIGHT - aside_w;
        let aside_sy = self.motion.aside_scroll();
        let tall = page.tall.clone();
        let column = div()
            .absolute()
            .left(px(10.))
            .top(px(ASK_TOP - ASK_HEAD - aside_sy))
            .w(px(aside_w))
            .flex()
            .flex_col()
            .on_children_prepainted(move |parts, _, _| {
                let ends = parts.first().zip(parts.last());
                tall.set(ends.map_or(0., |(first, last)| f32::from(last.bottom() - first.top())));
            })
            .children(self.ask_column(window, cx));
        div()
            .absolute()
            .inset_0()
            .opacity(opacity)
            .child(below(LEFT - 10., wide + 20.).children(posters).child(ui::veil(sy, cx)))
            .child(head)
            .child(below(aside - 10., aside_w + 20.).child(column).child(ui::veil(aside_sy, cx)))
            .into_any_element()
    }

    /// The name of a theme, and the way to the rest of it.
    fn ask_theme(&self, g: usize, y: f32, columns: usize, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.asks;
        let (name, count) = &page.themes[g];
        let whole = page.whole == Some(g);
        let more = (*count > layout::ASK_LINES * columns).then(|| {
            let label = if whole { tr("Réduire", "Show less") } else { tr("Tout voir", "See all") };
            Button::new(("ask-all", g), Look::Bare).small().label(label).on_click(cx.listener(move |this, _, _, cx| {
                this.asks.whole = if whole { None } else { Some(g) };
                this.unchoose(cx);
            }))
        });
        let e = if cx.reduce_motion() { 1. } else { self.page_in.at(g * 2 + 1, 18, 620) };
        div()
            .absolute()
            .left(px(10.))
            .top(px(ASK_TOP - ASK_HEAD + y + 26. * (1. - e)))
            .opacity(e)
            .h(px(32.))
            .flex()
            .items_center()
            .gap(px(4.))
            .child(div().section().whitespace_nowrap().text_color(theme(cx).fg).child(name.clone()))
            .children(more)
            .into_any_element()
    }

    /// What there is to know of a title before opening it.
    fn ask_note(&self, one: &RequestMediaResult) -> String {
        let known = self.home.requests.iter().find(|r| r.key.1 == one.tmdb_id && r.key.0 == one.media_type);
        match known.filter(|r| r.stage == Stage::Coming) {
            Some(Request { done: Some(done), .. }) => format!("{:.0} %", done * 100.),
            Some(_) => tr("Demandé", "Requested").to_owned(),
            None => match one.request.reason.as_deref() {
                Some("already_available") => tr("Sur Silo", "On Silo").to_owned(),
                Some("already_requested") => tr("Demandé", "Requested").to_owned(),
                _ => one.year.map(|y| y.to_string()).unwrap_or_default(),
            },
        }
    }

    fn ask_poster(
        &self,
        k: usize,
        one: &RequestMediaResult,
        (x, y): (f32, f32),
        chosen: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx);
        let id = |part: &str| SharedString::from(format!("{part}-{}-{}", one.media_type, one.tmdb_id));
        let up = use_spring(id("ask-up"), if chosen == Some(k) { 1. } else { 0. }, Tune::NAV, window, cx);
        let dim = if chosen.is_none_or(|c| c == k) { 1. } else { 0.45 };
        let dim = use_spring(id("ask-dim"), dim, Tune::FADE, window, cx).clamp(0., 1.);
        let e = if cx.reduce_motion() { 1. } else { self.page_in.at(k.min(20) + 2, 18, 620) };
        let grow = 0.04 * up;
        let image = poster(one.poster_path.as_deref()).and_then(|a| art::get(&a, ASK_W, ASK_H, window, cx));
        let missing = image.is_none();
        div()
            .id(id("ask"))
            .debug_selector(|| format!("ask-{k}"))
            .role(gpui::accesskit::Role::Button)
            .aria_label(one.title.clone())
            .absolute()
            .left(px(10. + x - ASK_W * grow / 2.))
            .top(px(ASK_TOP - ASK_HEAD + y - 8. * up - ASK_H * grow / 2. + 26. * (1. - e)))
            .w(px(ASK_W * (1. + grow)))
            .opacity(dim * e)
            .cursor_pointer()
            .child(div().relative().w_full().h(px(ASK_H * (1. + grow))).child(art::cover(image, 13., &t)).when(
                missing,
                |d| {
                    let title = div().absolute().inset_0().p(px(12.)).medium(14.).text_color(t.muted);
                    d.child(title.child(one.title.clone()))
                },
            ))
            .child(div().mt(px(9.)).medium(13.5).truncate().text_color(t.fg).child(one.title.clone()))
            .child(div().body(13.).truncate().text_color(t.muted).child(self.ask_note(one)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.dragged() {
                    this.choose_request(k, cx);
                }
            }))
            .into_any_element()
    }

    /// The right column: what is on its way, or the chosen title.
    fn ask_column(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let lines = match (self.opened_request(), self.asks.at()) {
            (Some(request), _) => self.request_lines(request, cx),
            (None, Some(k)) => self.ask_lines(&self.asks.list()[k], window, cx),
            (None, None) => self.waiting_lines(window, cx),
        };
        let reduced = cx.reduce_motion();
        let enter = |(i, line): (usize, AnyElement)| {
            let e = if reduced { 1. } else { self.asks.entered.at(i, 35, 480) };
            div().relative().w_full().top(px(14. * (1. - e))).opacity(e).child(line).into_any_element()
        };
        lines.into_iter().enumerate().map(enter).collect()
    }

    fn waiting_lines(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme(cx);
        let requests = &self.home.requests;
        let head = |text: &str, first: bool| {
            let head =
                div().mt(px(if first { 0. } else { 20. })).h(px(32.)).flex().items_center().section().text_color(t.fg);
            head.child(text.to_owned()).into_any_element()
        };
        let mut lines = Vec::new();
        if requests.is_empty() && self.client().is_some() {
            lines.push(head(tr("Aucune demande en cours", "No request in progress"), true));
        }
        for (i, r) in requests.iter().enumerate() {
            if i == 0 || requests[i - 1].stage != r.stage {
                let name = match r.stage {
                    Stage::Trouble => tr("À régler", "Needs attention"),
                    Stage::Coming => tr("En cours", "In progress"),
                    Stage::Here => tr("Arrivées", "Arrived"),
                };
                lines.push(head(name, i == 0));
            }
            let last = requests.get(i + 1).is_none_or(|next| next.stage != r.stage);
            lines.push(self.request_line(("waiting", i), r, last, true, window, cx));
        }
        if self.home.hidden > 0 {
            let label = match self.home.hidden {
                1 => tr("Afficher la demande retirée", "Show the removed request").to_owned(),
                n => format!("{} {n} {}", tr("Afficher les", "Show the"), tr("demandes retirées", "removed requests")),
            };
            let show = Button::new("show-removed", Look::Bare)
                .small()
                .label(label)
                .on_click(cx.listener(|this, _, _, cx| this.show_hidden_requests(cx)));
            // The text of the button is in line with the rows.
            lines.push(div().mt(px(14.)).ml(px(-10.)).flex().child(show).into_any_element());
        }
        lines
    }

    /// A line that opens its request. `drop` puts the button that takes it away.
    pub(super) fn request_line(
        &self,
        id: (&'static str, usize),
        r: &Request,
        last: bool,
        drop: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = SharedString::from(format!("{}-{}", id.0, id.1));
        let open = r.id.clone();
        let spot = self.spot(id, 8., None, cx, {
            let open = open.clone();
            move |this, window, cx| this.open_request(&open, window, cx)
        });
        let away = drop.then(|| {
            let gone = r.id.clone();
            let button = Button::new((if id.0 == "waiting" { "drop" } else { "drop-home" }, id.1), Look::Bare)
                .small()
                .icon("close")
                .name(leave_label(r.leave))
                .shy(group.clone())
                .disabled(self.asks.acting || self.offline && r.leave == Leave::Cancel);
            button.on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.drop_request(&gone, cx);
            }))
        });
        self.request_row(r, last, window, cx)
            .id(id)
            .debug_selector(|| format!("{}-{}", id.0, id.1))
            .group(group)
            .cursor_pointer()
            .child(spot)
            .children(away)
            .on_click(cx.listener(move |this, _, window, cx| {
                if !this.dragged() {
                    this.open_request(&open, window, cx);
                }
            }))
            .into_any_element()
    }

    /// One request: its life so far, and what can be done.
    fn request_lines(&self, r: &Request, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme(cx);
        let name = r.name.split(", ").next().unwrap_or(&r.name).to_owned();
        let mut lines = vec![
            div().page().line_height(px(28.)).text_color(t.fg).child(name).into_any_element(),
            div().mt(px(4.)).mb(px(18.)).body(14.5).text_color(t.muted).child(r.facts.clone()).into_any_element(),
        ];
        for (i, step) in r.steps.iter().enumerate() {
            let last = i + 1 == r.steps.len();
            let color = if step.mark == Mark::Next { t.muted } else { t.fg };
            let dot = div().size(px(11.)).rounded_full().border_2().border_color(match step.mark {
                Mark::Next => t.line,
                _ => t.fg,
            });
            let dot = match step.mark {
                Mark::Done => dot.bg(t.fg).into_any_element(),
                Mark::Wrong => icon("close", 15., t.fg).into_any_element(),
                Mark::Now | Mark::Next => dot.into_any_element(),
            };
            // The line goes from one dot to the next.
            let rail = div()
                .flex_none()
                .w(px(15.))
                .flex()
                .flex_col()
                .items_center()
                .child(div().h(px(21.)).flex().items_center().child(dot))
                .when(!last, |d| {
                    let passed = matches!(step.mark, Mark::Done);
                    d.child(div().flex_1().w(px(2.)).rounded(px(1.)).bg(if passed { t.muted } else { t.line }))
                });
            let bar = r.done.filter(|_| step.mark == Mark::Now).map(|done| {
                let whole = div().flex_1().h(px(4.)).rounded(px(2.)).bg(t.tile);
                div()
                    .mt(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(whole.child(div().h_full().w(gpui::relative(done)).rounded(px(2.)).bg(t.fg)))
                    .child(div().mono(12.5).text_color(t.muted).child(format!("{:.0} %", done * 100.)))
            });
            let text = div()
                .flex_1()
                .min_w_0()
                .pb(px(if last { 0. } else { 18. }))
                .child(div().medium(15.).line_height(px(21.)).text_color(color).child(step.name.clone()))
                .when(!step.note.is_empty(), |d| d.child(div().body(14.).text_color(t.muted).child(step.note.clone())))
                .children(bar);
            lines.push(div().flex().gap(px(14.)).child(rail).child(text).into_any_element());
        }
        if r.leave == (Leave::Hide { sent: true }) {
            let why = tr(
                "Déjà envoyée au téléchargement : Silo ne peut plus l’annuler.",
                "Already sent for download: Silo cannot cancel it any more.",
            );
            lines.push(div().mt(px(18.)).body(14.).text_color(t.muted).child(why).into_any_element());
        }
        let busy = self.asks.acting;
        let gone = r.id.clone();
        let buttons = div()
            .mt(px(20.))
            .flex()
            .gap(px(8.))
            .when(r.again.is_some(), |d| {
                let again = Button::new("request-again", Look::Primary).label(tr("Redemander", "Request again"));
                d.child(
                    again.disabled(busy || self.offline).on_click(cx.listener(|this, _, _, cx| this.request_again(cx))),
                )
            })
            .when_some(r.title, |d, title| {
                let look = if r.stage == Stage::Here { Look::Primary } else { Look::Tile };
                let sheet = Button::new("request-sheet", look).label(tr("Fiche", "Details"));
                d.child(sheet.on_click(cx.listener(move |this, _, window, cx| this.open_title(title, window, cx))))
            })
            .child(
                Button::new("drop-request", Look::Tile)
                    .label(leave_label(r.leave))
                    .disabled(busy || self.offline && r.leave == Leave::Cancel)
                    .on_click(cx.listener(move |this, _, _, cx| this.drop_request(&gone, cx))),
            )
            .child(
                Button::new("leave-request", Look::Tile)
                    .label(tr("Retour", "Back"))
                    .on_click(cx.listener(|this, _, _, cx| this.unchoose(cx))),
            );
        lines.push(buttons.into_any_element());
        lines
    }

    fn ask_lines(&self, one: &RequestMediaResult, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme(cx);
        let page = &self.asks;
        let detail = page.detail.as_ref();
        let by = detail.map(|d| match &d.director {
            Some(director) => director.clone(),
            None => d.creators.join(", "),
        });
        let year = detail.and_then(|d| d.year).or(one.year).map(|y| y.to_string());
        let facts: Vec<String> = by.into_iter().chain(year).filter(|part| !part.is_empty()).collect();
        let overview = detail.and_then(|d| d.overview.clone()).or_else(|| one.overview.clone()).unwrap_or_default();
        let title = div().page().line_height(px(28.)).text_color(t.fg).child(one.title.clone());
        let mut lines = vec![
            title.into_any_element(),
            div().mt(px(4.)).mb(px(12.)).body(14.5).text_color(t.muted).child(facts.join(", ")).into_any_element(),
        ];
        if !overview.is_empty() {
            let overview = div()
                .mb(px(14.))
                .body(15.)
                .line_height(px(22.5))
                .text_color(t.fg)
                .child(Paragraph::new(overview, layout::aside_w(self.motion.frame)));
            lines.push(overview.into_any_element());
        }
        let state = detail.map_or(&one.request, |d| &d.request);
        let series = one.media_type == "series";
        for (i, season) in detail.iter().flat_map(|d| &d.seasons).enumerate() {
            lines.push(self.season_row(i, season, state.requestable, window, cx));
        }
        if detail.is_some() && !state.requestable {
            let why = div().mt(px(if series { 14. } else { 0. })).medium(14.5).text_color(t.muted);
            lines.push(why.child(reason(state)).into_any_element());
        }
        let here = detail.and_then(|d| d.library_content_id.as_deref()).and_then(|id| self.library.on_silo(id));
        let picked = page.picked.len();
        let label = match picked {
            n if n > 1 => {
                format!("{} {}", tr("Demander", "Request"), count(n, ("saison", "season"), ("saisons", "seasons")))
            }
            _ => tr("Demander", "Request").to_owned(),
        };
        let can = detail.is_some() && !page.sending && !self.offline && (!series || picked > 0);
        let buttons = div()
            .mt(px(18.))
            .flex()
            .gap(px(8.))
            .when(state.requestable, |d| {
                let send = Button::new("send-request", Look::Primary).label(label).disabled(!can);
                d.child(send.on_click(cx.listener(|this, _, _, cx| this.send_request(cx))))
            })
            .when_some(here, |d, title| {
                let sheet = Button::new("request-sheet", Look::Tile).label(tr("Fiche", "Details"));
                d.child(sheet.on_click(cx.listener(move |this, _, window, cx| this.open_title(title, window, cx))))
            })
            .child(
                Button::new("leave-request", Look::Tile)
                    .label(tr("Annuler", "Cancel"))
                    .on_click(cx.listener(|this, _, _, cx| this.unchoose(cx))),
            );
        lines.push(buttons.into_any_element());
        lines
    }

    fn season_row(
        &self,
        i: usize,
        season: &RequestMediaSeason,
        requestable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx);
        let n = season.season_number;
        let free = requestable && open(season);
        let on = free && self.asks.picked.contains(&n);
        let mark = use_spring(("season-mark", i), if on { 1. } else { 0. }, Tune::PANEL, window, cx);
        let shade = mark.clamp(0., 1.);
        let name = match n {
            0 => tr("Bonus", "Specials").to_owned(),
            n => format!("{} {n}", tr("Saison", "Season")),
        };
        let note = match season.availability.as_str() {
            "available" => tr("Déjà sur Silo", "Already on Silo").to_owned(),
            _ if season.requested => tr("Demandée", "Requested").to_owned(),
            "partial" => tr("Incomplète", "Incomplete").to_owned(),
            _ => count(season.episode_count as usize, ("épisode", "episode"), ("épisodes", "episodes")),
        };
        let size = 22. * (1. + 0.06 * mark);
        let check = div().size(px(22.)).flex_none().flex().items_center().justify_center().child(
            div()
                .flex_none()
                .size(px(size))
                .rounded(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .bg(alpha(t.primary, shade))
                .border_1()
                .border_color(mix(t.muted, t.primary, shade))
                .child(icon("check", 15., alpha(t.on_primary, shade))),
        );
        div()
            .id(("season", i))
            .debug_selector(|| format!("season-{i}"))
            .role(gpui::accesskit::Role::CheckBox)
            .aria_label(name.clone())
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(46.))
            .w_full()
            .border_b_1()
            .border_color(t.line)
            .medium(15.)
            .text_color(if free { t.fg } else { t.muted })
            .child(check)
            .child(name)
            .child(div().ml_auto().body(15.).text_color(t.muted).child(note))
            .when(free, |d| {
                d.tab_index(0).cursor_pointer().focus_visible(|s| s.border_color(t.muted)).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if !this.asks.picked.remove(&n) {
                            this.asks.picked.insert(n);
                        }
                        cx.notify();
                    },
                ))
            })
            .into_any_element()
    }
}
