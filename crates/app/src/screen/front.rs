//! Home, movies and shows in the new design. They scroll by themselves and take nothing from the drawer, which the
//! other pages still open in.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Entity, FontWeight, MouseButton, MouseDownEvent, Pixels, ScrollHandle, ScrollStrategy,
    SharedString, UniformListScrollHandle, Window, canvas, div, linear_color_stop, linear_gradient, point, px, rgba,
    uniform_list,
};
use library::Art;
use library::db::Mark;
use library::model::{Only, Sort};
use ui::anim::{use_opening, use_spring_from};
use ui::spring::Tune;
use ui::theme::{Type, theme};
use ui::{art, icon, night, night::film};

use super::Screen;
use super::posters::DECODED;
use crate::data;
use crate::i18n::{count, tr};
use crate::live::airing::{Airing, Asked};
use crate::live::look::{Last, line, press};
use crate::menu::{self, Server, To, menu};
use crate::state::{Page, View};

pub(super) const EDGE: f32 = 36.;
/// Height of what is above the pages.
pub(super) const HEAD: f32 = 64.;
const HERO: f32 = 420.;
/// What is on, next to the first picture. Under it when the window is narrower than this.
const AIRING: f32 = 356.;
const BESIDE: f32 = 1080.;
/// Narrower than this, the menu has no words.
pub(super) const WORDS: f32 = 1040.;

/// Scenes of what is under way: their least width, height, and how many lines.
pub(super) const SCENE: (f32, f32) = (230., 150.);
pub(super) const SCENE_GAP: f32 = 14.;
const SCENE_LINES: usize = 2;
/// Posters of a line of the home page.
const SMALL: (f32, f32) = (149., 211.);
const SMALL_GAP: f32 = 16.;
/// Posters of a page, the least room between two, and the height of a line of them.
pub(super) const LARGE: (f32, f32) = (164., 232.);
pub(super) const LARGE_GAP: f32 = 24.;
pub(super) const LARGE_LINE: f32 = 304.;

/// The posters of the pages of the movies and of the shows, for the arrows.
pub(super) const WALL: &str = "wall";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Genre,
    Years,
    Order,
}

#[derive(Default)]
pub(super) struct Front {
    pub home: ScrollHandle,
    /// All the collections.
    pub shelves: ScrollHandle,
    /// The titles of somebody.
    pub person: ScrollHandle,
    wall: UniformListScrollHandle,
    /// Posters in a line of the wall.
    columns: usize,
    /// Where the buttons that open a list end.
    edges: [Rc<Cell<Pixels>>; 3],
    /// The list that is open over the wall.
    choice: Option<Choice>,
    pub airing: Option<Entity<Airing>>,
}

const SORTS: [(Sort, &str, &str); 4] = [
    (Sort::Recent, "Ajoutés récemment", "Newest first"),
    (Sort::Name, "De A à Z", "A to Z"),
    (Sort::Year, "Par année", "By year"),
    (Sort::Rating, "Mieux notés", "Best rated"),
];

/// The first year of the ten that `year` is in.
fn decade(year: u32) -> u32 {
    year / 10 * 10
}

fn decade_name(from: u32) -> String {
    if crate::i18n::french() { format!("Années {from}") } else { format!("{from}s") }
}

impl Screen {
    /// Whether the window shows one of these pages.
    pub(super) fn fronted(&self) -> bool {
        let view = match self.state.view {
            View::Find => self.found_from(),
            view => view,
        };
        view == View::Home && (self.playing.is_none() || self.state.mini) && self.under.is_none()
    }

