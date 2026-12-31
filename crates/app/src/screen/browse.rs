//! The front page of the films and of the series: a few lines, then names whose posters gather when one is pointed at.
//! Behind it, the wall of all of them.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, IntoElement, Window, canvas, div, px};
use library::model::{Kind, Only, Sort};
use library::{Library, Title};
use ui::anim::{Entrance, use_spring};
use ui::spring::Tune;
use ui::theme::{Type, mix, theme};
use ui::{Button, Look, Segments, art, controls};

use super::Screen;
use super::shelves::{All, Line, Size};
use crate::data;
use crate::i18n::{count, tr};
use crate::layout::{GROUP_HEAD, LEFT, OPEN_TOP, RIGHT};
use crate::state::Page;

/// What stays above the page when it scrolls.
const HEAD: f32 = 78.;
const FIRST: f32 = 14.;
const BETWEEN: f32 = 40.;
const POSTER: f32 = 144.;
const SCENE: f32 = 313.;
/// Titles of a line.
const LONG: usize = 24;
/// Names of a block, in two columns: how many, height of one, share of the page.
const NAMES: usize = 12;
const NAME_H: f32 = 50.;
const NAMES_W: f32 = 0.58;
/// Posters that gather next to the names: how many, width, distance between two.
const GATHERED: usize = 4;
const GATHERED_W: f32 = 168.;
const GATHERED_STEP: f32 = 98.;

/// What the front page of one kind shows. Counted once, when the library is read.
#[derive(Default)]
pub(super) struct Front {
    count: usize,
    resume: Vec<usize>,
    recent: Vec<usize>,
    wanted: Vec<usize>,
    /// The best rated that were never seen.
    best: Vec<usize>,
    genres: Vec<(String, Vec<usize>)>,
    makers: Vec<(String, Vec<usize>)>,
}

impl Front {
    fn new(library: &Library, kind: Kind) -> Self {
        let of_kind = |k: &usize| library.titles[*k].kind == kind;
        let pick = |test: &dyn Fn(&Title) -> bool| {
            let all = library.titles.iter().enumerate().filter(|(_, t)| t.kind == kind && test(t));
            all.map(|(k, _)| k).collect::<Vec<_>>()
        };
        let unseen = |t: &Title| !t.seen && t.progress == 0.;
        let mut best = pick(&|t| unseen(t) && t.rating > 0.);
        best.sort_by(|&a, &b| library.titles[b].rating.total_cmp(&library.titles[a].rating));
        best.truncate(LONG);
        let mut makers = library.makers(kind);
        makers.retain(|(_, titles)| titles.len() > 1);
        let short = |mut titles: Vec<usize>| {
            titles.truncate(LONG);
            titles
        };
        Self {
            count: pick(&|_| true).len(),
            resume: library.resume.iter().copied().filter(of_kind).take(LONG).collect(),
            recent: short(pick(&|_| true)),
            wanted: short(pick(&|t| t.wanted)),
            best,
            genres: library.genres(kind),
            makers,
        }
    }
}

#[derive(Default)]
pub(super) struct Browse {
    films: Front,
    series: Front,
    /// Height of the page, known once it is laid out.
    height: Rc<Cell<f32>>,
    /// The name pointed at last in each block, and since when.
    pointed: HashMap<&'static str, (usize, Option<Entrance>)>,
    /// Name and size of the groups of the wall.
    groups: Vec<(String, usize)>,
}

impl Browse {
    pub(super) fn read(&mut self, library: &Library) {
        self.films = Front::new(library, Kind::Film);
        self.series = Front::new(library, Kind::Series);
    }

    pub(super) fn entering(&self) -> bool {
        self.pointed.values().any(|(_, since)| since.is_some_and(|e| !e.done(700)))
    }
}

impl Screen {
    fn front(&self, page: Page) -> &Front {
        if page == Page::Series { &self.browse.series } else { &self.browse.films }
    }

    /// The titles whose picture suits the page: what is chosen on the wall, what is new on the front page.
    pub(super) fn front_picture(&self) -> &[usize] {
        match self.state.only.as_ref().is_some_and(|only| only.genre.is_some() || only.maker.is_some()) {
            true => &self.state.list,
            false => &self.front(self.state.page).recent,
        }
    }

    /// Cuts the wall in groups that say where one is.
    pub(super) fn refresh_groups(&mut self) {
        self.browse.groups.clear();
        self.state.groups.clear();
        if !self.state.walled() {
            return;
        }
        let groups = data::groups(&self.library, &self.state.list, self.state.sort);
        let mut start = 0;
        for (_, count) in &groups {
            self.state.groups.push(start);
            start += count;
        }
        self.browse.groups = groups;
    }

