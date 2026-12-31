//! What is around the posters: title, drawer, rail.

use gpui::prelude::*;
use gpui::{AnyElement, Context, IntoElement, MouseButton, Window, div, px};
use library::db::Mark;
use ui::anim::use_spring;
use ui::spring::Tune;
use ui::theme::{Type, over, theme};
use ui::{Button, Look, Paragraph, Stars, art, icon};

use super::Screen;
use crate::data;
use crate::i18n::tr;
use crate::layout::{self, LEFT, RIGHT};
use crate::state::{Page, View};

pub(super) const RAIL: [(&str, &str, &str); 9] = [
    ("search", "Rechercher", "Search"),
    ("home", "Accueil", "Home"),
    ("film", "Films", "Movies"),
    ("tv", "Séries", "Series"),
    ("stack", "Collections", "Collections"),
    ("inbox", "Demandes", "Requests"),
    ("folder", "Ce PC", "This PC"),
    ("gear", "Réglages", "Settings"),
    ("live", "Direct", "Live TV"),
];
/// The channels are not a page of the drawer.
pub(super) const LIVE: usize = 8;

impl Screen {
    /// Reads ahead the picture and the logo of the titles that are likely to come next.
    pub(super) fn expect_titles(&self, window: &Window, cx: &gpui::App) {
        let (view, focus) = (self.state.view, self.state.focus);
        if view != View::Home {
            return;
        }
        let beside = [focus.checked_add(1), focus.checked_sub(1)].into_iter().flatten();
        let beside = beside.filter(|_| !self.state.open).filter_map(|k| self.state.row.get(k).copied());
        for title in self.state.hot.into_iter().chain(beside) {
            self.expect(title, window, cx);
        }
    }

    pub(super) fn expect(&self, title: usize, window: &Window, cx: &gpui::App) {
        let Some(film) = self.library.titles.get(title) else { return };
        let view = window.viewport_size();
        if let Some(art) = &film.logo {
            art::ahead(art, 420., 1., window, cx);
        }
        if let Some(art) = &film.backdrop {
            art::ahead(art, view.width.into(), view.height.into(), window, cx);
        }
    }

