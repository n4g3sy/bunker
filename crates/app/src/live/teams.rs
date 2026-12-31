//! Which leagues and teams are followed. Any league can be chosen, and each one can be switched off for a while.

use std::collections::HashMap;

use feeds::matches::{Favourite, Followed, League, Matches, Team, refresh_leagues, refresh_teams};
use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, Entity, FontWeight, SharedString, Stateful, Subscription, UniformListScrollHandle,
    Window, div, px, uniform_list,
};
use jiff::Timestamp;
use library::Art;
use tv::words::words;
use ui::anim::use_spring;
use ui::input::Changed;
use ui::spring::Tune;
use ui::theme::{Type, mix};
use ui::{TextField, icon, night};

use super::fixtures::{badge, crest};
use super::games::{KNOWN, known, short, sport_name};
use super::look::{action, popping, press, search};
use super::{EDGE, GAP, Live, MENU, sentence};

const SIDE: f32 = 340.;
const TILE: f32 = 132.;
const TILE_H: f32 = 118.;

pub struct Teams {
    leagues: Vec<League>,
    /// Every team that is known, to search.
    everyone: Vec<Person>,
    followed: Followed,
    /// By league or team: whether it is switched on.
    on: HashMap<String, bool>,
    /// The lines below the first one: what fits what was typed.
    shown: Vec<Line>,
    /// Without one, everything that is followed.
    league: Option<League>,
    teams: Vec<Team>,
    asking: bool,
    trouble: Option<SharedString>,
    filter: Entity<TextField>,
    scroll: UniformListScrollHandle,
    _typed: Subscription,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    League(usize),
    Team(usize),
}

/// A team as it is searched.
struct Person {
    team: Team,
    /// The best known of its leagues, its own country's before a cup.
    league: SharedString,
    rank: usize,
    words: String,
}

struct Read {
    leagues: Vec<League>,
    everyone: Vec<Person>,
    followed: Followed,
}

fn read(store: &Matches) -> feeds::Result<Read> {
    let leagues = store.leagues()?;
    let everyone = everyone(&leagues, store.everyone()?);
    Ok(Read { leagues, everyone, followed: store.followed()? })
}

/// Followed, then well known, then by sport and name.
fn sort(leagues: &mut [League], followed: &HashMap<String, bool>) {
    leagues.sort_by_cached_key(|l| (!followed.contains_key(&l.id), known(&l.id), sport_name(&l.sport), l.name.clone()));
}

/// Every club in it also plays in a league of its own.
const CHAMPIONS: &str = "s:600~l:775";

fn everyone(leagues: &[League], teams: Vec<(Team, Vec<String>)>) -> Vec<Person> {
    let by_id: HashMap<&str, &League> = leagues.iter().map(|l| (l.id.as_str(), l)).collect();
    let all = teams.into_iter().filter_map(|(team, plays)| {
        let league =
            plays.iter().filter_map(|id| by_id.get(id.as_str())).min_by_key(|l| (l.id == CHAMPIONS, known(&l.id)))?;
        let names = std::iter::once(&team.name).chain(&team.aliases).chain(&team.nicknames).chain(&team.code);
        let words = names.chain([&league.name]).chain(&league.names).map(|n| plain(n)).collect::<Vec<_>>().join(" ");
        Some(Person { league: short(league).to_owned().into(), rank: known(&league.id), words, team })
    });
    all.collect()
}

/// Small letters without accents or signs: "Atlético" is found with "atletico".
fn plain(text: &str) -> String {
    words(text).join(" ")
}

/// The words that were typed, without those that every club has.
fn typed(query: &str) -> Vec<String> {
    let all = words(query);
    let some: Vec<_> = all.iter().filter(|w| !["fc", "afc", "cf", "the"].contains(&w.as_str())).cloned().collect();
    if some.is_empty() { all } else { some }
}

/// Whether every typed word begins a word of `text`.
fn fits(text: &str, typed: &[String]) -> bool {
    typed.iter().all(|t| text.split(' ').any(|w| w.starts_with(t.as_str())))
}

