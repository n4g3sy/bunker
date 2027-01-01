//! Asking for what the library does not have. Sending may start a download on the server: only ever on a click.

use std::collections::BTreeSet;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, Focusable, FontWeight, MouseButton, ScrollHandle, SharedString, Task, Window, div,
    point, px, rgba,
};
use library::{Art, Db, Remote, sync};
use silo::Client;
use silo::types::{
    DiscoverSection, MediaRequestCreate, RequestMediaDetail, RequestMediaResult, RequestMediaSeason, RequestMediaState,
};
use ui::anim::use_pop;
use ui::controls::sized;
use ui::theme::{Type, theme};
use ui::{Button, Look, TextField, art, icon, night};

use super::Screen;
use super::front::{EDGE, Shown};
use crate::asked::{Leave, Mark, Request, Stage};
use crate::backend::Account;
use crate::i18n::{count, tr};
use crate::live::look::{line, press, search};
use crate::state::Page as Open;

/// The server is asked once the user stops typing, or stops on a title.
const TYPING: Duration = Duration::from_millis(300);
const RESTING: Duration = Duration::from_millis(120);
/// How long the card of a request says that it was sent.
const SENT: Duration = Duration::from_millis(1100);

/// The least width of a poster, the room between two, and what is written under it.
const POSTER_W: f32 = 140.;
const GAP: f32 = 16.;
const WORDS: f32 = 66.;
/// The name of a theme, and the lines of it that show until all of it is wanted.
const NAME: f32 = 50.;
const LINES: usize = 2;
const BETWEEN: f32 = 14.;
/// Between the posters and the card next to them.
const APART: f32 = 28.;
const PAD: f32 = 20.;