    pub(super) fn make_airing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((handle, file)) = self.backend.as_ref().and_then(|b| Some((b.handle()?, b.channels_file()))) else {
            return;
        };
        let airing = cx.new(|cx| Airing::new(handle, file, cx));
        self._subscriptions.push(cx.subscribe_in(&airing, window, |this, _, asked, window, cx| {
            this.open_live(window, cx);
            if let (Asked::Watch(source, name), Some(live)) = (asked, this.live.clone()) {
                live.update(cx, |live, cx| live.play(*source, name.clone(), window, cx));
            }
        }));
        self.front.airing = Some(airing);
    }

    /// Goes where the main menu says.
    pub(super) fn go_to(&mut self, to: To, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.view == View::Find {
            self.close_find(window, cx);
        }
        match to {
            To::Live => self.open_live(window, cx),
            To::Sport => {
                self.open_live(window, cx);
                if let Some(live) = self.live.clone().filter(|_| self.live_on) {
                    live.update(cx, |live, cx| live.open_sport(window, cx));
                }
            }
            To::Page(page) if page.is_dated() => self.open_dated(page, window, cx),
            To::Page(page) => self.go(page, window, cx),
        }
    }

    /// Whether the page is a wall of posters.
    fn walled(&self) -> bool {
        self.state.page.is_wall() || self.state.page == Page::Collections && self.state.collection.is_some()
    }

    /// Back to the top, on another page.
    pub(super) fn front_top(&mut self) {
        self.front.choice = None;
        self.front.home.set_offset(point(px(0.), px(0.)));
        self.front.wall.scroll_to_item_strict(0, ScrollStrategy::Top);
        self.spots.leave();
    }

    pub(super) fn open_wall(&mut self, only: Only, window: &mut Window, cx: &mut Context<Self>) {
        // The films of a director are few and best seen in time.
        self.state.sort = if only.maker.is_some() { Sort::Year } else { Sort::Recent };
        window.focus(&self.focus, cx);
        self.narrow(only, cx);
    }

    fn narrow(&mut self, only: Only, cx: &mut Context<Self>) {
        self.state.only = Some(only).filter(|only| *only != Only::default());
        self.front_top();
        self.changed(cx);
    }

    fn chosen(&self) -> Only {
        self.state.only.clone().unwrap_or_default()
    }

    /// The title of the large picture: the last one that came in, or what is under way.
    pub(super) fn hero(&self) -> Option<usize> {
        let film = |k: &&usize| self.library.titles.get(**k).filter(|t| t.backdrop.is_some());
        let new = |k: &&usize| film(k).is_some_and(|t| !t.seen && !t.overview.is_empty());
        let home = &self.home;
        let any = || home.resume.iter().chain(&home.recent).find(|k| film(k).is_some());
        home.recent.iter().find(new).or_else(any).copied()
    }

    // ---- keyboard ------------------------------------------------------------------------

    /// Returns whether the key means something.
    pub(super) fn front_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let wall = self.walled();
        match key {
            "escape" if self.front.choice.take().is_some() => {}
            "escape" if self.spots.leave() => {}
            "escape" if self.state.collection.is_some() => self.leave_collection(cx),
            "escape" if self.state.only.is_some() => self.narrow(Only::default(), cx),
            "escape" => self.close(window, cx),
            "/" => self.open_find("", window, cx),
            "menu" => self.quick_from_keys(window, cx),
            "right" | "left" if self.state.page == Page::Settings => self.next_section(key == "right", window, cx),
            "down" | "up" if self.state.page == Page::Settings => self.scroll_settings(key == "down"),
            "pageup" | "pagedown" if self.state.page == Page::Calendar => {
                self.turn_weeks(if key == "pagedown" { 1 } else { -1 }, cx);
            }
            "right" | "left" | "down" | "up" | "enter" if !wall => self.walk_home(key, window, cx),
            "right" | "left" | "down" | "up" | "enter" | "pageup" | "pagedown" | "home" | "end" if wall => {
                self.walk_wall(key, window, cx);
            }
            "pageup" | "pagedown" | "home" | "end" => self.page_by(key),
            _ => return false,
        }
        cx.notify();
        true
    }

    /// What scrolls by itself on the page that shows.
    pub(super) fn scroller(&self) -> &ScrollHandle {
        match self.state.page {
            _ if self.titled() => &self.page.scroll,
            Page::Settings => &self.settings_page.scroll,
            Page::Collections => &self.front.shelves,
            Page::Requests => &self.asks.scroll,
            Page::ThisPc => &self.local.scroll,
            Page::Person => &self.front.person,
            page if page.is_dated() => &self.days(page).scroll,
            _ => &self.front.home,
        }
    }

    pub(super) fn page_by(&self, key: &str) {
        let handle = self.scroller();
        let (at, max) = (-f32::from(handle.offset().y), f32::from(handle.max_offset().y));
        let page = f32::from(handle.bounds().size.height) * 0.85;
        let to = match key {
            "pageup" => at - page,
            "pagedown" => at + page,
            "home" => 0.,
            _ => max,
        };
        handle.set_offset(point(px(0.), px(-to.clamp(0., max))));
    }

    fn walk_wall(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.spots.at().filter(|id| id.0 == WALL).map(|id| id.1);
        let at = at.and_then(|title| self.state.list.iter().position(|&t| t == title));
        let columns = self.front.columns.max(1);
        let to = match (key, at) {
            ("enter", Some(k)) => return self.open_title(self.state.list[k], window, cx),
            ("enter", None) => return,
            ("end", _) => usize::MAX,
            (_, None) | ("home", _) => 0,
            ("right", Some(k)) => k + 1,
            ("left", Some(k)) => k.saturating_sub(1),
            ("down", Some(k)) => k + columns,
            ("pagedown", Some(k)) => k + 2 * columns,
            ("pageup", Some(k)) => k.checked_sub(2 * columns).unwrap_or(k % columns),
            (_, Some(k)) => k.checked_sub(columns).unwrap_or(k),
        };
        let to = to.min(self.state.list.len().saturating_sub(1));
        let Some(&title) = self.state.list.get(to) else { return };
        self.stand_on(Some((WALL, title)));
        self.front.wall.scroll_to_item(to / columns, ScrollStrategy::Top);
    }

    // ---- drawing -------------------------------------------------------------------------

    pub(super) fn front_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let here = To::Page(self.state.page);
        let words = self.motion.frame.w >= WORDS;
        let connected = self.client().is_some();
        let server = match self.offline {
            true => Some(Server { text: tr("Silo ne répond pas", "Silo does not answer"), color: night::warning() }),
            false => connected.then(|| Server { text: tr("Silo connecté", "Silo connected"), color: night::good() }),
        };
        let screen = cx.entity().downgrade();
        let menu = menu(
            here,
            words,
            server,
            move |to, window, cx| {
                _ = screen.update(cx, |this, cx| this.go_to(to, window, cx));
            },
            cx,
        );
        let room = self.motion.frame.w - if words { menu::WIDE } else { menu::NARROW } - 2. * EDGE;
        // The page of a title is made of its picture, and its logo is often white: it stays on the dark side.
        let dark = self.titled().then(|| night::on_side(false));
        let main = match self.state.page {
            _ if self.titled() => self.title_page(room, window, cx),
            _ if self.walled() => self.wall_page(room, window, cx),
            Page::Collections => self.collections_front(room, window, cx),
            Page::Requests => self.requests_front(room, window, cx),
            Page::ThisPc => self.pc_front(room, window, cx),
            Page::Person => self.person_front(room, window, cx),
            Page::Settings => self.settings(room, window, cx),
            Page::Calendar => self.calendar_page(room, window, cx),
            Page::History => {
                self.follow_history(cx);
                self.history_page(room, window, cx)
            }
            _ => self.home_front(room, window, cx),
        };
        let column = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(night::bg())
            .text_color(night::ink())
            .child(self.front_head(cx))
            .child(main);
        drop(dark);
        div().absolute().inset_0().flex().child(menu).child(column).child(Last).into_any_element()
    }

    fn front_head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let hint = div()
            .size(px(22.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .bg(night::raised())
            .text_color(night::muted())
            .medium(12.5)
            .child("/");
        let text = tr("Chercher un film, une série, une personne", "Search movies, shows and people");
        div().flex_none().h(px(HEAD)).px(px(EDGE)).flex().items_center().justify_center().child(
            press("search", text)
                .w(px(440.))
                .flex_shrink(1.)
                .h(px(42.))
                .pl(px(16.))
                .pr(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(21.))
                .bg(night::card())
                .hover(|s| s.bg(night::raised()))
                .body(14.5)
                .text_color(night::muted())
                .child(icon("search", 18., night::muted()))
                .child(div().flex_1().min_w_0().truncate().child(text))
                .child(hint)
                .on_click(cx.listener(|this, _, window, cx| this.open_find("", window, cx))),
        )
    }

    fn home_front(&self, room: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let beside = room >= BESIDE - 2. * EDGE;
        let hero = match self.hero() {
            Some(title) => self.hero_block(title, window, cx),
            None => self.nothing_yet(),
        };
        let airing = self.front.airing.clone().map(|airing| {
            let panel = div().flex_none().child(airing);
            if beside { panel.w(px(AIRING)).h_full() } else { panel.w_full().min_h(px(200.)) }
        });
        let top = div()
            .flex_none()
            .flex()
            .gap(px(16.))
            .when(beside, |d| d.h(px(HERO)))
            .when(!beside, |d| d.flex_col())
            .child(div().min_w_0().h(px(HERO)).when(beside, |d| d.flex_1()).child(hero))
            .children(airing);
        let mut page = div()
            .id("home")
            .track_scroll(&self.front.home)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(EDGE))
            .pt(px(8.))
            .pb(px(40.))
            .flex()
            .flex_col()
            .child(top);
        if !self.home.resume.is_empty() {
            let columns = (((room + SCENE_GAP) / (SCENE.0 + SCENE_GAP)) as usize).clamp(1, 6);
            let width = (room - (columns - 1) as f32 * SCENE_GAP) / columns as f32;
            let cards: Vec<_> = self.home.resume.iter().take(columns * SCENE_LINES).copied().collect();
            let cards: Vec<_> = cards.into_iter().map(|title| self.scene(title, width, window, cx)).collect();
            page = page
                .child(self.heading("resume-all", tr("Reprendre", "Continue watching"), To::Page(Page::History), cx))
                .child(div().flex_none().flex().flex_wrap().gap_x(px(SCENE_GAP)).gap_y(px(18.)).children(cards));
        }
        let fit = (((room + SMALL_GAP) / (SMALL.0 + SMALL_GAP)) as usize).max(1);
        for (group, all, name, to) in [
            ("movies", "movies-all", tr("Films ajoutés récemment", "Recently added movies"), Page::Films),
            ("shows", "shows-all", tr("Séries ajoutées récemment", "Recently added shows"), Page::Series),
            ("anime", "anime-all", tr("Animés ajoutés récemment", "Recently added anime"), Page::Anime),
        ] {
            let titles = (0..self.library.titles.len()).filter(|k| Some(self.library.section(*k)) == to.section());
            let titles: Vec<_> = titles.take(fit).collect();
            if titles.is_empty() {
                continue;
            }
            let posters: Vec<_> =
                titles.into_iter().map(|title| self.front_poster(group, title, SMALL, window, cx)).collect();
            page = page
                .child(self.heading(all, name, To::Page(to), cx))
                .child(div().flex_none().flex().gap(px(SMALL_GAP)).children(posters));
        }
        page.into_any_element()
    }

    fn heading(
        &self,
        id: &'static str,
        name: &'static str,
        to: To,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let all = tr("Tout voir", "See all");
        div()
            .flex_none()
            .pt(px(30.))
            .pb(px(14.))
            .flex()
            .items_center()
            .justify_between()
            .child(div().heading(20., "Geist T18").text_color(night::ink()).child(name))
            .child(
                press(id, format!("{all}: {name}"))
                    .rounded(px(6.))
                    .medium(14.)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(night::muted())
                    .hover(|s| s.text_color(night::ink()))
                    .child(all)
                    .on_click(cx.listener(move |this, _, window, cx| this.go_to(to, window, cx))),
            )
    }

    /// Before anything was read, and when there is nothing.
    fn nothing_yet(&self) -> AnyElement {
        let text = match self.whole {
            true => tr("Ta bibliothèque est vide", "Your library is empty"),
            false if self.offline => tr("Silo ne répond pas", "Silo does not answer"),
            false => tr("Lecture de ta bibliothèque…", "Reading your library…"),
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(22.))
            .bg(night::card())
            .body(16.)
            .text_color(night::muted())
            .child(text)
            .into_any_element()
    }

    fn hero_block(&self, title: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let film = &self.library.titles[title];
        let view = ui::frame::view(window);
        // Decoded at the size of the title page: it is there when that one opens.
        let image = film.backdrop.as_ref();
        let image = image.and_then(|a| art::get(a, view.width.into(), view.height.into(), window, cx));
        let dark = |a: f32| gpui::Rgba { a, ..rgba(0x090a0eff) };
        // A gradient has two stops here: two of them, one over the other, make the three of the design.
        let shade = div()
            .absolute()
            .inset_0()
            .rounded(px(22.))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(HERO * 0.34))
                    .rounded_b(px(22.))
                    .bg(linear_gradient(0., linear_color_stop(dark(0.94), 0.), linear_color_stop(dark(0.62), 1.))),
            )
            .child(div().absolute().left_0().right_0().bottom(px(HERO * 0.34)).h(px(HERO * 0.34)).bg(linear_gradient(
                0.,
                linear_color_stop(dark(0.62), 0.),
                linear_color_stop(dark(0.), 1.),
            )));
        let glass = gpui::Rgba { a: 0.92, ..film::control() };
        let button = |id: &'static str, name: &'static str| {
            press(id, name)
                .h(px(42.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .rounded(px(12.))
                .medium(14.5)
                .font_weight(FontWeight::SEMIBOLD)
        };
        let started = film.progress > 0. && self.settings.resume;
        let play = if started { tr("Reprendre", "Resume") } else { tr("Regarder", "Play") };
        let watch = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.open_title(title, window, cx);
            this.watch(window, cx);
        };
        let page =
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| this.open_title(title, window, cx);
        let mark = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
            if !this.offline {
                this.mark_title(title, Mark::Wanted, cx);
            }
        };
        let details = tr("Fiche", "Details");
        let wanted = match film.wanted {
            true => tr("Retirer de la liste à voir", "Remove from Watch later"),
            false => tr("Ajouter à la liste à voir", "Watch later"),
        };
        let actions = div()
            .flex()
            .gap(px(10.))
            .mt(px(8.))
            .when(self.playable(film), |d| {
                d.child(
                    button("hero-play", play)
                        .relative()
                        .px(px(18.))
                        .bg(film::ink())
                        .text_color(film::bg())
                        .hover(|s| s.bg(gpui::white()))
                        .child(icon("play", 18., film::bg()))
                        .child(play)
                        .child(self.spot(("hero", 0), 12., None, cx, watch))
                        .on_click(cx.listener(move |this, _, window, cx| watch(this, window, cx))),
                )
            })
            .child(
                button("hero-page", details)
                    .relative()
                    .px(px(18.))
                    .bg(glass)
                    .text_color(film::ink())
                    .hover(|s| s.bg(film::control()))
                    .child(icon("info", 18., film::ink()))
                    .child(details)
                    .child(self.spot(("hero", 1), 12., None, cx, page))
                    .on_click(cx.listener(move |this, _, window, cx| page(this, window, cx))),
            )
            .child(
                button("hero-wanted", wanted)
                    .relative()
                    .w(px(42.))
                    .bg(glass)
                    .hover(|s| s.bg(film::control()))
                    .child(icon(if film.wanted { "check" } else { "plus" }, 19., film::ink()))
                    .child(self.spot(("hero", 2), 12., None, cx, mark))
                    .on_click(cx.listener(move |this, _, window, cx| mark(this, window, cx))),
            );
        let year = if film.year > 0 { format!("{}. ", film.year) } else { String::new() };
        div()
            .id("hero")
            .size_full()
            .relative()
            .rounded(px(22.))
            .overflow_hidden()
            .on_mouse_down(MouseButton::Right, self.asks_menu(title, cx))
            .child(art::cover(image, 22., &ui::Theme::dark()))
            .child(shade)
            .child(
                div()
                    .absolute()
                    .left(px(30.))
                    .right(px(30.))
                    .bottom(px(26.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .heading(46., "Geist T40")
                            .line_height(px(50.))
                            .line_clamp(2)
                            .text_color(film::ink())
                            .child(film.title.clone()),
                    )
                    .child(
                        div()
                            .body(15.)
                            .max_w(px(470.))
                            .line_clamp(2)
                            .text_ellipsis()
                            .text_color(film::soft())
                            .child(format!("{year}{}", film.overview)),
                    )
                    .child(actions),
            )
            .into_any_element()
    }

    /// The menu of a title, under the pointer.
    fn asks_menu(
        &self,
        title: usize,
        cx: &Context<Self>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static + use<> {
        let screen = cx.entity().downgrade();
        move |event, window, cx| {
            cx.stop_propagation();
            _ = screen
                .update(cx, |this, cx| this.open_quick(title, ui::frame::inside(event.position, window), window, cx));
        }
    }

    /// A picture that opens its title.
    fn tile(
        &self,
        group: &'static str,
        title: usize,
        (w, h): (f32, f32),
        (picture, decoded): (Option<&Art>, (f32, f32)),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let film = &self.library.titles[title];
        let image = picture.and_then(|a| art::get(a, decoded.0, decoded.1, window, cx));
        // Without artwork the title says what it is.
        let name = image.is_none().then(|| {
            let name = div().absolute().inset_0().p(px(12.)).medium(14.).text_color(night::faint());
            name.child(film.title.clone())
        });
        let open = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            // A poster goes from here to its place on the page of its title.
            this.hop_to_page((group, title), cx);
            this.open_title(title, window, cx);
        };
        let sunk = self.sunk((group, title), w);
        press((group, title), film.title.clone())
            .w(px(w))
            .rounded(px(14.))
            .group("tile")
            // It sinks instead.
            .active(|s| s)
            .when(self.offline && !film.here, |d| d.opacity(0.35))
            .child(
                div()
                    .relative()
                    .m(px(sunk))
                    .w(px(w - 2. * sunk))
                    .h(px(h - 2. * sunk))
                    .when(self.hops_to((group, title)), |d| d.opacity(0.))
                    .child(art::cover(image, 14., &theme(cx)))
                    .children(name)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(14.))
                            .invisible()
                            .bg(rgba(0xffffff1a))
                            .group_hover("tile", |s| s.visible()),
                    )
                    .when(film.progress > 0., |d| {
                        let share = line(film.progress, 4., film::track(), film::ink());
                        d.child(div().absolute().left(px(10.)).right(px(10.)).bottom(px(10.)).child(share))
                    })
                    .child(self.spot((group, title), 14., None, cx, open)),
            )
            .on_mouse_down(MouseButton::Left, self.holds((group, title), cx))
            .on_mouse_down(MouseButton::Right, self.asks_menu(title, cx))
            .on_click(cx.listener(move |this, _, window, cx| open(this, window, cx)))
    }

    /// A picture under the button of the mouse sinks a little, until it is let go.
    pub(super) fn holds(
        &self,
        id: super::walk::Id,
        cx: &Context<Self>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static + use<> {
        let screen = cx.entity().downgrade();
        move |_, _, cx| {
            _ = screen.update(cx, |this, cx| {
                this.held = Some((id, true));
                cx.notify();
            });
        }
    }

    pub(super) fn let_go(&mut self, cx: &mut Context<Self>) {
        if let Some((_, down)) = self.held.as_mut().filter(|(_, down)| *down) {
            *down = false;
            cx.notify();
        }
    }

    pub(super) fn step_held(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, down)) = self.held else { return };
        self.sunk = use_spring_from(
            SharedString::from(format!("held-{}-{}", id.0, id.1)),
            0.,
            f32::from(down),
            Tune::PRESS,
            window,
            cx,
        )
        .clamp(0., 1.);
        if !down && self.sunk < 0.005 {
            self.held = None;
        }
    }

    /// How far the edges of a picture this wide are from their place.
    pub(super) fn sunk(&self, id: super::walk::Id, width: f32) -> f32 {
        const DEEP: f32 = 0.015;
        if self.held.is_some_and(|(held, _)| held == id) { width * DEEP * self.sunk } else { 0. }
    }

    fn scene(&self, title: usize, width: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let film = &self.library.titles[title];
        let picture = film.backdrop.as_ref().or(film.poster.as_ref());
        let size = (width, SCENE.1);
        self.tile("resume", title, size, (picture, (320., 180.)), window, cx)
            .child(caption(film.title.clone(), data::left(film)))
            .into_any_element()
    }

    pub(super) fn front_poster(
        &self,
        group: &'static str,
        title: usize,
        size: (f32, f32),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let film = &self.library.titles[title];
        let year = if film.year > 0 { film.year.to_string() } else { String::new() };
        self.tile(group, title, size, (film.poster.as_ref(), DECODED), window, cx)
            .child(caption(film.title.clone(), year))
            .into_any_element()
    }

    fn wall_page(&mut self, room: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let columns = (((room + LARGE_GAP) / (LARGE.0 + LARGE_GAP)) as usize).max(1);
        self.front.columns = columns;
        let gap = if columns > 1 { (room - columns as f32 * LARGE.0) / (columns - 1) as f32 } else { 0. };
        let found = self.state.list.len();
        let rows = uniform_list(
            "wall",
            found.div_ceil(columns),
            cx.processor(move |this: &mut Self, range: Range<usize>, window, cx| {
                let row = |row: usize| {
                    let all = this.state.list.iter().skip(row * columns).take(columns).copied();
                    let posters: Vec<_> = all.map(|title| this.front_poster(WALL, title, LARGE, window, cx)).collect();
                    // Room for the mark of the first line, which would be cut.
                    div().h(px(LARGE_LINE)).pt(px(8.)).px(px(EDGE)).flex().gap(px(gap)).children(posters)
                };
                range.map(row).collect::<Vec<_>>()
            }),
        );
        let empty = (found == 0).then(|| {
            let text = match self.state.only {
                Some(_) => tr("Rien ne correspond à ces choix.", "Nothing matches these filters."),
                None if self.whole => tr("Il n’y a rien ici.", "There is nothing here yet."),
                None => tr("Lecture de ta bibliothèque…", "Reading your library…"),
            };
            div().flex_none().px(px(EDGE)).pt(px(12.)).body(15.).text_color(night::muted()).child(text)
        });
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .flex()
            .flex_col()
            .child(match self.state.page {
                Page::Collections => self.collection_head(found, cx),
                _ => self.wall_head(found, cx).into_any_element(),
            })
            .children(empty)
            .child(rows.track_scroll(&self.front.wall).flex_1().min_h_0())
            .children(self.choices(window, cx))
            .into_any_element()
    }

    fn wall_head(&self, found: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let only = self.chosen();
        let name = match self.state.page {
            Page::Films => tr("Films", "Movies"),
            Page::Anime => tr("Animés", "Anime"),
            _ => tr("Séries", "Shows"),
        };
        let button = |id: &'static str, name: SharedString, on: bool| {
            press(id, name.clone())
                .h(px(42.))
                .px(px(16.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(12.))
                .bg(if on { night::control() } else { night::card() })
                .hover(|s| s.bg(night::raised()))
                .medium(14.)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(night::ink())
                .child(name)
        };
        let opens = |id: &'static str, name: SharedString, on: bool, choice: Choice, cx: &mut Context<Self>| {
            let edge = self.front.edges[choice as usize].clone();
            let place = canvas(move |bounds, _, _| edge.set(bounds.right()), |_, (), _, _| {}).absolute().inset_0();
            let button = button(id, name, on).relative().child(place);
            button.pr(px(12.)).child(icon("fold", 16., night::ink())).on_click(cx.listener(move |this, _, _, cx| {
                this.front.choice = Some(choice).filter(|c| this.front.choice != Some(*c));
                cx.notify();
            }))
        };
        let genre = only.genre.as_deref().map_or(tr("Tous les genres", "All genres"), data::genre).to_owned();
        let years = only.decade.map_or(tr("Toutes les années", "Any year").to_owned(), decade_name);
        let sort = SORTS.iter().find(|s| s.0 == self.state.sort).map_or("", |s| tr(s.1, s.2));
        let maker = only.maker.clone().map(|name| {
            let label = format!("{name}  ×");
            button("maker", label.into(), true).on_click(cx.listener(|this, _, _, cx| {
                let only = Only { maker: None, ..this.chosen() };
                this.narrow(only, cx);
            }))
        });
        let found = count(found, ("titre", "title"), ("titres", "titles"));
        div()
            .flex_none()
            .px(px(EDGE))
            .pt(px(8.))
            .pb(px(12.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(div().heading(28., "Geist T25").child(name))
            .child(div().flex_1().pl(px(6.)).pt(px(6.)).body(14.).text_color(night::muted()).child(found))
            .children(maker)
            .child(opens("genres", genre.into(), only.genre.is_some(), Choice::Genre, cx))
            .child(opens("years", years.into(), only.decade.is_some(), Choice::Years, cx))
            .child(
                button("unseen", tr("Pas encore vus", "Unwatched").into(), only.unseen)
                    .when(only.unseen, |d| d.child(icon("check", 16., night::ink())))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let only = this.chosen();
                        this.narrow(Only { unseen: !only.unseen, ..only }, cx);
                    })),
            )
            .child(opens("sort", sort.into(), false, Choice::Order, cx))
    }

    /// The list that is open under the buttons.
    fn choices(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let choice = self.front.choice?;
        let section = self.state.page.section().unwrap_or_default();
        let only = self.chosen();
        type Set = Box<dyn Fn(&mut Screen, &mut Context<Screen>)>;
        let narrowed = |only: Only| -> Set { Box::new(move |this, cx| this.narrow(only.clone(), cx)) };
        let rows: Vec<(String, bool, Set)> = match choice {
            Choice::Genre => {
                let all = Only { genre: None, ..only.clone() };
                let first = (tr("Tous les genres", "All genres").to_owned(), only.genre.is_none(), narrowed(all));
                let genres = self.library.genres(section).into_iter().map(|(name, _)| {
                    let on = only.genre.as_ref() == Some(&name);
                    (data::genre(&name).to_owned(), on, narrowed(Only { genre: Some(name), ..only.clone() }))
                });
                std::iter::once(first).chain(genres).collect()
            }
            Choice::Years => {
                let titles = self.library.titles.iter().enumerate();
                let here = titles.filter(|(k, t)| self.library.section(*k) == section && t.year > 0);
                let known: BTreeSet<u32> = here.map(|(_, t)| decade(t.year)).collect();
                let all = Only { decade: None, ..only.clone() };
                let first = (tr("Toutes les années", "Any year").to_owned(), only.decade.is_none(), narrowed(all));
                let decades = known.into_iter().rev().map(|from| {
                    let on = only.decade == Some(from);
                    (decade_name(from), on, narrowed(Only { decade: Some(from), ..only.clone() }))
                });
                std::iter::once(first).chain(decades).collect()
            }
            Choice::Order => SORTS
                .iter()
                .map(|&(sort, fr, en)| {
                    let set: Set = Box::new(move |this, cx| {
                        this.state.sort = sort;
                        this.front_top();
                        this.changed(cx);
                    });
                    (tr(fr, en).to_owned(), self.state.sort == sort, set)
                })
                .collect(),
        };
        let rows = rows.into_iter().enumerate().map(|(k, (name, on, set))| {
            press(("choice", k), name.clone())
                .h(px(38.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(10.))
                .hover(|s| s.bg(night::control()))
                .medium(14.)
                .text_color(night::ink())
                .child(div().flex_1().min_w_0().truncate().child(name))
                .children(on.then(|| icon("check", 16., night::ink())))
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    set(this, cx);
                }))
        });
        let rows: Vec<_> = rows.collect();
        let (shown, away) = use_opening(&format!("choices-{}", choice as usize), 8., window, cx);
        let list = div()
            .id("choices")
            .absolute()
            .right(px(self.motion.frame.w) - self.front.edges[choice as usize].get())
            .top(px(58. - away))
            .opacity(shown)
            .w(px(240.))
            .max_h(px((self.motion.frame.h - 180.).max(160.)))
            .overflow_y_scroll()
            .p(px(8.))
            .flex()
            .flex_col()
            .rounded(px(16.))
            .bg(night::raised())
            .border_1()
            .border_color(night::line())
            .shadow_lg()
            .occlude()
            .children(rows);
        // Anywhere else, a press only closes it.
        let around = div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.front.choice = None;
                    cx.notify();
                }),
            )
            .child(list);
        Some(around.into_any_element())
    }
}

/// What shows of a page that scrolls, to draw nothing of the rest.
pub(super) struct Shown(std::ops::RangeInclusive<f32>);

impl Shown {
    pub fn new(scroll: &ScrollHandle, window: &Window) -> Self {
        // The arrows need one more line on each side.
        const MORE: f32 = 420.;
        let top = -f32::from(scroll.offset().y);
        Self(top - MORE..=top + f32::from(ui::frame::view(window).height) + MORE)
    }

    pub fn near(&self, top: f32, height: f32) -> bool {
        top <= *self.0.end() && top + height >= *self.0.start()
    }
}

/// Under a picture.
pub(super) fn caption(name: String, note: String) -> impl IntoElement {
    div()
        .pt(px(9.))
        .child(div().medium(14.).font_weight(FontWeight::SEMIBOLD).text_color(night::ink()).truncate().child(name))
        .child(div().body(13.).text_color(night::muted()).truncate().child(note))
}
