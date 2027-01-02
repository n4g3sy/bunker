//! The sport page: the matches of a day, and where to watch each of them.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use feeds::Store;
use feeds::espn::BOARDS;
use feeds::matches::{Followed, League, Match, Matches, State, Team, Which, refresh_ahead, refresh_matches};
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, FontWeight, ListAlignment, ListState, Rgba, SharedString, Stateful, Window, div,
    linear_color_stop, linear_gradient, list, px, rgb,
};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ToSpan};
use library::Art;
use tv::guide::Window as Hours;
use ui::anim::{ease_out, since};
use ui::theme::{Type, mix};
use ui::{icon, night};

use super::games::{self, Filter, Phase, Row, Shows, Side, Where, both_scores, new_scores};
use super::look::{action, logo, press, square};
use super::multi::Chosen;
use super::order::Ghost;
use super::{EDGE, GAP, Live, MENU, Trouble, teams};

/// The source is asked again this often. It decides by itself what can have changed.
const ASK: Duration = Duration::from_secs(20);
const DAYS: i64 = 7;
/// Leagues offered above the matches.
const CHIPS: usize = 8;
/// Matches to come, of each league and team that is followed.
const NEXT: usize = 5;
const CARD_H: f32 = 152.;
const LINE_H: f32 = 62.;
const CHIP_H: f32 = 36.;
/// The matches beside the windows of the multiview.
pub(super) const MATCHES: f32 = 292.;
/// Channels of one match offered there.
const OFFERED: usize = 30;

/// A line of the matches beside the multiview. The numbers are places in `games`, and among the channels of the match.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    Title(&'static str),
    Game(usize),
    Channel(usize, usize),
}

fn on_now() -> Rgba {
    night::live_ink()
}

/// What is known of the matches, and what the page shows of them.
pub struct Fixtures {
    file: PathBuf,
    day: Date,
    /// Those of the day, then those that come later of what is followed.
    games: Arc<Vec<Match>>,
    of_day: usize,
    /// To filter with.
    favourites: Followed,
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
    /// The match whose channels are listed beside the multiview.
    spread: Option<String>,
    lines: Vec<Line>,
    side: ListState,
    hides: bool,
    /// Scores that have just changed: what was there, and since when.
    changed: HashMap<(String, Side), (String, Instant)>,
    /// Read once at least.
    ready: bool,
    asking: bool,
    finding: bool,
    asked: Option<Instant>,
    trouble: Option<Trouble>,
    pub teams: Option<teams::Teams>,
}

/// How long a score takes to give its place to the next one, and to be a match like the others again.
const ROLL: Duration = Duration::from_millis(250);
const GLOW: Duration = Duration::from_millis(1200);

/// A score in letters of `size`. One that has just changed goes up, and the new one comes from under it.
fn rolling(score: String, size: f32, changed: Option<&(String, Instant)>, window: &Window, cx: &gpui::App) -> Div {
    let line = bold(size).flex_none();
    let Some((was, at)) = changed.filter(|(_, at)| since(*at) < ROLL) else { return line.child(score) };
    window.request_animation_frame();
    let gone = ease_out(since(*at).as_secs_f32() / ROLL.as_secs_f32());
    let way = if cx.reduce_motion() { 0. } else { size };
    line.relative()
        .child(div().relative().top(px(way * (1. - gone))).opacity(gone).child(score))
        .child(div().absolute().right_0().top(px(-way * gone)).opacity(1. - gone).child(was.clone()))
}

fn today() -> Date {
    date(Timestamp::now())
}

fn date(at: Timestamp) -> Date {
    at.to_zoned(TimeZone::system()).date()
}

/// "Sat 2 Jan"
fn day_name(day: Date) -> String {
    day.strftime("%a %-d %b").to_string()
}

pub fn clock(at: Timestamp) -> String {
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
        Phase::Next => "TBC".into(),
    }
}

