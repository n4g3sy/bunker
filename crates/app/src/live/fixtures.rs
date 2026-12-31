//! The sport page: the matches of a day, and where to watch each of them.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use feeds::Store;
use feeds::espn::BOARDS;
use feeds::matches::{Match, Matches, State, Team, Which, refresh_matches};
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, FontWeight, ListAlignment, ListState, Rgba, SharedString, Stateful, Window, div,
    linear_color_stop, linear_gradient, list, px, rgb,
};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use library::Art;
use ui::theme::{Type, mix};
use ui::{icon, night};

use super::games::{self, Filter, Phase, Row, Shows, Where};
use super::look::{action, logo, press, square};
use super::{EDGE, GAP, Live, MENU, sentence, teams};

/// The source is asked again this often. It decides by itself what can have changed.
const ASK: Duration = Duration::from_secs(20);
const DAYS: i64 = 7;
/// Leagues offered above the matches.
const CHIPS: usize = 8;
const CARD_H: f32 = 152.;
const LINE_H: f32 = 62.;

fn on_now() -> Rgba {
    rgb(0xff7c9f)
}

/// What is known of the matches, and what the page shows of them.
pub struct Fixtures {
    file: PathBuf,
    day: Date,
    games: Arc<Vec<Match>>,
    rows: Vec<Row>,
    scroll: ListState,
    /// Leagues and teams that are switched on.
    followed: HashSet<String>,
    filter: Filter,
    /// The first match when there is none.
    picked: Option<String>,
    /// By day and match: a match of several days changes channels.
    found: HashMap<(Date, String), Shows>,
    /// Channels that show the same are open under this one.
    open: Option<usize>,
    hides: bool,
    /// Read once at least.
    ready: bool,
    asking: bool,
    finding: bool,
    asked: Option<Instant>,
    trouble: Option<SharedString>,
    pub teams: Option<teams::Teams>,
}

fn today() -> Date {
    Timestamp::now().to_zoned(TimeZone::system()).date()
}

pub(super) fn clock(at: Timestamp) -> String {
    at.to_zoned(TimeZone::system()).strftime("%-I:%M %P").to_string()
}

fn sports() -> Vec<&'static str> {
    let mut sports: Vec<_> = BOARDS.iter().map(|b| b.sport()).collect();
    sports.dedup();
    sports
}

/// When a match is, or how far it is.
fn when(game: &Match, now: Timestamp, hides: bool) -> SharedString {
    // Of some sports the source only says that it is on.
    let detail = game.detail.clone().filter(|d| !hides && d != "Live");
    match games::phase(game, now) {
        Phase::Live => {
            detail.filter(|_| game.state == State::Live).map_or("Live".into(), |d| format!("Live, {d}").into())
        }
        Phase::Over if game.state == State::Off => game.detail.clone().unwrap_or_else(|| "Postponed".into()).into(),
        Phase::Over => detail.unwrap_or_else(|| "Finished".into()).into(),
        Phase::Next if game.timed => clock(game.fixture.start).into(),
        Phase::Next => "Time to come".into(),
    }
}

/// The colour of a team, dark enough for white text.
fn shade(team: &Team) -> Rgba {
    let color = team.color.as_deref().and_then(|c| u32::from_str_radix(c, 16).ok()).map_or(night::raised(), rgb);
    mix(night::bg(), color, 0.45)
}

/// The logo of a team, or its letters.
pub(super) fn badge(team: &Team, side: f32, window: &Window, cx: &gpui::App) -> Div {
    let art = team.logo_dark.clone().or_else(|| team.logo.clone()).map(Art::Web);
    crest(art.as_ref(), team.code.as_deref().unwrap_or(&team.name), side, window, cx)
}

