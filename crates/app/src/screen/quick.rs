//! What can be done with a title without opening its page: a menu under the pointer, or next to the poster the arrows
//! are on.

use gpui::prelude::*;
use gpui::{AnyElement, Context, MouseButton, Pixels, Point, Window, div, px};
use library::Title;
use library::db::Mark;
use library::offline::Wanted;
use ui::anim::use_spring;
use ui::icon;
use ui::spring::Tune;
use ui::theme::{Type, theme};

use super::Screen;
use crate::i18n::tr;
use crate::layout::{MENU_EDGE, MENU_PAD, MENU_ROW, MENU_W};
use crate::state::View;

pub(super) struct Quick {
    /// By its key: the library may be read again while the menu is open.
    id: String,
    /// One of its episodes.
    episode: Option<String>,
    at: Point<Pixels>,
    hot: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
enum Deed {
    Watch,
    /// From the first second.
    Again,
    /// Out of what to go on with.
    Dismiss,
    Episode {
        id: String,
        again: bool,
    },
    Episodes(Vec<String>, bool),
    Page,
    Mark(Mark),
    Keep(String),
    Unkeep(Vec<String>),
}

struct Row {
    icon: &'static str,
    name: &'static str,
    /// Already so: choosing it takes it back.
    on: bool,
    deed: Deed,
}

impl Screen {
    pub(super) fn right_click(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.wake();
        if self.state.view == View::Title {
            if let Some(k) = self.motion.card_at(at.x.into(), at.y.into()) {
                self.open_episode_menu(k, at, window, cx);
            }
            return;
        }
        if self.state.view != View::Home {
            return;
        }
        if let Some(title) = self.motion.poster_at(at.x.into(), at.y.into()) {
            self.open_quick(title, at, window, cx);
        }
    }

    fn open_episode_menu(&mut self, k: usize, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        // The cards of a film are its scenes, or its cast.
        let Some(id) = self.episodes().nth(k).map(|e| e.id.clone()) else { return };
        self.open_quick(self.state.current, at, window, cx);
        if let Some(quick) = &mut self.quick {
            quick.episode = Some(id);
        }
    }

    pub(super) fn open_quick(&mut self, title: usize, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(film) = self.library.titles.get(title) else { return };
        // The keys are for the menu.
        window.focus(&self.focus, cx);
        (self.hover, self.drag) = (None, None);
        self.quick = Some(Quick { id: film.id.clone(), episode: None, at, hot: None });
        cx.notify();
    }

    /// The menu of the poster the arrows are on.
    pub(super) fn quick_from_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.view == View::Title {
            let Some((k, y)) = self.state.hot_card.and_then(|k| Some((k, self.motion.card_y(k)?))) else { return };
            self.open_episode_menu(k, gpui::point(px(self.motion.card_x(k) + 60.), px(y + 40.)), window, cx);
            if let Some(quick) = &mut self.quick {
                quick.hot = Some(0);
            }
            return;
        }
        if self.state.open && self.state.page.is_dated() {
            let Some((title, at)) = self.lifted() else { return };
            self.open_quick(title, at, window, cx);
            if let Some(quick) = &mut self.quick {
                quick.hot = Some(0);
            }
            return;
        }
        if self.fronted() {
            let spot = self.spots.at().filter(|id| id.0 != "hero");
            let Some((title, b)) = spot.and_then(|id| Some((id.1, self.spots.place(id)?))) else { return };
            self.open_quick(title, gpui::point(b.center().x, b.top() + b.size.height * 0.4), window, cx);
            if let Some(quick) = &mut self.quick {
                quick.hot = Some(0);
            }
            return;
        }
        let Some((title, poster)) = self.state.hot.and_then(|k| Some((k, self.motion.posters.get(&k)?))) else {
            return;
        };
        let b = self.motion.poster_box(poster);
        self.open_quick(title, gpui::point(px(b.x + b.w * 0.5), px(b.y + b.h * 0.4)), window, cx);
        if let Some(quick) = &mut self.quick {
            quick.hot = Some(0);
        }
    }

    pub(super) fn leave_quick(&mut self, cx: &mut Context<Self>) {
        self.quick = None;
        cx.notify();
    }