    pub(super) fn open_wall(&mut self, only: Only, window: &mut Window, cx: &mut Context<Self>) {
        if self.dragged() {
            return;
        }
        // The films of a director are few and best seen in time.
        self.state.sort = if only.maker.is_some() { Sort::Year } else { Sort::Recent };
        self.state.only = Some(only);
        (self.state.sy, self.state.hot) = (0., None);
        window.focus(&self.focus, cx);
        self.changed(cx);
    }

    /// Back to the front page from the wall. False when it was there already.
    pub(super) fn leave_wall(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.state.walled() {
            return false;
        }
        self.state.only = None;
        (self.state.sy, self.state.hot) = (0., None);
        self.clear_filter(window, cx);
        self.page_in = Entrance::now();
        self.changed(cx);
        true
    }

    pub(super) fn browse_max(&self) -> f32 {
        let f = self.motion.frame;
        (HEAD + FIRST + self.browse.height.get() + BETWEEN - (f.h - OPEN_TOP)).max(0.)
    }

    pub(super) fn browse_page(&self, opacity: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.state.walled() {
            return self.group_names(opacity, cx);
        }
        let front = self.front(self.shown);
        let films = self.shown != Page::Series;
        let line = |id, name: &str, titles, size, all| Line {
            id,
            name: name.to_owned(),
            titles,
            size,
            all: Option::map(all, All::Wall),
        };
        let everything = Only::default();
        let mut blocks: Vec<AnyElement> = Vec::new();
        for (line, least) in [
            (line("go-on", tr("Reprendre", "Continue"), &front.resume, Size::Scene(SCENE), None), 1),
            (
                line(
                    "new",
                    tr("Ajoutés récemment", "Recently added"),
                    &front.recent,
                    Size::Poster(POSTER),
                    Some(everything.clone()),
                ),
                1,
            ),
        ] {
            if line.titles.len() >= least {
                blocks.push(self.line(line, window, cx));
            }
        }
        if front.genres.len() > 2 {
            blocks.push(self.names("genres", tr("Genres", "Genres"), &front.genres, window, cx));
        }
        let wanted = Only { wanted: true, ..Default::default() };
        let unseen = Only { unseen: true, ..Default::default() };
        for line in [
            line("wanted", tr("À voir", "Watchlist"), &front.wanted, Size::Poster(POSTER), Some(wanted)),
            line(
                "best",
                tr("Les mieux notés, jamais vus", "Best rated, never seen"),
                &front.best,
                Size::Poster(POSTER),
                Some(unseen),
            ),
        ] {
            if !line.titles.is_empty() {
                blocks.push(self.line(line, window, cx));
            }
        }
        if front.makers.len() > 2 {
            let name = if films { tr("Réalisateurs", "Directors") } else { tr("Créateurs", "Creators") };
            blocks.push(self.names("makers", name, &front.makers, window, cx));
        }
        let reduced = cx.reduce_motion();
        let blocks = blocks.into_iter().enumerate().map(|(i, block)| {
            let e = if reduced { 1. } else { self.page_in.at(i + 1, 40, 620) };
            div().relative().top(px(26. * (1. - e))).opacity(e).child(block)
        });
        let height = self.browse.height.clone();
        let content = div()
            .absolute()
            .left_0()
            .top(px(FIRST - self.motion.scroll()))
            .w(px(self.motion.frame.content()))
            .flex()
            .flex_col()
            .gap(px(BETWEEN))
            .child(
                canvas(move |bounds, _, _| height.set(bounds.size.height.into()), |_, (), _, _| ())
                    .absolute()
                    .size_full(),
            )
            .children(blocks.collect::<Vec<_>>());
        // Pictures run under the right edge of the window, and grow a little over the left one of the page.
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(HEAD))
            .h(px((self.motion.frame.h - OPEN_TOP - HEAD).max(0.)))
            .overflow_hidden()
            .opacity(opacity)
            .child(div().absolute().left(px(LEFT)).top_0().child(content))
            .child(ui::veil(self.motion.scroll(), cx))
            .into_any_element()
    }

    /// Names in large letters, and the posters of the one pointed at.
    fn names(
        &self,
        id: &'static str,
        heading: &str,
        names: &[(String, Vec<usize>)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx);
        let shown = names.len().min(NAMES);
        let (chosen, since) = self.browse.pointed.get(id).copied().unwrap_or((0, None));
        let chosen = chosen.min(shown - 1);
        let lines = shown.div_ceil(2);
        let width = self.motion.frame.content();
        let column = width * NAMES_W / 2.;
        let only = move |name: &str| match id {
            "genres" => Only { genre: Some(name.to_owned()), ..Default::default() },
            _ => Only { maker: Some(name.to_owned()), ..Default::default() },
        };
        let list =
            names.iter().take(shown).enumerate().map(|(k, (name, titles))| {
                let on = use_spring((id, k), if k == chosen { 1. } else { 0. }, Tune::NAV, window, cx).clamp(0., 1.);
                let wall = only(name);
                let chosen = wall.clone();
                let label = if id == "genres" { data::genre(name).to_owned() } else { name.clone() };
                div()
                    .id((id, k + NAMES))
                    .debug_selector(|| format!("{id}-{k}"))
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(label.clone())
                    .absolute()
                    .left(px((k / lines) as f32 * column))
                    .top(px((k % lines) as f32 * NAME_H))
                    .w(px(column - 16.))
                    .h(px(NAME_H))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .child(
                        div()
                            .min_w_0()
                            .heading(29., "Geist T25")
                            .line_height(px(NAME_H))
                            .truncate()
                            .text_color(mix(t.muted, t.fg, on))
                            .child(label),
                    )
                    .child(div().flex_none().mt(px(8.)).body(13.5).text_color(t.muted).child(titles.len().to_string()))
                    .child(self.spot((id, k), 0., None, cx, move |this, window, cx| {
                        this.open_wall(chosen.clone(), window, cx)
                    }))
                    .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                        if *on && this.drag.is_none() {
                            this.point_at_name(id, k);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_wall(wall.clone(), window, cx)))
            });
        let list: Vec<_> = list.collect();
        let reduced = cx.reduce_motion();
        let height = (lines as f32 * NAME_H).max(GATHERED_W * 1.5);
        let room = width * (1. - NAMES_W);
        let fit = (((room - GATHERED_W) / GATHERED_STEP) as usize + 1).clamp(1, GATHERED);
        let (name, titles) = &names[chosen];
        // The first is on top, the others look out from behind it.
        let posters = titles.iter().take(fit).enumerate().rev().filter_map(|(k, &title)| {
            let art = self.library.titles.get(title)?.poster.as_ref()?;
            let (w, h) = super::posters::DECODED;
            let image = art::get(art, w, h, window, cx);
            let e = since.filter(|_| !reduced).map_or(1., |since| since.at(k, 45, 460));
            let small = 1. - 0.07 * k as f32;
            let (w, h) = (GATHERED_W * small, GATHERED_W * 1.5 * small);
            let left = k as f32 * GATHERED_STEP + 46. * (1. - e);
            let at = div().absolute().left(px(left)).top(px((GATHERED_W * 1.5 - h) / 2.)).w(px(w)).h(px(h)).opacity(e);
            Some(at.rounded(px(12.)).shadow(poster_shadow()).child(art::cover(image, 12., &t)))
        });
        let posters: Vec<_> = posters.collect();
        let wall = only(name);
        let gathered = div()
            .id((id, usize::MAX))
            .absolute()
            .left(px(width * NAMES_W))
            .top(px((height - GATHERED_W * 1.5) / 2.))
            .w(px(room))
            .h(px(GATHERED_W * 1.5))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.open_wall(wall.clone(), window, cx)))
            .children(posters);
        div()
            .child(div().h(px(46.)).section().text_color(t.fg).child(heading.to_owned()))
            .child(div().relative().h(px(height)).children(list).child(gathered))
            .into_any_element()
    }

    /// The posters of a name gather.
    pub(super) fn point_at_name(&mut self, id: &'static str, k: usize) {
        if self.browse.pointed.get(id).is_none_or(|p| p.0 != k) {
            self.browse.pointed.insert(id, (k, Some(Entrance::now())));
        }
    }

    /// The names of the groups of the wall, over their first line.
    fn group_names(&self, opacity: f32, cx: &Context<Self>) -> AnyElement {
        let t = theme(cx);
        let scroll = self.motion.scroll();
        let seen = -GROUP_HEAD..self.motion.frame.h;
        let names = self.browse.groups.iter().zip(self.motion.wall.heads()).filter_map(|((name, count), top)| {
            let top = top - scroll - HEAD;
            seen.contains(&top).then(|| {
                let name = div().section().text_color(t.fg).child(name.clone());
                let count = div().body(13.5).text_color(t.muted).child(count.to_string());
                div().absolute().left(px(LEFT)).top(px(top)).flex().items_center().gap(px(9.)).child(name).child(count)
            })
        });
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(HEAD))
            .h(px((self.motion.frame.h - OPEN_TOP - HEAD).max(0.)))
            .overflow_hidden()
            .opacity(opacity)
            .children(names.collect::<Vec<_>>())
            .into_any_element()
    }

    /// Over both: the name, the field that narrows, and how a wall is arranged.
    pub(super) fn browse_head(&self, opacity: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme(cx);
        let (state, films) = (&self.state, self.shown != Page::Series);
        let walled = state.walled();
        let all = if films { tr("Tous les films", "All movies") } else { tr("Toutes les séries", "All series") };
        let only = state.only.clone().unwrap_or_default();
        let name = match (&only.genre, &only.maker) {
            _ if walled && state.list.is_empty() && !state.query.is_empty() => {
                format!("{} « {} »", tr("Aucun résultat pour", "Nothing for"), state.query)
            }
            (Some(genre), _) => data::genre(genre).to_owned(),
            (_, Some(maker)) => maker.clone(),
            _ if only.wanted => tr("À voir", "Watchlist").to_owned(),
            _ if walled => all.to_owned(),
            _ if films => tr("Films", "Movies").to_owned(),
            _ => tr("Séries", "Series").to_owned(),
        };
        let number = if walled { state.list.len() } else { self.front(self.shown).count };
        let number = count(
            number,
            if films { ("film", "movie") } else { ("série", "series") },
            if films { ("films", "movies") } else { ("séries", "series") },
        );
        let field = div()
            .flex_none()
            .w(px(260.))
            .h(px(38.))
            .px(px(14.))
            .rounded(px(11.))
            .bg(t.raised)
            .border_1()
            .border_color(t.line)
            .body(14.)
            .text_color(t.fg)
            .child(self.filter.clone());
        let screen = cx.entity().downgrade();
        let sorts = [tr("Récents", "Recent"), tr("A à Z", "A to Z"), tr("Année", "Year"), tr("Note", "Rating")];
        div()
            .absolute()
            .left(px(LEFT))
            .right(px(RIGHT))
            .top(px(26.))
            .h(px(40.))
            .opacity(opacity)
            .flex()
            .items_center()
            .gap(px(12.))
            .when(walled, |d| {
                d.child(Button::new("front", Look::Tile).small().icon("left").name(tr("Retour", "Back")).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.leave_wall(window, cx);
                    }),
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(12.))
                    .child(div().min_w_0().page().truncate().text_color(t.fg).child(name))
                    .child(
                        div().flex_none().body(14.5).font_weight(FontWeight::NORMAL).text_color(t.muted).child(number),
                    ),
            )
            .child(field)
            .when(!walled, |d| {
                let kind = if films { library::Kind::Film } else { library::Kind::Series };
                d.child(
                    Button::new("random", Look::Tile)
                        .small()
                        .icon("shuffle")
                        .name(tr("Au hasard", "Pick one at random"))
                        .on_click(cx.listener(move |this, _, window, cx| this.open_random(kind, window, cx))),
                )
            })
            .when(walled, |d| {
                let unseen = only.unseen;
                d.child(
                    Button::new("unseen", Look::Tile)
                        .small()
                        .label(tr("Pas encore vus", "Not seen yet"))
                        .on(unseen)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.only.get_or_insert_default().unseen = !unseen;
                            this.state.sy = 0.;
                            this.changed(cx);
                        })),
                )
                .child(Segments::new("sort", sorts, state.sort as usize, move |i, _, cx| {
                    let sort = [Sort::Recent, Sort::Name, Sort::Year, Sort::Rating][i.min(3)];
                    _ = screen.update(cx, |this, cx| this.sort(sort, cx));
                }))
            })
            .when(!walled, |d| {
                d.child(
                    controls::Button::new("all", Look::Tile)
                        .label(all)
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| this.open_wall(Only::default(), window, cx))),
                )
            })
    }
}

fn poster_shadow() -> Vec<gpui::BoxShadow> {
    vec![gpui::BoxShadow {
        color: gpui::black().opacity(0.35),
        offset: gpui::point(px(0.), px(6.)),
        blur_radius: px(18.),
        spread_radius: px(0.),
        inset: false,
    }]
}