/// The teams whose own name fits, the leagues, then the teams found by their league. Without a query, only the leagues.
fn lines(leagues: &[League], everyone: &[Person], query: &str) -> Vec<Line> {
    let typed = typed(query);
    let fits_league = |l: &League| {
        let names = std::iter::once(&l.name).chain(&l.names).map(|n| plain(n)).chain([plain(sport_name(&l.sport))]);
        fits(&names.collect::<Vec<_>>().join(" "), &typed)
    };
    let leagues = (0..leagues.len()).filter(|k| fits_league(&leagues[*k])).map(Line::League);
    if typed.is_empty() {
        return leagues.collect();
    }
    let mut teams: Vec<_> = (0..everyone.len()).filter(|k| fits(&everyone[*k].words, &typed)).collect();
    let by_league = |k: &usize| {
        let Team { name, aliases, nicknames, .. } = &everyone[*k].team;
        let names = std::iter::once(name).chain(aliases).chain(nicknames).map(|n| plain(n));
        !fits(&names.collect::<Vec<_>>().join(" "), &typed)
    };
    teams.sort_by_cached_key(|k| (by_league(k), everyone[*k].rank));
    let named = teams.iter().take_while(|k| !by_league(k)).count();
    let (named, others) = teams.split_at(named);
    let line = |k: &usize| Line::Team(*k);
    named.iter().map(line).chain(leagues).chain(others.iter().map(line)).collect()
}

fn picture(league: &League) -> Option<Art> {
    league.logo_dark.clone().or_else(|| league.logo.clone()).map(Art::Web)
}

/// Something that is on or off. `of` is what it is about: the lines of a list are drawn again for others.
#[derive(IntoElement)]
struct Switch {
    of: SharedString,
    on: bool,
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
        let at = use_spring(self.of, f32::from(self.on), Tune::PANEL, window, cx);
        let full = at.clamp(0., 1.);
        let knob = div().absolute().top(px(3.)).left(px(3. + 16. * at)).size(px(18.)).rounded_full();
        div()
            .relative()
            .w(px(40.))
            .h(px(24.))
            .flex_none()
            .rounded_full()
            .bg(mix(night::control(), night::blue(), full))
            .child(knob.bg(mix(night::faint(), night::ink(), full)))
    }
}

fn star(of: &str, on: bool) -> impl IntoElement + use<> {
    let glyph = if on { icon("star", 18., night::warning()) } else { icon("unstar", 18., night::faint()) };
    popping(format!("pop-{of}"), on, glyph)
}

fn toggle(id: impl Into<gpui::ElementId>, of: &str, name: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let switch = Switch { of: format!("switch-{of}").into(), on };
    press(id, name).role(gpui::accesskit::Role::Switch).aria_toggled(on.into()).rounded_full().child(switch)
}

impl Teams {
    fn arrange(&mut self, cx: &gpui::App) {
        sort(&mut self.leagues, &self.on);
        self.shown = lines(&self.leagues, &self.everyone, self.filter.read(cx).text());
    }
}