pub(super) fn crest(art: Option<&Art>, name: &str, side: f32, window: &Window, cx: &gpui::App) -> Div {
    let picture = logo(art, side, side, window, cx);
    let letters = picture.is_none().then(|| {
        let text: String = name.chars().take(3).collect::<String>().to_uppercase();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(side / 4.))
            .bg(night::raised())
            .medium(side * 0.32)
            .text_color(night::muted())
            .child(text)
    });
    div().size(px(side)).flex_none().flex().items_center().justify_center().children(picture).children(letters)
}

fn bold(size: f32) -> Div {
    div().medium(size).font_weight(FontWeight::BOLD).text_color(night::ink())
}

/// One of several choices.
pub(super) fn chip(id: impl Into<gpui::ElementId>, label: SharedString, on: bool, back: Rgba) -> Stateful<Div> {
    press(id, label.clone())
        .h(px(36.))
        .px(px(14.))
        .flex()
        .items_center()
        .rounded(px(11.))
        .bg(back)
        .medium(13.5)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if on { night::ink() } else { night::muted() })
        .when(!on, |d| d.hover(|s| s.bg(night::raised())))
        .child(label)
}

impl Fixtures {
    pub fn new(file: PathBuf) -> Self {
        Self {
            file,
            day: today(),
            games: Arc::default(),
            rows: Vec::new(),
            scroll: ListState::new(0, ListAlignment::Top, px(400.)),
            followed: HashSet::new(),
            filter: Filter::All,
            picked: None,
            found: HashMap::new(),
            open: None,
            hides: false,
            ready: false,
            asking: false,
            finding: false,
            asked: None,
            trouble: None,
            teams: None,
        }
    }

    pub fn file(&self) -> PathBuf {
        self.file.clone()
    }

    fn arrange(&mut self) {
        let rows = games::rows(&self.games, &self.filter, &self.followed, Timestamp::now(), self.day == today());
        if rows.len() != self.rows.len() {
            let top = self.scroll.logical_scroll_top();
            self.scroll.reset(rows.len());
            self.scroll.scroll_to(top);
        } else {
            self.scroll.remeasure();
        }
        self.rows = rows;
    }

    /// The matches on the page, in their order.
    fn order(&self) -> Vec<usize> {
        let of = |row: &Row| match row {
            Row::Title(_) => [None, None],
            Row::Live(a, b) => [Some(*a), *b],
            Row::Game(k) => [Some(*k), None],
        };
        self.rows.iter().flat_map(of).flatten().collect()
    }

    fn current(&self) -> Option<&Match> {
        let order = self.order();
        let picked = self.picked.as_ref();
        let found = order.iter().find(|k| Some(&self.games[**k].fixture.id) == picked).or(order.first())?;
        self.games.get(*found)
    }

    fn shows(&self, game: &Match) -> Option<&Shows> {
        self.found.get(&(self.day, game.fixture.id.clone()))
    }

    /// The channels of the match on screen, to go from one to the next.
    pub fn channels(&self) -> Vec<usize> {
        let shows = self.current().and_then(|game| self.shows(game));
        shows.into_iter().flatten().filter_map(|show| Some(show.first()?.channel)).collect()
    }
}