    pub(super) fn title_block(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.motion;
        let opacity = m.info.alpha();
        let (named, going) = self.on_picture();
        let Some(film) = self.library.titles.get(named).filter(|_| opacity > 0.02) else {
            return div().into_any_element();
        };
        let enter = |line: usize| if going || cx.reduce_motion() { 1. } else { self.title_in.at(line, 40, 480) };
        let (first, second) = (enter(0), enter(1));
        let logo = film.logo.as_ref().and_then(|a| art::get(a, 420., 1., window, cx)).map(|image| {
            let size = image.size(0);
            let aspect = size.width.0 as f32 / size.height.0.max(1) as f32;
            // Same weight for a long line and for a square mark.
            let width = (LOGO_AREA * aspect).sqrt().max(300.).min(LOGO_HEIGHT * aspect).min(400.);
            div().w(px(width)).h(px(width / aspect)).child(art::bare(image, 0.))
        });
        // Its name in letters is for a title without a logo, or whose logo is long to come.
        let coming = !self.title_in.done(LOGO_PATIENCE)
            && film.logo.as_ref().is_some_and(|a| art::comes(a, 420., 1., window, cx));
        let title = match logo {
            Some(logo) => logo,
            None if coming => div(),
            // Over the open page there is room for one line.
            None => {
                let lines = if self.state.view == View::Title && self.state.open { 1 } else { 3 };
                div().display().child(Paragraph::new(film.title.clone(), 760.).lines(lines))
            }
        };
        let at_home = !matches!(self.state.view, View::Title | View::Play | View::End);
        let meta = match at_home {
            true if film.progress > 0. || film.next.is_some() => data::left(film),
            true => data::facts(film),
            false => data::page_facts(film),
        };
        let play = match film.progress {
            p if p <= 0.
                && let Some(next) = &film.next =>
            {
                format!("{} {}", tr("Regarder l’épisode", "Watch episode"), next.number)
            }
            p if p <= 0. || !self.settings.resume => tr("Regarder", "Watch").to_owned(),
            _ if film.is_series() => match &film.next {
                Some(next) => format!("{} {}", tr("Reprendre l’épisode", "Resume episode"), next.number),
                None => tr("Reprendre", "Resume").to_owned(),
            },
            p => format!("{} {}", tr("Reprendre à", "Resume at"), library::text::clock(p * film.minutes * 60.)),
        };
        let current = self.state.current;
        let around = m.around.alpha();
        let here = self.page.sheet.id == film.id;
        let trailer = self.page.sheet.trailer.clone().filter(|_| !at_home && here);
        let ratings = (!at_home && around > 0.5).then(|| self.ratings(film, cx));
        let actions = div()
            .absolute()
            .left_0()
            .top(px(m.actions_y.get()))
            .opacity((2. * around - 1.).max(0.))
            .flex()
            .gap(px(8.))
            .child(
                Button::new("play", Look::White)
                    .icon("play")
                    .label(play)
                    .disabled(!self.playable(film))
                    .on_click(cx.listener(|this, _, window, cx| this.watch(window, cx))),
            )
            .when(at_home, |d| {
                d.child(
                    Button::new("page", Look::Dark)
                        .label(tr("Fiche", "Details"))
                        .on_click(cx.listener(move |this, _, window, cx| this.open_title(current, window, cx))),
                )
            })
            .when(!at_home && self.settings.resume && film.progress > 0., |d| {
                d.child(
                    Button::new("again", Look::Dark)
                        .icon("prev")
                        .name(tr("Depuis le début", "From the start"))
                        .disabled(!self.playable(film))
                        .on_click(cx.listener(|this, _, window, cx| this.watch_again(window, cx))),
                )
            })
            .when(!at_home, |d| {
                let mark = |id: &'static str, icon, name: &str, on, mark| {
                    Button::new(id, Look::Dark)
                        .icon(icon)
                        .name(name.to_owned())
                        .on(on)
                        .disabled(self.offline)
                        .on_click(cx.listener(move |this, _, _, cx| this.mark(mark, cx)))
                };
                d.child(mark("later", "book", tr("À voir", "Watchlist"), film.wanted, Mark::Wanted))
                    .child(mark("seen", "check", tr("Vu", "Watched"), film.seen, Mark::Seen))
                    .child(mark("liked", "heart", tr("Favori", "Favourite"), film.liked, Mark::Liked))
                    .children(self.company_button(film, cx))
                    .children(trailer.map(|address| {
                        Button::new("trailer", Look::Dark)
                            .label(tr("Bande-annonce", "Trailer"))
                            .on_click(move |_, _, cx| cx.open_url(&address))
                    }))
                    .children(self.keep_button(film, cx))
            });
        let wide = layout::overview_w(m.frame);
        div()
            .absolute()
            .left(px(m.info_x.get()))
            .top(px(m.info_y.get()))
            .opacity(opacity)
            .text_color(over::text())
            .child(div().absolute().left_0().bottom(px(-12. * (1. - first))).opacity(first).child(title))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(14.))
                    .w(px(720.))
                    .text_color(over::soft())
                    .child(
                        div()
                            .absolute()
                            .top(px(-1. + 12. * (1. - second)))
                            .w_full()
                            .opacity(second)
                            .body(15.5)
                            .truncate()
                            .child(meta),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(32. + 32. * m.overview.alpha()))
                            .w(px(wide))
                            .opacity(m.overview.alpha())
                            .body(15.5)
                            .line_height(px(23.25))
                            .child(Paragraph::new(film.overview.clone(), wide).lines(3)),
                    )
                    .children(ratings.map(|ratings| {
                        div().absolute().top(px(31.)).opacity(second * (2. * around - 1.).max(0.)).child(ratings)
                    }))
                    // What does not show does not answer.
                    .when(around > 0.5, |d| d.child(actions)),
            )
            .into_any_element()
    }

    /// Next to the title of an open page: what was around it when it was closed, on one line.
    pub(super) fn open_actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let around = self.motion.around.alpha();
        let film = self.film().filter(|_| self.state.view == View::Title && around <= 0.5)?;
        let play = if film.progress > 0. && self.settings.resume {
            tr("Reprendre", "Resume")
        } else {
            tr("Regarder", "Watch")
        };
        let row = div()
            .absolute()
            .right(px(RIGHT))
            .top(px(layout::TITLE_TOP - 24. - 44.))
            .h(px(44.))
            .flex()
            .items_center()
            .gap(px(24.))
            .opacity(1. - 2. * around)
            .child(self.ratings(film, cx))
            .child(
                Button::new("play-open", Look::White)
                    .icon("play")
                    .label(play)
                    .disabled(!self.playable(film))
                    .on_click(cx.listener(|this, _, window, cx| this.watch(window, cx))),
            );
        Some(row.into_any_element())
    }

    /// What sites say of a title, and what the user does.
    fn ratings(&self, film: &library::Title, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let known = (self.page.sheet.id == film.id).then_some(&self.page.sheet.ratings);
        let sites = known.into_iter().flatten().map(|(name, display)| {
            div()
                .flex()
                .gap(px(6.))
                .whitespace_nowrap()
                .child(div().body(14.5).text_color(over::faint()).child(name.clone()))
                .child(div().medium(14.5).text_color(over::text()).child(data::score(display)))
        });
        let screen = cx.entity().downgrade();
        let own = Stars::new("own", tr("Ta note", "Your rating"), film.rated, move |rated, _, cx| {
            _ = screen.update(cx, |this, cx| this.rate(rated, cx));
        });
        div()
            .flex()
            .items_center()
            .h(px(24.))
            .gap(px(20.))
            .children(sites.collect::<Vec<_>>())
            .child(own.over_picture().disabled(self.offline))
    }

    pub(super) fn drawer(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let m = &self.motion;
        let t = theme(cx);
        let page = m.page.alpha();
        let content = match self.shown {
            Page::Home if page > 0.02 => Some(self.home_page(page, window, cx).into_any_element()),
            Page::Settings if page > 0.02 => Some(self.settings(page, window, cx)),
            Page::Collections if page > 0.02 => Some(self.collections_page(page, window, cx)),
            Page::ThisPc if page > 0.02 => Some(self.pc_page(page, window, cx)),
            Page::Requests if page > 0.02 => Some(self.requests_page(page, window, cx)),
            Page::Films | Page::Series if page > 0.02 => Some(self.browse_page(page, window, cx)),
            Page::Person if page > 0.02 => Some(self.person_page(page, window, cx)),
            Page::Calendar if page > 0.02 => Some(self.calendar_page(page, window, cx)),
            Page::History if page > 0.02 => Some(self.history_page(page, window, cx)),
            _ => None,
        };
        // Pages without a heading of their own scroll up to the handle.
        let bare = matches!(self.shown, Page::Home | Page::Settings | Page::Collections | Page::Person);
        let edge = (bare && self.state.open && m.scroll() > 0.).then(|| {
            // Beside the round corners of the drawer.
            let band = div().absolute().left(px(24.)).right(px(24.)).top_0().h(px(layout::GRIP)).bg(t.bg);
            let veil = div().absolute().left(px(2.)).right(px(2.)).top(px(layout::GRIP)).h(px(layout::GRIP));
            div().absolute().inset_0().child(band).child(veil.child(ui::veil(m.scroll(), cx)))
        });
        let low = self.title_low(cx);
        let below = self.low_page(window, cx);
        let nothing = (self.library.titles.is_empty() && self.state.view == View::Home && self.shown != Page::ThisPc)
            .then(|| {
                let text = match self.whole {
                    true => tr("Ta bibliothèque est vide", "Your library is empty"),
                    false if self.offline => "",
                    false => tr("Lecture de ta bibliothèque…", "Reading your library…"),
                };
                div().absolute().left(px(LEFT)).top(px(98.)).body(16.).text_color(t.muted).child(text)
            });
        let head = m.wall_head.alpha();
        // It leaves with its page: over the next one it would name something else.
        let head = (head > 0.02 && self.shown.is_wall()).then(|| self.browse_head(head, cx));
        let hovered = window.use_keyed_state("grip-hover", cx, |_, _| false);
        let wide = use_spring("grip-width", if *hovered.read(cx) { 60. } else { 40. }, Tune::PANEL, window, cx);
        let grip = m.grip.alpha();
        div()
            .absolute()
            .left_0()
            .top(px(m.drawer_top()))
            .w_full()
            // Deep enough to never show its lower edge when the spring overshoots.
            .h(px(m.frame.h + 60.))
            .rounded_t(px(24.))
            .bg(t.bg)
            .overflow_hidden()
            .children(content)
            .children(edge)
            .children(nothing)
            .children(head)
            .child(
                // Under the handle, not behind it.
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(layout::GRIP))
                    .bottom_0()
                    .overflow_hidden()
                    .child(div().absolute().inset_0().top(px(-layout::GRIP)).children(low).children(below)),
            )
            .when(grip > 0.02, |d| {
                d.child(
                    div()
                        .id("grip")
                        .absolute()
                        .left(px(m.frame.w / 2. - 60.))
                        .top_0()
                        .w(px(120.))
                        .h(px(20.))
                        .opacity(grip)
                        .cursor_pointer()
                        .on_hover(move |on, _, cx| {
                            hovered.update(cx, |hovered, cx| {
                                *hovered = *on;
                                cx.notify();
                            })
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.state.view == View::Title {
                                this.unfold(!this.state.open, cx);
                            } else if this.state.view != View::Home {
                            } else if this.state.open {
                                this.close(window, cx);
                            } else {
                                this.open(cx);
                            }
                        }))
                        .child(
                            div()
                                .absolute()
                                .left(px(60. - wide / 2.))
                                .top(px(7.))
                                .w(px(wide))
                                .h(px(4.))
                                .rounded(px(2.))
                                .bg(t.muted),
                        ),
                )
            })
    }

    pub(super) fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let m = &self.motion;
        let t = theme(cx);
        let width = m.rail_w.get();
        let words = ((width - 90.) / 90.).clamp(0., 1.);
        let mark = m.rail_mark.get();
        let here = self.state.page.tab();
        div()
            .id("rail")
            .absolute()
            .left(px(m.rail_x.get()))
            .top(px(16.))
            .w(px(width))
            .h(px(412.))
            .rounded(px(18.))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .overflow_hidden()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // The pointer is still here after a click on a page: the wheel is for that page.
            .on_scroll(cx.listener(Self::wheel))
            .on_hover(cx.listener(|this, on, _, cx| {
                this.state.rail_open = *on;
                this.changed(cx);
            }))
            .child(
                div()
                    .absolute()
                    .left(px(7.))
                    .top(px(m.rail_tab.get() - 1.))
                    .w(px((width - 16.).max(20.)))
                    .h(px(mark))
                    .rounded(px(11.))
                    .bg(t.tile),
            )
            .children(RAIL.iter().enumerate().map(|(i, &(name, fr, en))| {
                let color = if i == here { t.fg } else { t.muted };
                div()
                    .id(("rail", i))
                    .debug_selector(|| format!("rail-{i}"))
                    .role(gpui::accesskit::Role::Button)
                    .aria_label(tr(fr, en).to_owned())
                    .tab_index(0)
                    .rounded(px(11.))
                    .focus_visible(|s| s.border_2().border_color(t.muted).pl(px(10.)))
                    .group("rail")
                    .absolute()
                    .left(px(7.))
                    .top(px(7. + 44. * i as f32))
                    .w(px((width - 16.).max(20.)))
                    .h(px(44.))
                    .flex()
                    .items_center()
                    .gap(px(15.))
                    .pl(px(12.))
                    .overflow_hidden()
                    .cursor_pointer()
                    .child(icon(name, 20., color).group_hover("rail", |s| s.text_color(t.fg)))
                    .when(words > 0.01, |d| {
                        d.child(
                            div()
                                .medium(14.5)
                                .whitespace_nowrap()
                                .text_color(color)
                                .opacity(words)
                                .group_hover("rail", |s| s.text_color(t.fg))
                                .child(tr(fr, en).to_owned()),
                        )
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.state.view == View::Find {
                            this.close_find(window, cx);
                            if i == 0 {
                                return;
                            }
                        }
                        match i {
                            0 => this.open_find("", window, cx),
                            LIVE => this.open_live(window, cx),
                            _ => this.go(Page::from_tab(i), window, cx),
                        }
                    }))
            }))
    }

    /// Top right, when the server does not answer.
    pub(super) fn notice(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(text) = &self.trouble {
            return Some(self.bar(1., text.clone(), None, cx));
        }
        let show = self.offline && matches!(self.state.view, View::Home | View::Title);
        let opacity = use_spring("notice", if show { 1. } else { 0. }, Tune::FADE, window, cx).clamp(0., 1.);
        if opacity < 0.02 {
            return None;
        }
        let here = self.library.titles.iter().filter(|t| t.here).count();
        let text = match here {
            0 => tr("Silo ne répond pas.", "Silo does not answer.").to_owned(),
            1 => tr("Silo ne répond pas. Un titre est sur ce PC.", "Silo does not answer. One title is on this PC.")
                .into(),
            n if crate::i18n::french() => format!("Silo ne répond pas. {n} titres sont sur ce PC."),
            n => format!("Silo does not answer. {n} titles are on this PC."),
        };
        let ended = self.hello.ended;
        let (text, label) = match ended {
            Some(_) => {
                (tr("Ta session est terminée.", "Your session is over.").to_owned(), tr("Se connecter", "Sign in"))
            }
            None => (text, tr("Réessayer", "Try again")),
        };
        let again = Button::new("retry", Look::Tile).small().label(label).on_click(cx.listener(
            move |this, _, window, cx| match (ended, &mut this.backend) {
                (Some(step), _) => this.greet(step, window, cx),
                (None, Some(backend)) => backend.serve(),
                _ => {}
            },
        ));
        Some(self.bar(opacity, text, Some(again), cx))
    }

    fn bar(&self, opacity: f32, text: String, button: Option<Button>, cx: &Context<Self>) -> AnyElement {
        let t = theme(cx);
        div()
            .absolute()
            .right(px(24. + self.company_width()))
            .top(px(20.))
            .h(px(52.))
            .pl(px(18.))
            .pr(px(if button.is_some() { 9. } else { 18. }))
            .flex()
            .items_center()
            .gap(px(16.))
            .rounded(px(15.))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .opacity(opacity)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().medium(14.5).text_color(t.fg).whitespace_nowrap().child(text))
            .children(button)
            .into_any_element()
    }

    pub(super) fn back(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let opacity = self.motion.back.alpha();
        (opacity > 0.02).then(|| {
            div().absolute().left(px(LEFT)).top(px(24.)).opacity(opacity).child(
                Button::new("back", Look::Panel)
                    .icon("left")
                    .name(tr("Retour", "Back"))
                    .on_click(cx.listener(|this, _, _, cx| this.back_up(cx))),
            )
        })
    }
}

/// Surface of a logo on the picture, in square pixels.
const LOGO_AREA: f32 = 14_100.;
/// How long the place of a logo stays empty, in milliseconds.
const LOGO_PATIENCE: u64 = 600;
/// Tallest logo, for the ones that are nearly square.
const LOGO_HEIGHT: f32 = 112.;