impl Live {
    pub(super) fn open_teams(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let filter = cx.new(|cx| TextField::new("Find a team or a league", cx));
        let typed = cx.subscribe(&filter, |this: &mut Self, _, _: &Changed, cx| {
            if let Some(teams) = &mut this.sport.teams {
                teams.arrange(cx);
                teams.scroll.scroll_to_item_strict(0, gpui::ScrollStrategy::Top);
            }
            cx.notify();
        });
        self.sport.teams = Some(Teams {
            leagues: Vec::new(),
            everyone: Vec::new(),
            followed: Followed::default(),
            on: HashMap::new(),
            shown: Vec::new(),
            league: None,
            teams: Vec::new(),
            asking: true,
            trouble: None,
            filter,
            scroll: UniformListScrollHandle::new(),
            _typed: typed,
        });
        window.focus(&self.focus, cx);
        self.read_leagues(cx);
        let file = self.sport.file();
        let work = self.run(async move {
            let (client, now) = (feeds::fetch::client()?, Timestamp::now());
            let done = refresh_leagues(&client, &file, now).await;
            // The teams of the leagues that many follow, so that they can be searched.
            let leagues = Matches::open(&file)?.leagues()?;
            for league in leagues.iter().filter(|l| KNOWN.contains(&l.id.as_str())) {
                if let Err(error) = refresh_teams(&client, &file, league, now).await {
                    log::warn!("teams of {}: {error}", league.name);
                }
            }
            done
        });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            _ = this.update(cx, |this, cx| {
                if let Some(teams) = &mut this.sport.teams {
                    teams.asking = false;
                    teams.trouble = done.err().map(|e| format!("Some leagues are missing. {}", sentence(&e)).into());
                    this.read_leagues(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn read_leagues(&mut self, cx: &mut Context<Self>) {
        let file = self.sport.file();
        let work = self.run_blocking(move || read(&Matches::open(&file)?));
        cx.spawn(async move |this, cx| {
            let done = work.await;
            _ = this.update(cx, |this, cx| {
                let Some(teams) = &mut this.sport.teams else { return };
                match done {
                    Ok(read) => {
                        let Followed { leagues, teams: some } = &read.followed;
                        let ids = leagues.iter().map(|(l, on)| (l.id.clone(), *on));
                        teams.on = ids.chain(some.iter().map(|(t, on)| (t.id.clone(), *on))).collect();
                        (teams.leagues, teams.everyone, teams.followed) = (read.leagues, read.everyone, read.followed);
                        teams.arrange(cx);
                    }
                    Err(error) => teams.trouble = Some(sentence(&error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn choose_league(&mut self, league: Option<League>, cx: &mut Context<Self>) {
        let Some(teams) = &mut self.sport.teams else { return };
        (teams.league, teams.teams) = (league.clone(), Vec::new());
        cx.notify();
        let Some(league) = league else { return };
        self.read_teams(league.id.clone(), cx);
        let (file, id) = (self.sport.file(), league.id.clone());
        let work =
            self.run(async move { refresh_teams(&feeds::fetch::client()?, &file, &league, Timestamp::now()).await });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            _ = this.update(cx, |this, cx| {
                if let Err(error) = &done {
                    log::warn!("teams of a league: {error}");
                }
                this.read_teams(id, cx);
            });
        })
        .detach();
    }

    fn read_teams(&mut self, league: String, cx: &mut Context<Self>) {
        let (file, id) = (self.sport.file(), league.clone());
        let work = self.run_blocking(move || Matches::open(&file)?.teams(&id));
        cx.spawn(async move |this, cx| {
            let read = work.await;
            _ = this.update(cx, |this, cx| {
                let teams = this.sport.teams.as_mut().filter(|t| t.league.as_ref().is_some_and(|l| l.id == league));
                if let (Some(teams), Ok(read)) = (teams, read) {
                    teams.teams = read;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Follows, or switches on and off. `None` forgets.
    fn follow(&mut self, what: Vec<Favourite>, on: Option<bool>, cx: &mut Context<Self>) {
        let Some(teams) = &mut self.sport.teams else { return };
        // At once on screen: the database follows.
        for Favourite::League(id) | Favourite::Team(id) in &what {
            match on {
                Some(on) => drop(teams.on.insert(id.clone(), on)),
                None => drop(teams.on.remove(id)),
            }
        }
        // The list of teams has names that guides use, and boards leave out.
        if on == Some(true) {
            let leagues = teams.leagues.iter().filter(|l| what.contains(&Favourite::League(l.id.clone())));
            for league in leagues.cloned().collect::<Vec<_>>() {
                let file = self.sport.file();
                self.handle.spawn(async move {
                    let done = match feeds::fetch::client() {
                        Ok(client) => refresh_teams(&client, &file, &league, Timestamp::now()).await,
                        Err(error) => Err(error),
                    };
                    if let Err(error) = done {
                        log::warn!("teams of a league: {error}");
                    }
                });
            }
        }
        let file = self.sport.file();
        let work = self.run_blocking(move || {
            let store = Matches::open(&file)?;
            what.iter().try_for_each(|what| match on {
                Some(on) => store.follow(what, on),
                None => store.unfollow(what),
            })?;
            store.followed()
        });
        cx.spawn(async move |this, cx| {
            let done = work.await;
            _ = this.update(cx, |this, cx| {
                let Some(teams) = &mut this.sport.teams else { return };
                match done {
                    // The list keeps its order under the pointer until it is opened again.
                    Ok(followed) => teams.followed = followed,
                    Err(error) => teams.trouble = Some(sentence(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn teams_typing(&self, window: &Window, cx: &gpui::App) -> bool {
        let field = self.sport.teams.as_ref().filter(|_| self.sport_on).map(|t| &t.filter);
        field.is_some_and(|f| gpui::Focusable::focus_handle(f, cx).is_focused(window))
    }

    pub(super) fn teams_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(teams) = &self.sport.teams else { return false };
        if key == "/" {
            window.focus(&gpui::Focusable::focus_handle(&teams.filter, cx), cx);
            return true;
        }
        false
    }

    // ---- drawing -------------------------------------------------------------------------

    pub(super) fn teams_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let back = self.back_button(cx);
        let Some(teams) = &self.sport.teams else { return div().into_any_element() };
        // What is followed, then the leagues.
        let rows = uniform_list(
            "leagues",
            teams.shown.len() + 1,
            cx.processor(|this: &mut Self, range: std::ops::Range<usize>, window, cx| {
                range.filter_map(|k| this.league_row(k, window, cx)).collect::<Vec<_>>()
            }),
        );
        let note = teams.trouble.clone().map(|t| (t, night::warning()));
        let note = note.or_else(|| teams.asking.then(|| ("Getting leagues and teams…".into(), night::muted())));
        let side = div()
            .w(px(SIDE))
            .h_full()
            .flex_none()
            .pt(px(18.))
            .px(px(12.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .border_r_1()
            .border_color(night::line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(back)
                    .child(div().medium(19.).font_weight(FontWeight::BOLD).child("Teams and leagues")),
            )
            .child(search(&teams.filter, 42.))
            .children(note.map(|(text, color)| div().px(px(4.)).body(13.).text_color(color).child(text)))
            .child(rows.track_scroll(&teams.scroll).flex_1().min_h_0());
        let main = match &teams.league {
            Some(league) => self.league_teams(league, teams, window, cx),
            None => self.all_followed(teams, window, cx),
        };
        div().flex_1().min_w_0().h_full().flex().child(side).child(main).into_any_element()
    }

    fn league_row(&self, k: usize, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let teams = self.sport.teams.as_ref()?;
        let row = |id: gpui::ElementId, name: SharedString, here: bool| {
            press(id, name)
                .w_full()
                .h(px(54.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(12.))
                .when(here, |d| d.bg(night::raised()))
                .hover(|s| s.bg(night::raised()))
        };
        let words = |name: SharedString, below: SharedString| {
            div()
                .flex_1()
                .min_w_0()
                .child(div().medium(14.).font_weight(FontWeight::SEMIBOLD).truncate().child(name))
                .child(div().body(12.5).text_color(night::faint()).truncate().child(below))
        };
        let Some(at) = k.checked_sub(1) else {
            let count = teams.on.len();
            let below = if count == 1 { "1 team or league".into() } else { format!("{count} teams and leagues") };
            let row = row("followed".into(), "Following".into(), teams.league.is_none())
                .child(div().size(px(32.)).flex_none().flex().items_center().justify_center().child(icon(
                    "star",
                    20.,
                    night::warning(),
                )))
                .child(words("Following".into(), below.into()))
                .on_click(cx.listener(|this, _, _, cx| this.choose_league(None, cx)));
            return Some(row.into_any_element());
        };
        let league = match *teams.shown.get(at)? {
            Line::League(k) => teams.leagues.get(k)?,
            Line::Team(k) => {
                let Person { team, league, .. } = teams.everyone.get(k)?;
                let on = teams.on.contains_key(&team.id);
                let what = Favourite::Team(team.id.clone());
                let row = row(("found", at).into(), team.name.clone().into(), false)
                    .aria_toggled(on.into())
                    .child(badge(team, 32., window, cx))
                    .child(words(team.name.clone().into(), league.clone()))
                    .child(div().w(px(40.)).flex().justify_center().child(star(&team.id, on)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.follow(vec![what.clone()], (!on).then_some(true), cx);
                    }));
                return Some(row.into_any_element());
            }
        };
        let here = teams.league.as_ref().is_some_and(|l| l.id == league.id);
        let on = teams.on.get(&league.id) == Some(&true);
        let (picked, what) = (league.clone(), Favourite::League(league.id.clone()));
        let name = SharedString::from(league.name.clone());
        let row = row(("league", at).into(), name.clone(), here)
            .child(crest(picture(league).as_ref(), &league.name, 32., window, cx))
            .child(words(name.clone(), sport_name(&league.sport).into()))
            .child(toggle(("league-on", at), &league.id, format!("Follow {name}"), on).on_click(cx.listener(
                move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.follow(vec![what.clone()], Some(!on), cx);
                },
            )))
            .on_click(cx.listener(move |this, _, _, cx| this.choose_league(Some(picked.clone()), cx)));
        Some(row.into_any_element())
    }

    fn league_teams(&self, league: &League, teams: &Teams, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let wide = f32::from(window.viewport_size().width) - MENU - SIDE - 2. * EDGE;
        let columns = (((wide + GAP) / (TILE + GAP)).floor() as usize).max(1);
        let tiles = teams.teams.iter().enumerate().map(|(k, team)| {
            let on = teams.on.contains_key(&team.id);
            let what = Favourite::Team(team.id.clone());
            press(("team", k), team.name.clone())
                .aria_toggled(on.into())
                .relative()
                .w(px((wide - GAP * (columns - 1) as f32) / columns as f32 - 0.5))
                .h(px(TILE_H))
                .p(px(8.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .rounded(px(16.))
                .bg(if on { night::raised() } else { night::card() })
                .hover(|s| s.bg(night::raised()))
                .child(badge(team, 56., window, cx))
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .medium(13.)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(team.name.clone()),
                )
                .child(div().absolute().top(px(9.)).right(px(9.)).child(star(&team.id, on)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.follow(vec![what.clone()], (!on).then_some(true), cx);
                }))
        });
        let tiles: Vec<_> = tiles.collect();
        let empty = tiles.is_empty().then(|| {
            div().body(14.5).text_color(night::muted()).child("The teams come with the first matches of this league.")
        });
        let all: Vec<_> = teams.teams.iter().map(|t| Favourite::Team(t.id.clone())).collect();
        let none = all.clone();
        div()
            .id("teams")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .px(px(EDGE))
            .py(px(22.))
            .flex()
            .flex_col()
            .gap(px(18.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div().medium(24.).font_weight(FontWeight::BOLD).truncate().child(league.name.clone()),
                            )
                            .child(
                                div()
                                    .body(14.)
                                    .text_color(night::muted())
                                    .child("Star a team to find its matches under Following, whatever the league."),
                            ),
                    )
                    .when(!tiles.is_empty(), |d| {
                        d.child(
                            action("star-all", "Star all", false)
                                .on_click(cx.listener(move |this, _, _, cx| this.follow(all.clone(), Some(true), cx))),
                        )
                        .child(
                            action("star-none", "Clear", false)
                                .on_click(cx.listener(move |this, _, _, cx| this.follow(none.clone(), None, cx))),
                        )
                    }),
            )
            .children(empty)
            .child(div().flex().flex_wrap().gap(px(GAP)).children(tiles))
            .into_any_element()
    }

    fn all_followed(&self, teams: &Teams, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Followed { leagues, teams: some } = &teams.followed;
        let mut rows = Vec::new();
        let leagues = leagues.iter().map(|(l, _)| {
            (Favourite::League(l.id.clone()), &l.id, &l.name, crest(picture(l).as_ref(), &l.name, 34., window, cx))
        });
        let some = some.iter().map(|(t, _)| (Favourite::Team(t.id.clone()), &t.id, &t.name, badge(t, 34., window, cx)));
        for (title, list) in [("Teams", some.collect::<Vec<_>>()), ("Leagues", leagues.collect())] {
            if list.is_empty() {
                continue;
            }
            rows.push(div().pt(px(10.)).medium(17.).font_weight(FontWeight::BOLD).child(title).into_any_element());
            for (what, id, name, picture) in list {
                // Unfollowed a moment ago.
                let Some(&on) = teams.on.get(id) else { continue };
                let gone = what.clone();
                let row = div()
                    .h(px(60.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .rounded(px(14.))
                    .bg(night::card())
                    .child(picture)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .medium(15.)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if on { night::ink() } else { night::faint() })
                            .child(name.clone()),
                    )
                    .child(
                        press(gpui::ElementId::Name(format!("forget-{id}").into()), format!("Stop following {name}"))
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(10.))
                            .hover(|s| s.bg(night::control()))
                            .medium(13.5)
                            .text_color(night::muted())
                            .child("Remove")
                            .on_click(cx.listener(move |this, _, _, cx| this.follow(vec![gone.clone()], None, cx))),
                    )
                    .child(
                        toggle(gpui::ElementId::Name(format!("on-{id}").into()), id, format!("Show {name}"), on)
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.follow(vec![what.clone()], Some(!on), cx)),
                            ),
                    );
                rows.push(row.into_any_element());
            }
        }
        let empty = rows.is_empty();
        let text = match empty {
            true => "Search for a team on the left and star it, or switch on a whole league.",
            false => "Switch one off to hide its matches for a while. It stays in this list.",
        };
        div()
            .id("following")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .px(px(EDGE))
            .py(px(22.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().medium(24.).font_weight(FontWeight::BOLD).child("Following"))
            .child(div().body(14.).text_color(night::muted()).child(text))
            .children(rows)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn league(id: &str, sport: &str, name: &str) -> League {
        let mut league = League::default();
        (league.id, league.sport, league.name) = (id.into(), sport.into(), name.into());
        league
    }

    #[test]
    fn followed_leagues_come_first_then_the_known_ones() {
        let mut all =
            [league("x", "soccer", "Alpha Cup"), league("y", "cricket", "Zeta Cup"), league("s:34~l:35", "a", "AFL")];
        sort(&mut all, &HashMap::from([("y".to_owned(), false)]));
        assert_eq!(all.each_ref().map(|l| l.name.as_str()), ["Zeta Cup", "AFL", "Alpha Cup"]);
        assert_eq!(lines(&all, &[], "football"), [Line::League(2)]);
        assert_eq!(lines(&all, &[], "").len(), 3);
    }

    #[test]
    fn a_team_is_found_the_way_people_write_it() {
        let leagues = [
            league("s:34~l:35", "australian-football", "AFL"),
            league("s:600~l:700", "soccer", "English Premier League"),
        ];
        let team = |name: &str, nickname: &str, league: &str| {
            let team = Team { id: name.into(), name: name.into(), nicknames: vec![nickname.into()], ..Team::default() };
            (team, vec![league.to_owned()])
        };
        let teams = vec![
            team("Collingwood", "Magpies", "s:34~l:35"),
            team("Liverpool", "Reds", "s:600~l:700"),
            team("Atlético Madrid", "Atleti", "s:600~l:700"),
        ];
        let everyone = everyone(&leagues, teams);
        assert_eq!(lines(&leagues, &everyone, "collingwood magpies"), [Line::Team(0)]);
        assert_eq!(lines(&leagues, &everyone, "Liverpool FC"), [Line::Team(1)]);
        assert_eq!(lines(&leagues, &everyone, "atletico"), [Line::Team(2)]);
        assert_eq!(lines(&leagues, &everyone, "afl"), [Line::League(0), Line::Team(0)]);
        assert_eq!(lines(&leagues, &everyone, "arsenal"), []);
    }
}