    fn episode_rows(&self, film: &Title, id: &str) -> Vec<Row> {
        let row = |icon, name, on, deed| Row { icon, name, on, deed };
        let Some(at) = self.page.sheet.episodes.iter().position(|e| e.id == id) else { return Vec::new() };
        let episode = &self.page.sheet.episodes[at];
        let mut rows = Vec::new();
        if self.playable(film) {
            let begun = episode.progress > 0. && !episode.seen && self.settings.resume;
            let name = if begun { tr("Reprendre", "Resume") } else { tr("Regarder", "Watch") };
            rows.push(row("play", name, false, Deed::Episode { id: id.to_owned(), again: false }));
            if begun {
                let deed = Deed::Episode { id: id.to_owned(), again: true };
                rows.push(row("prev", tr("Depuis le début", "From the start"), false, deed));
            }
        }
        if self.offline {
            return rows;
        }
        let name = match episode.seen {
            true => tr("Marquer non vu", "Mark as not watched"),
            false => tr("Marquer vu", "Mark as watched"),
        };
        rows.push(row("check", name, episode.seen, Deed::Episodes(vec![id.to_owned()], !episode.seen)));
        // The specials are apart: seeing the first season says nothing of them.
        let sofar = self.page.sheet.episodes.iter().take(at + 1).filter(|e| (e.season == 0) == (episode.season == 0));
        let missing: Vec<String> = sofar.filter(|e| !e.seen).map(|e| e.id.clone()).collect();
        if missing.iter().any(|m| m != id) {
            rows.push(row("check", tr("Vu jusqu’ici", "Watched up to here"), false, Deed::Episodes(missing, true)));
        }
        rows
    }

    fn quick_rows(&self, film: &Title) -> Vec<Row> {
        if let Some(id) = self.quick.as_ref().and_then(|quick| quick.episode.as_ref()) {
            return self.episode_rows(film, id);
        }
        let row = |icon, name, on, deed| Row { icon, name, on, deed };
        let mut rows = Vec::new();
        if self.playable(film) {
            let name = match film.progress > 0. && self.settings.resume {
                true => tr("Reprendre", "Resume"),
                false => tr("Regarder", "Watch"),
            };
            rows.push(row("play", name, false, Deed::Watch));
            if film.progress > 0. && self.settings.resume {
                rows.push(row("prev", tr("Depuis le début", "From the start"), false, Deed::Again));
            }
        }
        rows.push(row("info", tr("Fiche", "Details"), false, Deed::Page));
        if !self.offline {
            let wanted = match film.wanted {
                true => tr("Retirer de la liste à voir", "Remove from watchlist"),
                false => tr("À voir plus tard", "Add to watchlist"),
            };
            let seen = match film.seen {
                true => tr("Marquer non vu", "Mark as not watched"),
                false => tr("Marquer vu", "Mark as watched"),
            };
            let liked = match film.liked {
                true => tr("Retirer des favoris", "Remove from favourites"),
                false => tr("Ajouter aux favoris", "Add to favourites"),
            };
            rows.extend([
                row("book", wanted, film.wanted, Deed::Mark(Mark::Wanted)),
                row("check", seen, film.seen, Deed::Mark(Mark::Seen)),
                row("heart", liked, film.liked, Deed::Mark(Mark::Liked)),
            ]);
            if self.library.resume.iter().any(|&k| self.library.titles[k].id == film.id) {
                rows.push(row("close", tr("Retirer de « Reprendre »", "Remove from Resume"), false, Deed::Dismiss));
            }
        }
        // Which season is meant is only known on the page of a series.
        if let Some(id) = film.silo.as_ref().filter(|_| !film.is_series()) {
            let ids: Vec<String> = self.library.kept.iter().filter(|c| c.title == *id).map(|c| c.id.clone()).collect();
            if !ids.is_empty() {
                rows.push(row("down", tr("Retirer de ce PC", "Remove from this PC"), false, Deed::Unkeep(ids)));
            } else if self.keeps && !self.offline && film.file.is_none() {
                rows.push(row("down", tr("Garder hors ligne", "Keep offline"), false, Deed::Keep(id.clone())));
            }
        }
        rows
    }