impl Live {
    /// The matches instead of the channels.
    pub fn open_sport(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.sport_on, self.menu, self.form) = (true, false, None);
        if self.sport.rows.is_empty() {
            self.sport.day = today();
        }
        window.focus(&self.focus, cx);
        self.read_matches(cx);
        self.ask_matches(cx);
        cx.notify();
    }

    pub(super) fn close_sport(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sport_on = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn sport_beat(&mut self, cx: &mut Context<Self>) {
        if self.sport_on && self.sport.asked.is_none_or(|at| at.elapsed() >= ASK) {
            self.ask_matches(cx);
        }
    }

    /// The channels were read again: what was found among the old ones is not worth anything.
    pub(super) fn search_again(&mut self, cx: &mut Context<Self>) {
        self.sport.found.clear();
        if self.sport_on {
            self.find_channels(cx);
        }
    }

    /// Brings the matches of the day that can have changed.
    fn ask_matches(&mut self, cx: &mut Context<Self>) {
        let Some(hours) = games::hours(self.sport.day, &TimeZone::system()).filter(|_| !self.sport.asking) else {
            return;
        };
        (self.sport.asking, self.sport.asked) = (true, Some(Instant::now()));
        let (file, day) = (self.sport.file(), self.sport.day);
        let work = self.run(async move {
            refresh_matches(&feeds::fetch::client()?, &file, &sports(), hours, Timestamp::now()).await
        });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            _ = this.update(cx, |this, cx| {
                this.sport.asking = false;
                this.sport.trouble = match done {
                    Ok(asked) if asked.answered == 0 && asked.failed > 0 => {
                        Some("The matches could not be refreshed. Trying again soon.".into())
                    }
                    Ok(_) => None,
                    Err(error) => Some(sentence(&error)),
                };
                // Another day was chosen meanwhile.
                if this.sport.day != day {
                    return this.ask_matches(cx);
                }
                this.read_matches(cx);
            });
        })
        .detach();
    }

    pub(super) fn read_matches(&mut self, cx: &mut Context<Self>) {
        let Some(hours) = games::hours(self.sport.day, &TimeZone::system()) else { return };
        let (file, day) = (self.sport.file(), self.sport.day);
        let work = self.run_blocking(move || {
            let store = Matches::open(&file)?;
            Ok((store.between(hours, Which::All)?, store.favourites()?))
        });
        cx.spawn(async move |this, cx| {
            let read = work.await;
            _ = this.update(cx, |this, cx| {
                let sport = &mut this.sport;
                if sport.day != day {
                    return;
                }
                match read {
                    Ok((games, favourites)) => {
                        use feeds::matches::Favourite::{League, Team};
                        let on = favourites.into_iter().filter(|(_, on)| *on);
                        sport.followed = on.map(|(League(id) | Team(id), _)| id).collect();
                        if !std::mem::replace(&mut sport.ready, true) && !sport.followed.is_empty() {
                            sport.filter = Filter::Followed;
                        }
                        sport.games = Arc::new(games);
                        sport.arrange();
                        this.find_channels(cx);
                    }
                    Err(error) => {
                        log::error!("matches: {error}");
                        sport.trouble = Some(sentence(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Searches the playlist for the matches that were not searched yet.
    fn find_channels(&mut self, cx: &mut Context<Self>) {
        let Some(playlist) = self.playlist.filter(|_| !self.sport.finding && self.list_ready()) else { return };
        let Some(hours) = games::hours(self.sport.day, &TimeZone::system()) else { return };
        let day = self.sport.day;
        let new = self.sport.games.iter().filter(|m| self.sport.shows(m).is_none());
        let games: Vec<Match> = new.cloned().collect();
        if games.is_empty() {
            return;
        }
        self.sport.finding = true;
        let (file, list) = (self.file.clone(), self.list.clone());
        let searched = list.clone();
        let work = self.run_blocking(move || {
            let begun = Instant::now();
            let found =
                games::find(&Store::open(&file)?, playlist, &searched, &games, hours, games::region().as_deref())?;
            log::info!("{} matches searched in {:.2?}", games.len(), begun.elapsed());
            Ok(found.map(|found| games.into_iter().map(|m| m.fixture.id).zip(found).collect::<Vec<_>>()))
        });
        cx.spawn(async move |this, cx| {
            let found = work.await;
            _ = this.update(cx, |this, cx| {
                this.sport.finding = false;
                match found {
                    Ok(Some(found)) if Arc::ptr_eq(&list, &this.list) => {
                        this.sport.found.extend(found.into_iter().map(|(id, shows)| ((day, id), shows)));
                    }
                    // The channels change right now: they say when they have.
                    Ok(None) if Arc::ptr_eq(&list, &this.list) => return cx.notify(),
                    Ok(_) => {}
                    Err(error) => {
                        log::error!("channels of matches: {error}");
                        this.sport.trouble = Some(sentence(&error));
                        return cx.notify();
                    }
                }
                // Another day, or other channels.
                this.find_channels(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn list_ready(&self) -> bool {
        self.ready && !self.list.channels.is_empty()
    }

    fn choose_day(&mut self, day: Date, cx: &mut Context<Self>) {
        if self.sport.day == day {
            return;
        }
        let sport = &mut self.sport;
        (sport.day, sport.picked, sport.open, sport.games) = (day, None, None, Arc::default());
        sport.arrange();
        self.read_matches(cx);
        self.ask_matches(cx);
        cx.notify();
    }

    fn choose_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        (self.sport.filter, self.sport.picked, self.sport.open) = (filter, None, None);
        self.sport.arrange();
        self.sport.scroll.scroll_to(gpui::ListOffset::default());
        cx.notify();
    }

    fn pick_match(&mut self, id: String, cx: &mut Context<Self>) {
        (self.sport.picked, self.sport.open) = (Some(id), None);
        cx.notify();
    }

    /// Returns whether the key means something.
    pub(super) fn sport_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.sport.teams.is_some() {
            return self.teams_key(key, window, cx);
        }
        match key {
            "down" | "right" | "up" | "left" => {
                let order = self.sport.order();
                let current = self.sport.current().map(|m| m.fixture.id.clone());
                let at = order.iter().position(|k| Some(&self.sport.games[*k].fixture.id) == current.as_ref());
                let Some(at) = at else { return true };
                let to = if matches!(key, "down" | "right") { at + 1 } else { at.saturating_sub(1) };
                let Some(&to) = order.get(to) else { return true };
                let row = self.sport.rows.iter().position(|row| match row {
                    Row::Title(_) => false,
                    Row::Live(a, b) => *a == to || *b == Some(to),
                    Row::Game(k) => *k == to,
                });
                if let Some(row) = row {
                    self.sport.scroll.scroll_to_reveal_item(row);
                }
                self.pick_match(self.sport.games[to].fixture.id.clone(), cx);
            }
            "enter" => {
                if let Some(&channel) = self.sport.channels().first() {
                    self.watch(channel, window, cx);
                }
            }
            _ => return false,
        }
        true
    }

    // ---- drawing -------------------------------------------------------------------------

    pub(super) fn sport_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.sport.teams.is_some() {
            return self.teams_page(window, cx);
        }
        let wide = f32::from(window.viewport_size().width) - MENU;
        let aside = (wide * 0.3).clamp(320., 416.);
        let rows = list(
            self.sport.scroll.clone(),
            cx.processor(|this: &mut Self, k: usize, window, cx| this.sport_row(k, window, cx)),
        );
        let empty = self.sport.rows.is_empty().then(|| self.no_matches(cx));
        let main = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .pt(px(20.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.sport_head(cx))
            .child(self.sport_chips(cx))
            .children(empty)
            .child(rows.flex_1().min_h_0());
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .child(main)
            .child(
                div()
                    .w(px(aside))
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .border_l_1()
                    .border_color(night::line())
                    .children(self.where_to_watch(window, cx)),
            )
            .into_any_element()
    }

    fn sport_head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let first = today();
        let days = (0..DAYS).filter_map(|k| first.checked_add(k.days()).ok()).enumerate().map(|(k, day)| {
            let label = if k == 0 { "Today".to_owned() } else { day.strftime("%a %-d").to_string() };
            let on = day == self.sport.day;
            press(("day", k), label.clone())
                .h(px(38.))
                .px(px(13.))
                .flex()
                .items_center()
                .rounded(px(11.))
                .medium(14.)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if on { night::bg() } else { night::muted() })
                .when(on, |d| d.bg(night::ink()))
                .when(!on, |d| d.hover(|s| s.bg(night::raised())))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.choose_day(day, cx)))
        });
        let days: Vec<_> = days.collect();
        let hides = self.sport.hides;
        let label = if hides { "Show scores" } else { "Hide scores" };
        div()
            .flex_none()
            .px(px(EDGE))
            .flex()
            .items_center()
            .gap(px(16.))
            .child(bold(28.).flex_none().child("Sport"))
            .child(div().id("days").flex_1().min_w_0().flex().gap(px(2.)).overflow_x_scroll().children(days))
            .child(
                press("hide-scores", label)
                    .h(px(40.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(12.))
                    .bg(night::card())
                    .hover(|s| s.bg(night::raised()))
                    .medium(14.)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon("eye", 18., night::ink()))
                    .child(label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sport.hides = !this.sport.hides;
                        cx.notify();
                    })),
            )
    }

    fn sport_chips(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let sport = &self.sport;
        // Those with matches on this day: followed, then known, then with the most matches.
        let mut leagues: HashMap<&str, (&str, usize)> = HashMap::new();
        for game in sport.games.iter() {
            leagues.entry(&game.league.id).or_insert((games::short(&game.league), 0)).1 += 1;
        }
        let mut leagues: Vec<_> = leagues.into_iter().collect();
        leagues.sort_by_key(|(id, (name, count))| {
            (!sport.followed.contains(*id), games::known(id), std::cmp::Reverse(*count), *name)
        });
        let mut chips = vec![(Filter::All, "All".into()), (Filter::Followed, "Following".into())];
        for (at, (id, (name, _))) in leagues.into_iter().enumerate() {
            let filter = Filter::League(id.to_owned());
            if at < CHIPS || sport.filter == filter {
                chips.push((filter, SharedString::from(name.to_owned())));
            }
        }
        let chips = chips.into_iter().enumerate().map(|(k, (filter, label))| {
            let on = filter == sport.filter;
            chip(("filter", k), label, on, if on { night::blue() } else { night::card() })
                .on_click(cx.listener(move |this, _, _, cx| this.choose_filter(filter.clone(), cx)))
        });
        let chips: Vec<_> = chips.collect();
        div()
            .flex_none()
            .px(px(EDGE))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().id("filters").flex_1().min_w_0().flex().gap(px(8.)).overflow_x_scroll().children(chips))
            .child(
                press("teams-and-leagues", "Teams and leagues")
                    .h(px(38.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(12.))
                    .bg(night::control())
                    .hover(|s| s.bg(night::raised()))
                    .medium(14.)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon("tune", 18., night::ink()))
                    .child("Teams and leagues")
                    .on_click(cx.listener(|this, _, window, cx| this.open_teams(window, cx))),
            )
    }

    fn no_matches(&self, cx: &mut Context<Self>) -> AnyElement {
        let sport = &self.sport;
        let text = match &sport.filter {
            _ if sport.games.is_empty() && (sport.asking || !sport.ready) => "Getting the matches of this day…",
            _ if sport.games.is_empty() => "No matches on this day.",
            Filter::Followed if sport.followed.is_empty() => "Follow teams and leagues to find their matches here.",
            _ => "No matches on this day for what you follow.",
        };
        let choose = (sport.filter == Filter::Followed && sport.followed.is_empty()).then(|| {
            action("choose-teams", "Choose teams and leagues", true)
                .on_click(cx.listener(|this, _, window, cx| this.open_teams(window, cx)))
        });
        div()
            .px(px(EDGE))
            .pt(px(20.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(16.))
            .body(15.)
            .text_color(night::muted())
            .child(text)
            .children(choose)
            .children(sport.trouble.clone().map(|t| div().text_color(night::warning()).child(t)))
            .into_any_element()
    }

    fn sport_row(&mut self, k: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.sport.rows.get(k) else { return div().into_any_element() };
        let now = Timestamp::now();
        let inner = match row {
            Row::Title(title) => {
                let trouble = self.sport.trouble.clone().filter(|_| k == 0);
                bold(17.)
                    .pt(px(if k == 0 { 0. } else { 14. }))
                    .pb(px(10.))
                    .flex()
                    .justify_between()
                    .child(*title)
                    .children(trouble.map(|t| div().body(13.5).text_color(night::warning()).child(t)))
                    .into_any_element()
            }
            Row::Live(a, b) => {
                let (a, b) = (*a, *b);
                let one = self.live_card(a, now, window, cx);
                let two = b.map_or_else(|| div().flex_1().into_any_element(), |b| self.live_card(b, now, window, cx));
                div().pb(px(GAP)).flex().gap(px(GAP)).child(one).child(two).into_any_element()
            }
            Row::Game(at) => {
                let (first, last) = (
                    !matches!(self.sport.rows.get(k.wrapping_sub(1)), Some(Row::Game(_))),
                    !matches!(self.sport.rows.get(k + 1), Some(Row::Game(_))),
                );
                self.game_line(*at, (first, last), now, window, cx)
            }
        };
        div().w_full().px(px(EDGE)).child(inner).into_any_element()
    }

    fn is_current(&self, game: &Match) -> bool {
        self.sport.current().is_some_and(|m| m.fixture.id == game.fixture.id)
    }

    /// The logos of the first channels of a match.
    fn small_logos(&self, game: &Match, (w, h): (f32, f32), window: &Window, cx: &gpui::App) -> Vec<Div> {
        let shows = self.sport.shows(game).into_iter().flatten();
        let channels = shows.filter_map(|show| self.list.channels.get(show.first()?.channel));
        channels
            .filter_map(|c| logo(c.logo.as_ref(), w - 10., h - 7., window, cx))
            .take(2)
            .map(|picture| {
                let slot = div().w(px(w)).h(px(h)).flex_none().flex().items_center().justify_center();
                slot.rounded(px(7.)).bg(night::raised()).child(picture)
            })
            .collect()
    }

    /// "3 channels", as far as it is known.
    fn count(&self, game: &Match) -> Option<SharedString> {
        match self.sport.shows(game)?.len() {
            0 => None,
            1 => Some("1 channel".into()),
            n => Some(format!("{n} channels").into()),
        }
    }

    fn live_card(&self, at: usize, now: Timestamp, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(game) = self.sport.games.get(at) else { return div().flex_1().into_any_element() };
        let hides = self.sport.hides;
        let side = |team: &Team, score: &Option<String>| {
            let score = score.clone().filter(|s| !hides && !s.is_empty() && game.state != State::Planned);
            // Cricket writes sentences.
            let size = if score.as_ref().is_some_and(|s| s.len() > 6) { 14. } else { 19. };
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(badge(team, 30., window, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .medium(16.)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(team.name.clone()),
                )
                .children(score.map(|s| bold(size).flex_none().child(s)))
        };
        let id = game.fixture.id.clone();
        press(("game", at), format!("{} v {}", game.home.name, game.away.name))
            .flex_1()
            .min_w_0()
            .h(px(CARD_H))
            .px(px(16.))
            .py(px(12.))
            .flex()
            .flex_col()
            .justify_between()
            .rounded(px(16.))
            .bg(night::card())
            .border_2()
            .border_color(if self.is_current(game) { night::blue() } else { night::card() })
            .hover(|s| s.bg(night::raised()))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(px(8.))
                    .body(13.)
                    .text_color(night::muted())
                    .child(div().min_w_0().truncate().child(game.league.name.clone()))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::BOLD)
                            .text_color(on_now())
                            .child(when(game, now, hides)),
                    ),
            )
            .child(side(&game.home, &game.home_score))
            .child(side(&game.away, &game.away_score))
            .child(
                div()
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .body(13.)
                    .text_color(night::faint())
                    .children(self.small_logos(game, (46., 24.), window, cx))
                    .children(self.count(game)),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.pick_match(id.clone(), cx)))
            .into_any_element()
    }

    fn game_line(
        &self,
        at: usize,
        (first, last): (bool, bool),
        now: Timestamp,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(game) = self.sport.games.get(at) else { return div().into_any_element() };
        let over = games::phase(game, now) == Phase::Over;
        let score = self.score(game).filter(|_| over);
        let id = game.fixture.id.clone();
        let back = if self.is_current(game) { night::raised() } else { night::card() };
        press(("game", at), format!("{} v {}", game.home.name, game.away.name))
            .w_full()
            .h(px(LINE_H))
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(14.))
            .bg(back)
            .hover(|s| s.bg(night::raised()))
            .when(first, |d| d.rounded_t(px(16.)))
            .when(last, |d| d.rounded_b(px(16.)))
            .when(!last, |d| d.border_b_1().border_color(night::line()))
            .child(
                bold(14.).w(px(76.)).flex_none().truncate().when(over, |d| d.text_color(night::faint())).child(when(
                    game,
                    now,
                    self.sport.hides,
                )),
            )
            .child(badge(&game.home, 30., window, cx))
            .child(badge(&game.away, 30., window, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .medium(15.)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(format!("{} v {}", game.home.name, game.away.name)),
                    )
                    .child(div().body(13.).text_color(night::muted()).truncate().child(game.league.name.clone())),
            )
            .children(score.map(|s| bold(15.).flex_none().child(s)))
            .when(!over, |d| {
                d.children(self.small_logos(game, (58., 34.), window, cx))
                    .children(self.count(game).map(|c| div().flex_none().body(13.).text_color(night::faint()).child(c)))
            })
            .on_click(cx.listener(move |this, _, _, cx| this.pick_match(id.clone(), cx)))
            .into_any_element()
    }

    fn score(&self, game: &Match) -> Option<String> {
        let shown = !self.sport.hides && !matches!(game.state, State::Planned | State::Off);
        // Cricket adds the overs: "384 & 329/8 (88.1 ov)".
        let known = |s: &Option<String>| {
            s.as_deref().and_then(|s| s.split(" (").next()).filter(|s| !s.is_empty()).map(str::to_owned)
        };
        match (known(&game.home_score), known(&game.away_score)) {
            (Some(home), Some(away)) if shown => Some(format!("{home} : {away}")),
            _ => None,
        }
    }

    fn where_to_watch(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(game) = self.sport.current() else { return Vec::new() };
        let now = Timestamp::now();
        let phase = games::phase(game, now);
        let side = |team: &Team| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .child(badge(team, 84., window, cx))
                .child(bold(15.).h(px(42.)).text_center().line_clamp(2).child(team.name.clone()))
        };
        let middle = self.score(game).unwrap_or_else(|| "v".into());
        let size = if middle.len() > 9 { 14. } else { 26. };
        let half = |from, to| {
            div().flex_1().h_full().bg(linear_gradient(90., linear_color_stop(from, 0.), linear_color_stop(to, 1.)))
        };
        let details = [Some(game.league.name.clone()), game.stage.clone()];
        let details: Vec<_> = details.into_iter().flatten().collect();
        let head = div()
            .flex_none()
            .relative()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .child(half(shade(&game.home), night::card()))
                    .child(half(night::card(), shade(&game.away))),
            )
            .child(
                div()
                    .relative()
                    .px(px(22.))
                    .pt(px(22.))
                    .pb(px(14.))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap(px(12.))
                            .medium(14.)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(div().min_w_0().truncate().child(details.join(", ")))
                            .child(div().flex_none().child(when(game, now, self.sport.hides))),
                    )
                    .child(
                        div()
                            .mt(px(20.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(side(&game.home))
                            .child(bold(size).max_w(px(130.)).flex_none().mb(px(46.)).text_center().child(middle))
                            .child(side(&game.away)),
                    ),
            );
        let shows = self.sport.shows(game);
        let note: Option<&str> = match shows {
            _ if self.ready && self.playlists.is_empty() => {
                Some("Add a playlist in Live TV to see which of your channels have this match.")
            }
            None => Some("Looking through your channels and guide…"),
            Some(shows) if shows.is_empty() && phase == Phase::Next => {
                Some("No channel of yours lists this match yet. Guides often add it closer to the start.")
            }
            Some(shows) if shows.is_empty() => Some("No channel of yours lists this match."),
            Some(_) => None,
        };
        let rows: Vec<_> =
            shows.into_iter().flatten().enumerate().flat_map(|(k, show)| self.show_rows(k, show, window, cx)).collect();
        let body = div()
            .id("where")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(22.))
            .py(px(18.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(bold(17.).pb(px(4.)).child("Where to watch"))
            .children(note.map(|n| div().body(14.).text_color(night::muted()).child(n.to_owned())))
            .children(rows);
        vec![head.into_any_element(), body.into_any_element()]
    }

    /// The best channel, and the others that show the same when they are asked for.
    fn show_rows(&self, k: usize, show: &[Where], window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let open = self.sport.open == Some(k);
        let count = if open { show.len() } else { 1 };
        let rows = show.iter().take(count).enumerate().filter_map(|(at, place)| {
            let channel = self.list.channels.get(place.channel)?;
            let to = place.channel;
            let more = (at == 0 && show.len() > 1).then(|| {
                let label = if open { "Fewer".to_owned() } else { format!("+{}", show.len() - 1) };
                press(("more", k), "Other channels with the same")
                    .h(px(32.))
                    .px(px(9.))
                    .flex()
                    .items_center()
                    .rounded(px(10.))
                    .hover(|s| s.bg(night::control()))
                    .medium(13.)
                    .text_color(night::muted())
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.sport.open = (this.sport.open != Some(k)).then_some(k);
                        cx.notify();
                    }))
            });
            let picture = logo(channel.logo.as_ref(), 54., 40., window, cx);
            let glyph = picture.is_none().then(|| icon("live", 20., night::faint()));
            let (color, word) = if place.sure { (night::good(), "Sure") } else { (night::warning(), "Likely") };
            let row = press(gpui::ElementId::Name(format!("watch-{k}-{at}").into()), channel.name.clone())
                .p(px(10.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(14.))
                .bg(night::card())
                .hover(|s| s.bg(night::raised()))
                .when(at > 0, |d| d.ml(px(18.)))
                .child(
                    div()
                        .w(px(64.))
                        .h(px(50.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(10.))
                        .bg(night::raised())
                        .children(picture)
                        .children(glyph),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div().medium(14.5).font_weight(FontWeight::SEMIBOLD).truncate().child(channel.name.clone()),
                        )
                        .child(div().body(12.5).text_color(night::muted()).line_clamp(2).child(place.why.clone()))
                        .child(div().medium(12.5).font_weight(FontWeight::BOLD).text_color(color).child(word)),
                )
                .children(more)
                .child(icon("play", 18., night::ink()))
                .on_click(cx.listener(move |this, _, window, cx| this.watch(to, window, cx)));
            Some(row.into_any_element())
        });
        rows.collect()
    }

    /// Back from the teams, or away from the page. Returns whether there was something to leave.
    pub(super) fn sport_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.sport.teams.take().is_none() {
            return false;
        }
        window.focus(&self.focus, cx);
        self.read_matches(cx);
        cx.notify();
        true
    }

    pub(super) fn back_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        square("teams-back", "Back to the matches", "left", 40., (night::card(), night::raised(), night::ink()))
            .on_click(cx.listener(|this, _, window, cx| {
                this.sport_back(window, cx);
            }))
    }
}
