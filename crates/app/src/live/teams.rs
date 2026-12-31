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
use ui::input::Changed;
use ui::theme::Type;
use ui::{TextField, icon, night};

use super::fixtures::{badge, crest};
use super::games::{known, sport_name};
use super::look::{action, press, search};
use super::{EDGE, GAP, Live, MENU, sentence};

const SIDE: f32 = 340.;
const TILE: f32 = 132.;
const TILE_H: f32 = 118.;

pub struct Teams {
    leagues: Vec<League>,
    followed: Followed,
    /// By league or team: whether it is switched on.
    on: HashMap<String, bool>,
    /// The leagues that fit what was typed.
    shown: Vec<usize>,
    /// Without one, everything that is followed.
    league: Option<League>,
    teams: Vec<Team>,
    asking: bool,
    trouble: Option<SharedString>,
    filter: Entity<TextField>,
    scroll: UniformListScrollHandle,
    _typed: Subscription,
}

struct Read {
    leagues: Vec<League>,
    followed: Followed,
}

fn read(store: &Matches) -> feeds::Result<Read> {
    Ok(Read { leagues: store.leagues()?, followed: store.followed()? })
}

/// Followed, then well known, then by sport and name.
fn sort(leagues: &mut [League], followed: &HashMap<String, bool>) {
    leagues.sort_by_cached_key(|l| (!followed.contains_key(&l.id), known(&l.id), sport_name(&l.sport), l.name.clone()));
}

fn fits(league: &League, query: &str) -> bool {
    let has = |text: &str| text.to_lowercase().contains(query);
    query.is_empty() || has(&league.name) || league.names.iter().any(|n| has(n)) || has(sport_name(&league.sport))
}

fn picture(league: &League) -> Option<Art> {
    league.logo_dark.clone().or_else(|| league.logo.clone()).map(Art::Web)
}

/// Something that is on or off.
fn switch(on: bool) -> Div {
    let knob = div().size(px(18.)).rounded_full().bg(if on { night::ink() } else { night::faint() });
    div()
        .w(px(40.))
        .h(px(24.))
        .p(px(3.))
        .flex_none()
        .flex()
        .rounded_full()
        .bg(if on { night::blue() } else { night::control() })
        .when(on, |d| d.justify_end())
        .child(knob)
}

fn toggle(id: impl Into<gpui::ElementId>, name: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    press(id, name).role(gpui::accesskit::Role::Switch).aria_toggled(on.into()).rounded_full().child(switch(on))
}

impl Teams {
    fn arrange(&mut self, cx: &gpui::App) {
        sort(&mut self.leagues, &self.on);
        let query = self.filter.read(cx).text().trim().to_lowercase();
        self.shown = (0..self.leagues.len()).filter(|k| fits(&self.leagues[*k], &query)).collect();
    }
}

impl Live {
    pub(super) fn open_teams(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let filter = cx.new(|cx| TextField::new("Find a league", cx));
        let typed = cx.subscribe(&filter, |this: &mut Self, _, _: &Changed, cx| {
            if let Some(teams) = &mut this.sport.teams {
                teams.arrange(cx);
                teams.scroll.scroll_to_item_strict(0, gpui::ScrollStrategy::Top);
            }
            cx.notify();
        });
        self.sport.teams = Some(Teams {
            leagues: Vec::new(),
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
        let work = self.run(async move { refresh_leagues(&feeds::fetch::client()?, &file, Timestamp::now()).await });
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
                        (teams.leagues, teams.followed) = (read.leagues, read.followed);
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
        let note = note.or_else(|| teams.asking.then(|| ("Getting the leagues…".into(), night::muted())));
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
        let league = teams.leagues.get(*teams.shown.get(at)?)?;
        let here = teams.league.as_ref().is_some_and(|l| l.id == league.id);
        let on = teams.on.get(&league.id) == Some(&true);
        let (picked, what) = (league.clone(), Favourite::League(league.id.clone()));
        let name = SharedString::from(league.name.clone());
        let row = row(("league", at).into(), name.clone(), here)
            .child(crest(picture(league).as_ref(), &league.name, 32., window, cx))
            .child(words(name.clone(), sport_name(&league.sport).into()))
            .child(toggle(("league-on", at), format!("Follow {name}"), on).on_click(cx.listener(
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
                .child(div().absolute().top(px(9.)).right(px(9.)).child(match on {
                    true => icon("star", 18., night::warning()),
                    false => icon("star-line", 18., night::faint()),
                }))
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
                        toggle(gpui::ElementId::Name(format!("on-{id}").into()), format!("Show {name}"), on).on_click(
                            cx.listener(move |this, _, _, cx| this.follow(vec![what.clone()], Some(!on), cx)),
                        ),
                    );
                rows.push(row.into_any_element());
            }
        }
        let empty = rows.is_empty();
        let text = match empty {
            true => "Choose a league on the left, then star your teams or switch on the whole league.",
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
        assert!(fits(&all[2], "football"));
        assert!(!fits(&all[0], "football"));
    }
}