/// The posters, for the arrows.
const ASK: &str = "ask";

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
    /// The last one that was sent, while its card still says so.
    sent: Option<Key>,
    /// The posters, and the card next to them.
    pub scroll: ScrollHandle,
    aside: ScrollHandle,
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
            sent: None,
            scroll: ScrollHandle::new(),
            aside: ScrollHandle::new(),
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

    /// The groups of posters: the name, the first one, and how many. What is found has no name.
    fn groups(&self) -> Vec<(Option<&str>, usize, usize)> {
        if !self.query.is_empty() {
            return vec![(None, 0, self.found.len())];
        }
        let (mut first, mut groups) = (0, Vec::new());
        for (name, count) in &self.themes {
            groups.push((Some(name.as_str()), first, *count));
            first += count;
        }
        groups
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
        self.asks.scroll.set_offset(point(px(0.), px(0.)));
        self.unchoose(cx);
        self.look_for_requests(Duration::ZERO, cx);
    }

    pub(super) fn asks_typed(&mut self, cx: &mut Context<Self>) {
        let query = self.asks.field.read(cx).text().trim().to_owned();
        if query == self.asks.query {
            return;
        }
        self.asks.query = query;
        self.asks.scroll.set_offset(point(px(0.), px(0.)));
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
                            _ if error.kind() == "capability_disabled" => tr(
                                "Les demandes sont désactivées sur ton serveur Silo. Un administrateur les active \
                                 dans Admin > Requests > Settings, avec « Allow requests ».",
                                "Requests are turned off on your Silo server. An admin can turn them on in \
                                 Admin > Requests > Settings, with “Allow requests”.",
                            ),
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
        (page.chosen, page.detail, page.asking, page.sent) = (None, None, Task::ready(()), None);
        page.opened = None;
        page.picked.clear();
        page.aside.set_offset(point(px(0.), px(0.)));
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
                    this.silo_failed(
                        tr("Ce titre ne se lit pas. Réessaie.", "This title cannot be read. Try again."),
                        &error,
                        cx,
                    );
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
                    this.silo_failed(refused(&error), &error, cx);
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
                            this.asks.sent = Some(key.clone());
                            this.close_sent(key, cx);
                        }
                    }
                    Some(Err(error)) => {
                        log::warn!("a request was refused: {error}");
                        this.silo_failed(refusal(&error), &error, cx);
                    }
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The card says that the request is gone, then leaves, unless something else was done with it.
    fn close_sent(&mut self, key: Key, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SENT).await;
            _ = this.update(cx, |this, cx| {
                if this.asks.sent.as_ref() == Some(&key) {
                    this.unchoose(cx);
                }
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

    /// Opens the requests on a search.
    pub(super) fn search_requests(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.go(Open::Requests, window, cx);
        self.asks.field.update(cx, |field, cx| field.set_text(query.to_owned(), cx));
        window.focus(&self.asks.field.focus_handle(cx), cx);
    }

    // ---- drawing -------------------------------------------------------------------------

    pub(super) fn requests_front(&self, room: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let aside = (room * 0.32).clamp(250., 400.);
        // Nobody to ask without a server.
        let field = self.client().is_some().then(|| search(&self.asks.field, 42.).w(px(320.)).flex_shrink(1.));
        let head = div()
            .flex_none()
            .px(px(EDGE))
            .pt(px(8.))
            .pb(px(12.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(20.))
            .child(div().flex_none().heading(28., "Geist T25").child(tr("Demandes", "Requests")))
            .children(field);
        let card = div()
            .id("ask-card")
            .track_scroll(&self.asks.aside)
            .w_full()
            .max_h_full()
            .overflow_y_scroll()
            .p(px(PAD))
            .rounded(px(18.))
            .bg(night::card())
            .flex()
            .flex_col()
            .children(self.ask_column(aside - 2. * PAD, window, cx));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(head)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.ask_posters(room - aside - APART, window, cx))
                    .child(div().flex_none().w(px(aside)).h_full().pt(px(8.)).pb(px(24.)).child(card)),
            )
            .into_any_element()
    }

    /// What the server proposes, or what it found.
    fn ask_posters(&self, wide: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.asks;
        let columns = (((wide + GAP) / (POSTER_W + GAP)) as usize).max(1);
        let width = ((wide + GAP) / columns as f32 - GAP).floor();
        let row = (width * 1.5).round() + WORDS;
        let shown = Shown::new(&page.scroll, window);
        let empty = page.list().is_empty();
        let word = match page.problem {
            Some(problem) if empty || !page.query.is_empty() => Some(problem.to_owned()),
            _ if !empty => None,
            _ if !page.ready => Some(tr("Un instant…", "One moment…").to_owned()),
            _ if page.query.is_empty() => Some(tr("Rien à proposer", "Nothing to suggest").to_owned()),
            _ => Some(format!("{} « {} »", tr("Aucun résultat pour", "Nothing for"), page.query)),
        };
        let mut parts = Vec::new();
        parts.extend(word.map(|word| {
            div().pt(px(12.)).pb(px(12.)).body(15.).text_color(night::muted()).child(word).into_any_element()
        }));
        let mut top = 8.;
        for (g, (name, first, count)) in page.groups().into_iter().enumerate() {
            let whole = name.is_none() || page.whole == Some(g);
            if let Some(name) = name {
                parts.push(self.ask_theme(g, name, count > LINES * columns, cx));
                top += NAME;
            }
            let count = if whole { count } else { count.min(LINES * columns) };
            for line in (first..first + count).step_by(columns) {
                let near = shown.near(top, row);
                let line = line..(line + columns).min(first + count);
                let posters: Vec<_> = if near {
                    line.map(|k| self.ask_poster(k, &page.list()[k], width, window, cx)).collect()
                } else {
                    Vec::new()
                };
                parts.push(div().flex_none().h(px(row)).flex().gap(px(GAP)).children(posters).into_any_element());
                top += row;
            }
            parts.push(div().flex_none().h(px(BETWEEN)).into_any_element());
            top += BETWEEN;
        }
        div()
            .id("ask-posters")
            .track_scroll(&page.scroll)
            .flex_none()
            .w(px(EDGE + wide + APART))
            .h_full()
            .overflow_y_scroll()
            .pl(px(EDGE))
            .pt(px(8.))
            .pb(px(24.))
            .flex()
            .flex_col()
            .children(parts)
            .into_any_element()
    }

    /// The name of a theme, and the way to the rest of it.
    fn ask_theme(&self, g: usize, name: &str, more: bool, cx: &mut Context<Self>) -> AnyElement {
        let whole = self.asks.whole == Some(g);
        let more = more.then(|| {
            let label = if whole { tr("Réduire", "Show less") } else { tr("Tout voir", "See all") };
            press(("ask-all", g), label)
                .medium(14.)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(night::muted())
                .hover(|s| s.text_color(night::ink()))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.asks.whole = if whole { None } else { Some(g) };
                    this.unchoose(cx);
                }))
        });
        div()
            .flex_none()
            .h(px(NAME))
            .pb(px(12.))
            .pr(px(APART))
            .flex()
            .items_end()
            .justify_between()
            .child(div().heading(20., "Geist T18").text_color(night::ink()).child(name.to_owned()))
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
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chosen = self.asks.at() == Some(k);
        let image = poster(one.poster_path.as_deref()).and_then(|a| art::get(&a, POSTER_W, POSTER_W * 1.5, window, cx));
        // Without artwork the title says what it is.
        let name = image.is_none().then(|| {
            let name = div().absolute().inset_0().p(px(12.)).overflow_hidden().medium(14.);
            name.text_color(night::faint()).child(one.title.clone())
        });
        let shine = div().absolute().inset_0().rounded(px(14.)).invisible().bg(rgba(0xffffff1a));
        let (tall, sunk) = ((width * 1.5).round(), self.sunk((ASK, k), width));
        press((ASK, k), one.title.clone())
            .w(px(width))
            .rounded(px(14.))
            .group("ask")
            .active(|s| s)
            .on_mouse_down(MouseButton::Left, self.holds((ASK, k), cx))
            .when(self.asks.at().is_some() && !chosen, |d| d.opacity(0.5))
            .child(
                div()
                    .relative()
                    .m(px(sunk))
                    .w(px(width - 2. * sunk))
                    .h(px(tall - 2. * sunk))
                    .child(art::cover(image, 14., &theme(cx)))
                    .children(name)
                    .child(shine.group_hover("ask", |s| s.visible()))
                    .child(self.spot((ASK, k), 14., None, cx, move |this, _, cx| this.choose_request(k, cx))),
            )
            .child(
                div()
                    .mt(px(9.))
                    .medium(14.)
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .text_color(night::ink())
                    .child(one.title.clone()),
            )
            .child(div().body(13.).truncate().text_color(night::muted()).child(self.ask_note(one)))
            .on_click(cx.listener(move |this, _, _, cx| this.choose_request(k, cx)))
            .into_any_element()
    }

    /// The card on the right: what is on its way, or the chosen title. `wide` is the room in it.
    fn ask_column(&self, wide: f32, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match (self.opened_request(), self.asks.at()) {
            (Some(request), _) => self.request_lines(request, cx),
            (None, Some(k)) => self.ask_lines(&self.asks.list()[k], wide, window, cx),
            (None, None) => self.waiting_lines(window, cx),
        }
    }

    fn waiting_lines(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let requests = &self.home.requests;
        let head = |text: &str, first: bool| {
            let head = div()
                .mt(px(if first { 0. } else { 20. }))
                .pb(px(6.))
                .heading(18., "Geist T18")
                .text_color(night::ink());
            head.child(text.to_owned()).into_any_element()
        };
        let mut lines = Vec::new();
        if requests.is_empty() && self.client().is_some() && self.asks.problem.is_none() {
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
            lines.push(self.request_line(i, r, last, window, cx));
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

    /// A line that opens its request, with the button that takes it away.
    fn request_line(
        &self,
        k: usize,
        r: &Request,
        last: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = SharedString::from(format!("waiting-{k}"));
        let open = {
            let id = r.id.clone();
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| this.open_request(&id, window, cx)
        };
        let gone = r.id.clone();
        let away = Button::new(("drop", k), Look::Bare)
            .small()
            .icon("close")
            .name(leave_label(r.leave))
            .shy(group.clone())
            .disabled(self.asks.acting || self.offline && r.leave == Leave::Cancel)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.drop_request(&gone, cx);
            }));
        press(("waiting", k), r.name.clone())
            .relative()
            .group(group)
            .child(self.request_row(r, last, window, cx).child(away))
            .child(self.spot(("waiting", k), 8., None, cx, open.clone()))
            .on_click(cx.listener(move |this, _, window, cx| open(this, window, cx)))
            .into_any_element()
    }

    /// One request: its life so far, and what can be done.
    fn request_lines(&self, r: &Request, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let name = r.name.split(", ").next().unwrap_or(&r.name).to_owned();
        let mut lines = vec![
            div()
                .heading(22., "Geist T18")
                .line_height(px(27.))
                .text_color(night::ink())
                .child(name)
                .into_any_element(),
            div()
                .mt(px(4.))
                .mb(px(18.))
                .body(14.5)
                .text_color(night::muted())
                .child(r.facts.clone())
                .into_any_element(),
        ];
        for (i, step) in r.steps.iter().enumerate() {
            let last = i + 1 == r.steps.len();
            let color = if step.mark == Mark::Next { night::muted() } else { night::ink() };
            let dot = div().size(px(11.)).rounded_full().border_2().border_color(match step.mark {
                Mark::Next => night::line(),
                _ => night::ink(),
            });
            let dot = match step.mark {
                Mark::Done => dot.bg(night::ink()).into_any_element(),
                Mark::Wrong => icon("close", 15., night::ink()).into_any_element(),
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
                    d.child(div().flex_1().w(px(2.)).rounded(px(1.)).bg(if passed {
                        night::muted()
                    } else {
                        night::line()
                    }))
                });
            let bar = r.done.filter(|_| step.mark == Mark::Now).map(|done| {
                div()
                    .mt(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(div().flex_1().child(line(done, 4., night::track(), night::ink())))
                    .child(div().mono(12.5).text_color(night::muted()).child(format!("{:.0} %", done * 100.)))
            });
            let text = div()
                .flex_1()
                .min_w_0()
                .pb(px(if last { 0. } else { 18. }))
                .child(div().medium(15.).line_height(px(21.)).text_color(color).child(step.name.clone()))
                .when(!step.note.is_empty(), |d| {
                    d.child(div().body(14.).text_color(night::muted()).child(step.note.clone()))
                })
                .children(bar);
            lines.push(div().flex().gap(px(14.)).child(rail).child(text).into_any_element());
        }
        if r.leave == (Leave::Hide { sent: true }) {
            let why = tr(
                "Déjà envoyée au téléchargement : Silo ne peut plus l’annuler.",
                "Already sent for download: Silo cannot cancel it any more.",
            );
            lines.push(div().mt(px(18.)).body(14.).text_color(night::muted()).child(why).into_any_element());
        }
        let busy = self.asks.acting;
        let gone = r.id.clone();
        let buttons = div()
            .mt(px(20.))
            .flex()
            .flex_wrap()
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

    fn ask_lines(
        &self,
        one: &RequestMediaResult,
        wide: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let page = &self.asks;
        let detail = page.detail.as_ref();
        let by = detail.map(|d| match &d.director {
            Some(director) => director.clone(),
            None => d.creators.join(", "),
        });
        let year = detail.and_then(|d| d.year).or(one.year).map(|y| y.to_string());
        let facts: Vec<String> = by.into_iter().chain(year).filter(|part| !part.is_empty()).collect();
        let overview = detail.and_then(|d| d.overview.clone()).or_else(|| one.overview.clone()).unwrap_or_default();
        let title =
            div().heading(22., "Geist T18").line_height(px(27.)).text_color(night::ink()).child(one.title.clone());
        let mut lines = vec![
            title.into_any_element(),
            div()
                .mt(px(4.))
                .mb(px(12.))
                .body(14.5)
                .text_color(night::muted())
                .child(facts.join(", "))
                .into_any_element(),
        ];
        if !overview.is_empty() {
            let overview =
                div().mb(px(14.)).body(15.).line_height(px(22.5)).text_color(night::ink()).w(px(wide)).child(overview);
            lines.push(overview.into_any_element());
        }
        let state = detail.map_or(&one.request, |d| &d.request);
        let series = one.media_type == "series";
        for (i, season) in detail.iter().flat_map(|d| &d.seasons).enumerate() {
            lines.push(self.season_row(i, season, state.requestable, cx));
        }
        if detail.is_some() && !state.requestable {
            let why = div().mt(px(if series { 14. } else { 0. })).medium(14.5).text_color(night::muted());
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
        let sent = page.sent.is_some() && page.sent == page.chosen;
        // Every frame, so that it starts with the answer.
        let size = use_pop("sent", sent, window, cx);
        let buttons = div()
            .mt(px(18.))
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .when(sent, |d| d.child(sent_mark(size)))
            .when(state.requestable && !sent, |d| {
                let send = Button::new("send-request", Look::Primary).label(label).disabled(!can);
                let send = send.on_click(cx.listener(|this, _, _, cx| this.send_request(cx)));
                let spot = can.then(|| self.spot(("send", 0), 12., None, cx, |this, _, cx| this.send_request(cx)));
                d.child(div().relative().child(send).children(spot))
            })
            .when_some(here, |d, title| {
                let sheet = Button::new("request-sheet", Look::Tile).label(tr("Fiche", "Details"));
                d.child(sheet.on_click(cx.listener(move |this, _, window, cx| this.open_title(title, window, cx))))
            })
            .children((!sent).then(|| {
                Button::new("leave-request", Look::Tile)
                    .label(tr("Annuler", "Cancel"))
                    .on_click(cx.listener(|this, _, _, cx| this.unchoose(cx)))
            }));
        lines.push(buttons.into_any_element());
        lines
    }

    fn season_row(
        &self,
        i: usize,
        season: &RequestMediaSeason,
        requestable: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let n = season.season_number;
        let free = requestable && open(season);
        let on = free && self.asks.picked.contains(&n);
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
        let check = div()
            .size(px(22.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(7.))
            .border_1()
            .border_color(if on { night::accent() } else { night::faint() })
            .when(on, |d| d.bg(night::accent()).child(icon("check", 15., night::on_accent())));
        let turn = move |this: &mut Self, cx: &mut Context<Self>| {
            if !this.asks.picked.remove(&n) {
                this.asks.picked.insert(n);
            }
            cx.notify();
        };
        div()
            .id(("season", i))
            .relative()
            .flex_none()
            .debug_selector(|| format!("season-{i}"))
            .role(gpui::accesskit::Role::CheckBox)
            .aria_label(name.clone())
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(46.))
            .w_full()
            .border_b_1()
            .border_color(night::line())
            .medium(15.)
            .text_color(if free { night::ink() } else { night::muted() })
            .child(check)
            .child(name)
            .child(div().ml_auto().body(15.).text_color(night::muted()).child(note))
            .when(free, |d| {
                d.tab_index(0)
                    .cursor_pointer()
                    .focus_visible(|s| s.border_color(night::muted()))
                    .child(self.spot(("season", i), 8., None, cx, move |this, _, cx| turn(this, cx)))
                    .on_click(cx.listener(move |this, _, _, cx| turn(this, cx)))
            })
            .into_any_element()
    }
}

/// In place of the button that sent it. `size` is the one of the tick.
fn sent_mark(size: f32) -> impl IntoElement {
    div()
        .id("request-sent")
        .h(px(44.))
        .px(px(18.))
        .flex()
        .items_center()
        .gap(px(9.))
        .rounded(px(12.))
        .bg(night::good())
        .medium(15.)
        .text_color(night::bg())
        .child(sized(icon("check", 18., night::bg()), size))
        .child(tr("Demandé", "Requested"))
}