/// The colour of a team, dark enough for white text.
fn shade(team: &Team) -> Rgba {
    let color = team.color.as_deref().and_then(|c| u32::from_str_radix(c, 16).ok()).map_or(night::raised(), rgb);
    mix(night::bg(), color, 0.45)
}

/// The logo of a team, or its letters.
pub fn badge(team: &Team, side: f32, window: &Window, cx: &gpui::App) -> Div {
    let (mut first, mut second) = (&team.logo_dark, &team.logo);
    // A logo made for a dark page can be white.
    if night::bg().r > 0.5 {
        std::mem::swap(&mut first, &mut second);
    }
    let art = first.clone().or_else(|| second.clone()).map(Art::Web);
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
fn chip(id: impl Into<gpui::ElementId>, label: SharedString, picture: Option<AnyElement>, on: bool) -> Stateful<Div> {
    press(id, label.clone())
        .flex_none()
        .h(px(CHIP_H))
        .px(px(14.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(11.))
        .bg(if on { night::accent() } else { night::card() })
        .medium(13.5)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if on { night::on_accent() } else { night::muted() })
        .when(!on, |d| d.hover(|s| s.bg(night::raised())))
        .children(picture)
        .child(label)
}

impl Fixtures {
    pub fn new(file: PathBuf) -> Self {
        Self {
            file,
            day: today(),
            games: Arc::default(),
            of_day: 0,
            favourites: Followed::default(),
            rows: Vec::new(),
            scroll: ListState::new(0, ListAlignment::Top, px(400.)),
            followed: HashSet::new(),
            filter: Filter::Followed,
            picked: None,
            found: HashMap::new(),
            open: None,
            spread: None,
            lines: Vec::new(),
            side: ListState::new(0, ListAlignment::Top, px(400.)),
            hides: false,
            changed: HashMap::new(),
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

    /// Notes which scores are not what they were, before `games` takes their place.
    fn compare(&mut self, games: &[Match]) {
        let now = Instant::now();
        self.changed.retain(|_, (_, at)| at.elapsed() < GLOW);
        self.changed.extend(new_scores(&self.games, games).into_iter().map(|(of, was)| (of, (was, now))));
    }

    fn arrange(&mut self) {
        let rows =
            games::rows(&self.games, self.of_day, &self.filter, &self.followed, Timestamp::now(), self.day == today());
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

    /// The day of a match that is not of the day on screen.
    fn ahead(&self, game: &Match) -> Option<Date> {
        let later = self.games.get(self.of_day..).unwrap_or_default();
        later.iter().any(|m| m.fixture.id == game.fixture.id).then(|| date(game.fixture.start))
    }

    fn shows(&self, game: &Match) -> Option<&Shows> {
        self.found.get(&(self.ahead(game).unwrap_or(self.day), game.fixture.id.clone()))
    }

    /// Every channel of a match, the best one first.
    fn places(&self, game: &Match) -> impl Iterator<Item = &Where> {
        let shows = self.shows(game).map(Vec::as_slice).unwrap_or_default();
        // The best one of each station, then their copies.
        let (first, rest) = (shows.iter().filter_map(|s| s.first()), shows.iter().flat_map(|s| s.iter().skip(1)));
        first.chain(rest).take(OFFERED)
    }

    /// Whether `channel` shows this match now, or shows it next: it can have several in a day.
    fn is_next_on(&self, game: &Match, channel: usize, now: Timestamp) -> bool {
        let turn = |m: &Match| match games::phase(m, now) {
            Phase::Live => Some(None),
            Phase::Next => Some(Some(m.fixture.start)),
            Phase::Over => None,
        };
        let Some(own) = turn(game) else { return false };
        let of_day = self.games.iter().take(self.of_day);
        let mut others = of_day.filter(|m| turn(m).is_some_and(|turn| turn < own));
        !others.any(|m| self.places(m).any(|place| place.channel == channel))
    }

    /// What can be watched today, for the list beside the multiview.
    fn to_pick(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        for row in &self.rows {
            let games = match row {
                Row::Title("Coming up" | "Finished") => break,
                Row::Title(title) => {
                    lines.push(Line::Title(title));
                    continue;
                }
                Row::Live(a, b) => [Some(*a), *b],
                Row::Game(k) => [Some(*k), None],
            };
            for k in games.into_iter().flatten() {
                lines.push(Line::Game(k));
                let game = &self.games[k];
                if self.spread.as_ref() == Some(&game.fixture.id) {
                    lines.extend((0..self.places(game).count()).map(|at| Line::Channel(k, at)));
                }
            }
        }
        lines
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
        self.leave_multi(cx);
        (self.sport_on, self.menu, self.form) = (true, false, None);
        // It opens on what matters to the user, today.
        let sport = &mut self.sport;
        if sport.day != today() {
            (sport.day, sport.games, sport.of_day) = (today(), Arc::default(), 0);
        }
        (sport.filter, sport.picked, sport.open, sport.teams) = (Filter::Followed, None, None, None);
        sport.arrange();
        sport.scroll.scroll_to(gpui::ListOffset::default());
        window.focus(&self.focus, cx);
        self.read_matches(cx);
        self.ask_matches(cx);
        self.ask_ahead(cx);
        cx.notify();
    }

    /// A match, and where to watch it.
    pub fn open_match(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_watching(window, cx);
        self.open_sport(window, cx);
        self.pick_match(id, cx);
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
                    Ok(asked) if asked.answered == 0 && asked.failed > 0 => Some(Trouble {
                        text: "The matches could not be refreshed. Trying again soon.".into(),
                        fault: None,
                    }),
                    Ok(_) => None,
                    Err(error) => Some(Trouble::plain("The matches could not be refreshed.", &error)),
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

    /// Brings the next matches of what is followed, however far they are.
    fn ask_ahead(&mut self, cx: &mut Context<Self>) {
        let file = self.sport.file();
        let work = self.run(async move { refresh_ahead(&feeds::fetch::client()?, &file, Timestamp::now()).await });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            _ = this.update(cx, |this, cx| match done {
                Ok(asked) if asked.answered > 0 => this.read_matches(cx),
                Ok(_) => {}
                Err(error) => log::warn!("coming matches: {error}"),
            });
        })
        .detach();
    }

    pub(super) fn read_matches(&mut self, cx: &mut Context<Self>) {
        let Some(hours) = games::hours(self.sport.day, &TimeZone::system()) else { return };
        let (file, day) = (self.sport.file(), self.sport.day);
        let work = self.run_blocking(move || {
            let store = Matches::open(&file)?;
            let mut games = store.between(hours, Which::All)?;
            let of_day = games.len();
            if day == today() {
                let known: HashSet<_> = games.iter().map(|m| m.fixture.id.clone()).collect();
                let next = store.next(Timestamp::now(), NEXT)?;
                games.extend(next.into_iter().filter(|m| !known.contains(&m.fixture.id)));
            }
            Ok((games, of_day, store.followed()?))
        });
        cx.spawn(async move |this, cx| {
            let read = work.await;
            _ = this.update(cx, |this, cx| {
                let sport = &mut this.sport;
                if sport.day != day {
                    return;
                }
                match read {
                    Ok((games, of_day, mut favourites)) => {
                        favourites.leagues.retain(|(_, on)| *on);
                        favourites.teams.retain(|(_, on)| *on);
                        favourites.leagues.sort_by_key(|(l, _)| games::known(&l.id));
                        let leagues = favourites.leagues.iter().map(|(l, _)| l.id.clone());
                        sport.followed = leagues.chain(favourites.teams.iter().map(|(t, _)| t.id.clone())).collect();
                        (sport.favourites, sport.of_day, sport.ready) = (favourites, of_day, true);
                        sport.compare(&games);
                        sport.games = Arc::new(games);
                        // What was filtered with is not followed any more.
                        if matches!(&sport.filter, Filter::Team(id) if !sport.followed.contains(id)) {
                            sport.filter = Filter::Followed;
                        }
                        sport.arrange();
                        this.find_channels(cx);
                    }
                    Err(error) => {
                        log::error!("matches: {error}");
                        sport.trouble = Some(Trouble::plain("The matches could not be read.", &error));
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
        let sport = &self.sport;
        // The match on screen first when it is of another day, then all those of the day.
        let current = sport.current().filter(|m| sport.shows(m).is_none());
        let later = current.and_then(|m| Some((sport.ahead(m)?, m.clone())));
        let (day, hours, games) = match later.filter(|_| !self.multi.on) {
            Some((day, game)) => {
                let (from, long) = (game.fixture.start, game.fixture.length.min(SignedDuration::from_hours(24)));
                (day, Hours { from, to: from + long }, vec![game])
            }
            None => {
                let Some(hours) = games::hours(sport.day, &TimeZone::system()) else { return };
                let of_day = sport.games.iter().take(sport.of_day);
                (sport.day, hours, of_day.filter(|m| sport.shows(m).is_none()).cloned().collect())
            }
        };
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
                        this.sport.trouble =
                            Some(Trouble::plain("The channels of the matches were not found.", &error));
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
        (sport.day, sport.picked, sport.open) = (day, None, None);
        (sport.games, sport.of_day) = (Arc::default(), 0);
        sport.arrange();
        self.read_matches(cx);
        self.ask_matches(cx);
        cx.notify();
    }

    fn choose_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        (self.sport.filter, self.sport.picked, self.sport.open) = (filter, None, None);
        self.sport.arrange();
        self.sport.scroll.scroll_to(gpui::ListOffset::default());
        self.sport.side.scroll_to(gpui::ListOffset::default());
        self.find_channels(cx);
        cx.notify();
    }

    fn pick_match(&mut self, id: String, cx: &mut Context<Self>) {
        (self.sport.picked, self.sport.open) = (Some(id), None);
        self.find_channels(cx);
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
        let wide = f32::from(ui::frame::view(window).width) - MENU;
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
            .child(self.sport_head(window, cx))
            .child(self.sport_chips(window, cx))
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

    fn sport_head(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
            .children(self.list_ready().then(|| self.views(window, cx)))
    }

    /// What the matches are filtered with.
    fn chips(&self, window: &Window, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let sport = &self.sport;
        let art = |dark: &Option<String>, light: &Option<String>| dark.clone().or_else(|| light.clone()).map(Art::Web);
        let of_league = |l: &League| {
            let name = SharedString::from(games::short(l).to_owned());
            (Filter::League(l.id.clone()), name, art(&l.logo_dark, &l.logo))
        };
        let mut chips = vec![(Filter::Followed, "Following".into(), None), (Filter::All, "All".into(), None)];
        for (team, _) in &sport.favourites.teams {
            chips.push((Filter::Team(team.id.clone()), team.name.clone().into(), art(&team.logo_dark, &team.logo)));
        }
        chips.extend(sport.favourites.leagues.iter().map(|(league, _)| of_league(league)));
        // Next to all the matches, the other leagues of the day: the known ones, then those with the most matches.
        let mut leagues: HashMap<&str, (&League, usize)> = HashMap::new();
        for game in sport.games.iter().take(sport.of_day).filter(|m| !sport.followed.contains(&m.league.id)) {
            leagues.entry(&game.league.id).or_insert((&game.league, 0)).1 += 1;
        }
        let other = matches!(&sport.filter, Filter::League(id) if !sport.followed.contains(id));
        let mut leagues: Vec<_> = leagues.into_values().filter(|_| sport.filter == Filter::All || other).collect();
        leagues.sort_by_key(|(league, count)| (games::known(&league.id), std::cmp::Reverse(*count), &league.name));
        for (at, (league, _)) in leagues.into_iter().enumerate() {
            let chip = of_league(league);
            if at < CHIPS || sport.filter == chip.0 {
                chips.push(chip);
            }
        }
        let chips = chips.into_iter().enumerate().map(|(k, (filter, label, art))| {
            let on = filter == sport.filter;
            chip(("filter", k), label, logo(art.as_ref(), 18., 18., window, cx), on)
                .on_click(cx.listener(move |this, _, _, cx| this.choose_filter(filter.clone(), cx)))
        });
        chips.collect()
    }

    fn sport_chips(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let chips = self.chips(window, cx);
        div()
            .flex_none()
            .px(px(EDGE))
            .flex()
            .items_start()
            .gap(px(12.))
            .child(
                div()
                    .id("filters")
                    .flex_1()
                    .min_w_0()
                    // Three lines, and the rest by scrolling.
                    .max_h(px(CHIP_H * 3. + 16.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .children(chips),
            )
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
            _ if !sport.ready => "Getting the matches of this day…",
            Filter::Followed if sport.followed.is_empty() => "Follow teams and leagues to find their matches here.",
            _ if sport.asking => "Looking for matches…",
            Filter::All => "No matches on this day.",
            _ if sport.day == today() => "Nothing on today, and no coming matches are published yet.",
            _ => "No matches on this day for what you follow.",
        };
        let choose = (sport.ready && sport.filter == Filter::Followed && sport.followed.is_empty()).then(|| {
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
            .children(sport.trouble.clone().map(|t| t.line("report-sport")))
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
                    .children(trouble.map(|t| t.line("report-sport").body(13.5)))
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
        let side = |team: &Team, score: &Option<String>, side: Side| {
            let changed = self.sport.changed.get(&(game.fixture.id.clone(), side)).filter(|_| !hides);
            let glow = changed.map_or(0., |(_, at)| 1. - since(*at).as_secs_f32() / GLOW.as_secs_f32()).max(0.);
            if glow > 0. {
                window.request_animation_frame();
            }
            let score = score.clone().filter(|s| !hides && !s.is_empty() && game.state != State::Planned);
            // Cricket writes sentences.
            let size = if score.as_ref().is_some_and(|s| s.len() > 6) { 14. } else { 19. };
            div()
                .relative()
                .flex()
                .items_center()
                .gap(px(12.))
                .when(glow > 0., |d| {
                    let light = Rgba { a: 0.12 * glow, ..night::ink() };
                    d.child(div().absolute().inset(px(-5.)).rounded(px(10.)).bg(light))
                })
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
                .children(score.map(|s| rolling(s, size, changed, window, cx)))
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
            .border_color(if self.is_current(game) { night::accent() } else { night::card() })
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
            .child(side(&game.home, &game.home_score, Side::Home))
            .child(side(&game.away, &game.away_score, Side::Away))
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
                div()
                    .w(px(76.))
                    .flex_none()
                    .children(
                        self.sport
                            .ahead(game)
                            .map(|day| div().body(13.).text_color(night::muted()).child(day_name(day))),
                    )
                    .child(bold(14.).truncate().when(over, |d| d.text_color(night::faint())).child(when(
                        game,
                        now,
                        self.sport.hides,
                    ))),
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
        both_scores(game).filter(|_| shown)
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
        let score = self.score(game);
        let changed = self.sport.changed.get(&(game.fixture.id.clone(), Side::Both)).filter(|_| score.is_some());
        let middle = score.unwrap_or_else(|| "v".into());
        let size = if middle.len() > 9 { 14. } else { 26. };
        let middle = rolling(middle, size, changed, window, cx);
        let half = |from, to| {
            div().flex_1().h_full().bg(linear_gradient(90., linear_color_stop(from, 0.), linear_color_stop(to, 1.)))
        };
        let time = when(game, now, self.sport.hides);
        let time = match self.sport.ahead(game) {
            Some(day) => format!("{}, {time}", day_name(day)).into(),
            None => time,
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
                            .child(div().flex_none().child(time)),
                    )
                    .child(
                        div()
                            .mt(px(20.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(side(&game.home))
                            .child(middle.max_w(px(130.)).mb(px(46.)).text_center())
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
                .child(
                    press(gpui::ElementId::Name(format!("beside-{k}-{at}").into()), "Add to Multiview")
                        .size(px(36.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(10.))
                        .hover(|s| s.bg(night::control()))
                        .child(icon("multi", 18., night::muted()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&this.focus, cx);
                            this.put_beside(to, cx);
                        })),
                )
                .child(icon("play", 18., night::ink()))
                .on_click(cx.listener(move |this, _, window, cx| this.watch(to, window, cx)));
            Some(row.into_any_element())
        });
        rows.collect()
    }

    // ---- beside the multiview --------------------------------------------------------------

    /// The multiview is for what is on: the list beside it has the matches of today.
    pub(super) fn matches_to_pick(&mut self, cx: &mut Context<Self>) {
        self.sport.spread = None;
        self.sport.side.scroll_to(gpui::ListOffset::default());
        self.choose_day(today(), cx);
    }

    /// Gives a match a window, with its best channel. One that has a window already is heard.
    fn seat_match(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(game) = self.sport.games.get(at) else { return };
        let mut places = self.sport.places(game).map(|place| place.channel);
        let best = places.next();
        let channel = best.into_iter().chain(places).find(|channel| self.is_seated(*channel)).or(best);
        match channel {
            Some(channel) => self.seat_channel(channel, cx),
            None if self.sport.shows(game).is_none() => {
                self.say_in_multi("Still looking through your channels for this match", cx);
            }
            None => self.say_in_multi("No channel of yours lists this match", cx),
        }
    }

    /// Over the multiview, where the page of the channels has its search.
    pub(super) fn sport_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let chips = self.chips(window, cx);
        div()
            .flex_none()
            .h(px(72.))
            .px(px(EDGE))
            .flex()
            .items_center()
            .gap(px(16.))
            .child(div().id("filters").flex_1().min_w_0().flex().gap(px(8.)).overflow_x_scroll().children(chips))
            .child(self.views(window, cx))
    }

    pub(super) fn matches_column(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let lines = self.sport.to_pick();
        if lines != self.sport.lines {
            let top = self.sport.side.logical_scroll_top();
            self.sport.side.reset(lines.len());
            self.sport.side.scroll_to(top);
            self.sport.lines = lines;
        }
        let empty = self.sport.lines.is_empty().then(|| {
            let text = match self.sport.filter {
                _ if !self.sport.ready || self.sport.asking => "Looking for matches…",
                Filter::All => "No more matches today.",
                _ => "Nothing more today for what you follow. Press All to see every match.",
            };
            div().px(px(8.)).body(14.).text_color(night::muted()).child(text)
        });
        let rows = list(
            self.sport.side.clone(),
            cx.processor(|this: &mut Self, k: usize, window, cx| match this.sport.lines.get(k).copied() {
                Some(Line::Title(title)) => bold(15.)
                    .px(px(6.))
                    .pt(px(if k == 0 { 0. } else { 10. }))
                    .pb(px(8.))
                    .child(title)
                    .into_any_element(),
                Some(Line::Game(at)) => this.match_to_pick(at, window, cx),
                Some(Line::Channel(game, at)) => this.channel_to_pick(game, at, window, cx),
                None => div().into_any_element(),
            }),
        );
        div()
            .w(px(MATCHES))
            .h_full()
            .flex_none()
            .pt(px(20.))
            .px(px(10.))
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(night::line())
            .child(bold(28.).flex_none().px(px(6.)).pb(px(14.)).child("Sport"))
            .children(empty)
            .child(rows.flex_1().min_h_0())
    }

    fn match_to_pick(&self, at: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(game) = self.sport.games.get(at) else { return div().into_any_element() };
        let (now, hides) = (Timestamp::now(), self.sport.hides);
        let live = games::phase(game, now) == Phase::Live;
        let places: Vec<_> = self.sport.places(game).collect();
        let here = |channel| self.is_seated(channel) && self.sport.is_next_on(game, channel, now);
        let seated = places.iter().find(|place| here(place.channel));
        let side = |team: &Team, score: &Option<String>| {
            let score = score.clone().filter(|s| live && !hides && !s.is_empty() && game.state != State::Planned);
            let name = div().flex_1().min_w_0().truncate().medium(14.).font_weight(FontWeight::SEMIBOLD);
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(badge(team, 20., window, cx))
                .child(name.child(team.name.clone()))
                // Cricket writes sentences.
                .children(score.map(|s| bold(if s.len() > 6 { 12. } else { 14. }).max_w(px(110.)).truncate().child(s)))
        };
        let best = seated.or(places.first()).and_then(|place| self.list.channels.get(place.channel));
        let words: SharedString = match best {
            Some(channel) => channel.name.clone(),
            None if self.sport.shows(game).is_none() => "Looking for its channels…".into(),
            None => "No channel of yours".into(),
        };
        let open = self.sport.spread.as_ref() == Some(&game.fixture.id);
        let id = game.fixture.id.clone();
        let more = (places.len() > 1).then(|| {
            let label = if open { "Fewer".to_owned() } else { format!("+{}", places.len() - 1) };
            press(("pick-more", at), "Other channels with this match")
                .flex_none()
                .h(px(26.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .bg(night::control())
                .hover(|s| s.bg(night::line()))
                .medium(12.5)
                .text_color(night::ink())
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let same = this.sport.spread.as_ref() == Some(&id);
                    this.sport.spread = (!same).then(|| id.clone());
                    cx.notify();
                }))
        });
        let name = SharedString::from(format!("{} v {}", game.home.name, game.away.name));
        let card = press(("pick", at), name.clone())
            .w_full()
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .rounded(px(14.))
            .bg(night::card())
            .border_2()
            .border_color(if seated.is_some() { night::accent() } else { night::card() })
            .when(self.sport.shows(game).is_some_and(Vec::is_empty), |d| d.opacity(0.55))
            .hover(|s| s.bg(night::raised()))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(px(8.))
                    .body(12.5)
                    .text_color(night::faint())
                    .child(div().min_w_0().truncate().child(games::short(&game.league).to_owned()))
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(130.))
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .when(live, |d| d.text_color(on_now()))
                            .child(when(game, now, hides)),
                    ),
            )
            .child(side(&game.home, &game.home_score))
            .child(side(&game.away, &game.away_score))
            .child(
                div()
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .body(12.5)
                    .text_color(night::muted())
                    .children(seated.map(|_| icon("check", 15., night::ink())))
                    .child(div().flex_1().min_w_0().truncate().child(words))
                    .children(more),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.seat_match(at, cx);
            }));
        let card = match seated.or(places.first()) {
            Some(place) => {
                let art = self.list.channels.get(place.channel).and_then(|c| c.logo.clone());
                card.on_drag(Chosen(place.channel), move |_, offset, window, cx| {
                    let start = window.mouse_position();
                    cx.new(|_| Ghost::new(name.clone(), art.clone(), start, offset))
                })
            }
            None => card,
        };
        div().w_full().pb(px(8.)).child(card).into_any_element()
    }

    /// One of the channels of a match, for who wants another than the best.
    fn channel_to_pick(&self, game: usize, at: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let place = self.sport.games.get(game).and_then(|game| self.sport.places(game).nth(at));
        let Some((place, item)) = place.and_then(|p| Some((p, self.list.channels.get(p.channel)?))) else {
            return div().into_any_element();
        };
        let channel = place.channel;
        let picture = logo(item.logo.as_ref(), 26., 22., window, cx);
        let glyph = picture.is_none().then(|| icon("live", 16., night::faint()));
        let (color, word) = if place.sure { (night::good(), "Sure") } else { (night::warning(), "Likely") };
        let (name, art) = (item.name.clone(), item.logo.clone());
        let row = press(gpui::ElementId::Name(format!("pick-{game}-{at}").into()), item.name.clone())
            .ml(px(10.))
            .h(px(40.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(9.))
            .rounded(px(10.))
            .hover(|s| s.bg(night::raised()))
            .child(div().w(px(28.)).flex_none().flex().justify_center().children(picture).children(glyph))
            .child(div().flex_1().min_w_0().truncate().medium(13.5).text_color(night::ink()).child(item.name.clone()))
            .child(match self.is_seated(channel) {
                true => icon("check", 15., night::ink()).into_any_element(),
                false => div().flex_none().body(12.).text_color(color).child(word).into_any_element(),
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus, cx);
                this.seat_channel(channel, cx);
            }))
            .on_drag(Chosen(channel), move |_, offset, window, cx| {
                let start = window.mouse_position();
                cx.new(|_| Ghost::new(name.clone(), art.clone(), start, offset))
            });
        div().w_full().pb(px(4.)).child(row).into_any_element()
    }

    /// Back from the teams, or away from the page. Returns whether there was something to leave.
    pub(super) fn sport_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.sport.teams.take().is_none() {
            return false;
        }
        window.focus(&self.focus, cx);
        self.read_matches(cx);
        self.ask_ahead(cx);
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

#[cfg(test)]
impl Live {
    /// Whether the list beside the multiview marks a match as in a window.
    pub fn marks(&self, at: usize) -> bool {
        let game = &self.sport.games[at];
        let mut channels = self.sport.places(game).map(|place| place.channel);
        channels.any(|c| self.is_seated(c) && self.sport.is_next_on(game, c, Timestamp::now()))
    }

    /// The page with matches, each with the channels that show it. The first two are on now, the others come after one
    /// another. Nothing is asked from the source.
    pub fn open_sport_with(&mut self, games: &[(&str, &str, &[usize])], cx: &mut Context<Self>) {
        let now = Timestamp::now();
        let games = games.iter().enumerate().map(|(k, (home, away, channels))| {
            let later = k.saturating_sub(1) as i64;
            let team = |name: &str| Team { id: name.into(), name: name.into(), ..Team::default() };
            let game = Match {
                fixture: sport::Fixture {
                    id: format!("{home} v {away}"),
                    espn: None,
                    league: Vec::new(),
                    home: sport::Team { name: (*home).into(), aliases: Vec::new(), nicknames: Vec::new(), code: None },
                    away: sport::Team { name: (*away).into(), aliases: Vec::new(), nicknames: Vec::new(), code: None },
                    start: now + SignedDuration::from_hours(later),
                    length: SignedDuration::from_hours(2),
                },
                league: League::default(),
                home: team(home),
                away: team(away),
                timed: true,
                stage: None,
                state: if later == 0 { State::Live } else { State::Planned },
                detail: None,
                home_score: None,
                away_score: None,
            };
            let of = |channel: &usize| vec![Where { channel: *channel, sure: true, why: "".into() }];
            self.sport.found.insert((today(), game.fixture.id.clone()), channels.iter().map(of).collect());
            game
        });
        let games: Vec<_> = games.collect();
        let sport = &mut self.sport;
        (sport.day, sport.of_day, sport.games, sport.filter) = (today(), games.len(), Arc::new(games), Filter::All);
        (sport.ready, sport.asked) = (true, Some(Instant::now()));
        sport.arrange();
        self.sport_on = true;
        cx.notify();
    }
}