    fn do_quick(&mut self, id: &str, deed: Deed, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_quick(cx);
        let Some(title) = self.library.find(id) else { return };
        match deed {
            Deed::Watch => {
                self.open_title(title, window, cx);
                self.watch(window, cx);
            }
            Deed::Again => {
                self.open_title(title, window, cx);
                self.watch_again(window, cx);
            }
            Deed::Dismiss => self.dismiss(title, cx),
            Deed::Episode { id, again } => {
                let film = &self.library.titles[title];
                let what = self.page.sheet.episodes.iter().find(|e| e.id == id).map(|e| self.episode_of(film, e));
                if let Some(what) = what {
                    self.play(what, again.then_some(0.), window, cx);
                }
            }
            Deed::Episodes(ids, on) => self.mark_episodes(ids, on, cx),
            Deed::Page => self.open_title(title, window, cx),
            Deed::Mark(mark) => self.mark_title(title, mark, cx),
            Deed::Keep(id) => {
                if let Some(backend) = &self.backend {
                    backend.keep(vec![Wanted { id: id.clone(), title: id, episode: None }]);
                }
            }
            Deed::Unkeep(ids) => self.unkeep(ids),
        }
    }

    /// Returns whether the menu was open: it then has all the keys.
    pub(super) fn quick_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(quick) = &self.quick else { return false };
        let (id, hot) = (quick.id.clone(), quick.hot);
        let rows = self.library.find(&id).map(|k| self.quick_rows(&self.library.titles[k])).unwrap_or_default();
        let count = rows.len().max(1);
        let to = match (key, hot) {
            ("down", None) => 0,
            ("down", Some(k)) => (k + 1) % count,
            ("up", None) => count - 1,
            ("up", Some(k)) => (k + count - 1) % count,
            ("enter" | "space", Some(k)) => {
                if let Some(row) = rows.into_iter().nth(k) {
                    self.do_quick(&id, row.deed, window, cx);
                }
                return true;
            }
            ("escape" | "menu", _) => {
                self.leave_quick(cx);
                return true;
            }
            _ => return true,
        };
        if let Some(quick) = &mut self.quick {
            quick.hot = Some(to);
        }
        cx.notify();
        true
    }

    pub(super) fn quick_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = use_spring("quick", if self.quick.is_some() { 1. } else { 0. }, Tune::PANEL, window, cx);
        let quick = self.quick.as_ref()?;
        let film = &self.library.titles[self.library.find(&quick.id)?];
        let rows = self.quick_rows(film);
        let t = theme(cx);
        let f = self.motion.frame;
        let tall = rows.len() as f32 * MENU_ROW + 2. * MENU_PAD + 2.;
        // On the other side of the pointer when there is no room.
        let (x, y) = (f32::from(quick.at.x), f32::from(quick.at.y));
        let left = if x + MENU_W + MENU_EDGE > f.w { x - MENU_W } else { x };
        let top = if y + tall + MENU_EDGE > f.h { y - tall } else { y };
        let lines = rows.into_iter().enumerate().map(|(k, row)| {
            let (id, deed) = (quick.id.clone(), row.deed);
            div()
                .id(("quick", k))
                .debug_selector(move || format!("quick-{k}"))
                .role(gpui::accesskit::Role::MenuItem)
                .aria_label(row.name)
                .h(px(MENU_ROW))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(8.))
                .cursor_pointer()
                .medium(14.)
                .text_color(t.fg)
                .when(quick.hot == Some(k), |d| d.bg(t.tile))
                .hover(|s| s.bg(t.tile))
                .child(icon(row.icon, 17., if row.on { t.fg } else { t.muted }))
                .child(div().flex_1().child(row.name))
                .on_click(cx.listener(move |this, _, window, cx| this.do_quick(&id, deed.clone(), window, cx)))
        });
        let menu = div()
            .id("quick-menu")
            .debug_selector(|| "quick-menu".into())
            .absolute()
            .left(px(left.max(MENU_EDGE)))
            .top(px(top.max(MENU_EDGE) - 6. * (1. - open)))
            .w(px(MENU_W))
            .p(px(MENU_PAD))
            .rounded(px(13.))
            .bg(t.raised)
            .border_1()
            .border_color(t.line)
            .opacity(open.clamp(0., 1.))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .role(gpui::accesskit::Role::Menu)
            .aria_label(film.title.clone())
            .children(lines.collect::<Vec<_>>());
        // Anywhere else, a press only closes it.
        let around = div()
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(cx.listener(|this, _, _, cx| this.leave_quick(cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.leave_quick(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.leave_quick(cx);
                }),
            )
            .child(menu);
        Some(around.into_any_element())
    }
}
