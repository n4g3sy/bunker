//! The page of a title in the new design: its picture, what it is, its episodes, its people and what is close to it.

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, FontWeight, MouseButton, MouseDownEvent, SharedString, Window, div, linear_color_stop,
    linear_gradient, px, rgb,
};
use library::Title;
use library::db::Mark;
use library::sheet::{Episode, SeasonState};
use ui::anim::{Entrance, use_pop, use_spring};
use ui::controls::sized;
use ui::spring::Tune;
use ui::theme::{Type, mix, theme};
use ui::{Paragraph, Stars, art, icon, night, night::film};

use super::Screen;
use super::front::{EDGE, SCENE, SCENE_GAP, caption};
use super::title::season_name;
use crate::data;
use crate::i18n::tr;
use crate::live::look::{action, around, line, press, square};
use crate::menu;
use crate::state::View;

/// The picture behind the top of the page, and where the page starts over it.
const PICTURE: f32 = 560.;
const TOP: f32 = 272.;
const POSTER: (f32, f32) = (210., 297.);
/// A smaller one of a title that is close.
const CLOSE: (f32, f32) = (130., 184.);
const CLOSE_GAP: f32 = 14.;
/// Somebody: the width of the photo and its height.
const FACE: (f32, f32) = (118., 150.);
const FACE_GAP: f32 = 16.;
/// The column of the facts, next to the titles that are close.
const FACTS: f32 = 380.;
const LOGO: (f32, f32) = (420., 130.);

/// Somebody or a title on the site that knows them. Only a plain identifier goes in an address.
fn on_tmdb(kind: &str, id: &str) -> Option<String> {
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("https://www.themoviedb.org/{kind}/{id}"))
}

/// `tt0133093` is a title, `nm0000206` somebody.
fn on_imdb(id: &str) -> Option<String> {
    let (kind, digits) = match id.split_at_checked(2)? {
        ("tt", digits) => ("title", digits),
        ("nm", digits) => ("name", digits),
        _ => return None,
    };
    let plain = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    plain.then(|| format!("https://www.imdb.com/{kind}/{id}/"))
}

fn heading(name: impl Into<SharedString>) -> gpui::Div {
    div().pb(px(14.)).heading(20., "Geist T18").text_color(night::ink()).child(name.into())
}

/// The mark of a site that rates titles. The one of TMDB is its own, which it asks to be shown. The star and the tomato
/// are ours: IMDb and Rotten Tomatoes keep their logos to those they allow.
pub(super) fn site(name: &str) -> AnyElement {
    let mark = |glyph, color| icon(glyph, 19., rgb(color));
    match name.to_lowercase().as_str() {
        "imdb" => mark("star", 0xf5c518).into_any_element(),
        "tmdb" => mark("tmdb", 0x01b4e4).w(px(26.)).into_any_element(),
        "rt" | "rotten tomatoes" => div()
            .relative()
            .size(px(19.))
            .child(mark("tomato", 0xf0442e))
            .child(mark("stalk", 0x5bb450).absolute().inset_0())
            .into_any_element(),
        _ => div().body(13.).text_color(night::muted()).child(name.to_owned()).into_any_element(),
    }
}

impl Screen {
    /// Whether the page of a title is what shows.
    pub(super) fn titled(&self) -> bool {
        self.state.view == View::Title
    }

    pub(super) fn page_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "escape" if self.trailer.is_some() => self.close_trailer(cx),
            "escape" if self.spots.leave() => {}
            "escape" => self.back_up(cx),
            "enter" if self.spots.at().is_none() => self.watch(window, cx),
            "space" if self.trailer.is_some() => self.pause_trailer(cx),
            "space" => self.watch(window, cx),
            "right" | "left" | "down" | "up" | "enter" if self.trailer.is_none() => self.walk_home(key, window, cx),
            "pageup" | "pagedown" | "home" | "end" => self.page_by(key),
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn title_page(&mut self, room: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(film) = self.film().cloned() else { return div().flex_1().into_any_element() };
        let here = self.page.sheet.id == film.id;
        let view = ui::frame::view(window);
        let image = film.backdrop.as_ref();
        let image = image.and_then(|a| art::get(a, view.width.into(), view.height.into(), window, cx));
        // The film itself runs there after a moment, without its sound.
        let run = self.preview.picture().filter(|_| self.preview.is_of(&film.id)).map(|(picture, opacity)| {
            let film = stage::film(picture, stage::Fit::Cover, px(0.));
            div().absolute().inset_0().opacity(opacity).child(film)
        });
        let fade = |from: f32, to: f32| {
            let bg = |a: f32| gpui::Rgba { a, ..night::bg() };
            linear_gradient(0., linear_color_stop(bg(from), 0.), linear_color_stop(bg(to), 1.))
        };
        let picture = div()
            .absolute()
            .left_0()
            .right_0()
            .top_0()
            .h(px(PICTURE))
            .child(art::cover_at(image, 0., 0.2, &theme(cx)))
            .children(run)
            .child(div().absolute().left_0().right_0().bottom_0().h(px(PICTURE * 0.42)).bg(fade(1., 0.72)))
            .child(div().absolute().left_0().right_0().top_0().h(px(PICTURE * 0.58)).bg(fade(0.72, 0.12)));
        // The page comes in around the poster that travels to it, then its parts, one after the other.
        let come = self.settle("page", 0, window);
        let hops = self.hops_to_page();
        let picture = picture.opacity(come);
        let poster = film.poster.as_ref().and_then(|a| {
            let (w, h) = super::posters::DECODED;
            art::get(a, w, h, window, cx)
        });
        let wide = room - POSTER.0 - 30.;
        let top = div()
            .flex_none()
            .flex()
            .gap(px(30.))
            .child(
                div()
                    .flex_none()
                    .w(px(POSTER.0))
                    .h(px(POSTER.1))
                    .opacity(if hops { 0. } else { come })
                    .child(art::cover(poster, 16., &theme(cx))),
            )
            .child(self.what_it_is(&film, here, wide, window, cx).opacity(come));
        let mut parts: Vec<AnyElement> = Vec::new();
        if here && self.unread() && self.page.sheet.cast.is_empty() {
            let text = tr("Lecture de la fiche…", "Reading the details…");
            parts.push(div().body(15.).text_color(night::muted()).opacity(come).child(text).into_any_element());
        }
        if here {
            let all = [
                ("seasons", self.seasons(&film, room, window, cx)),
                ("scenes", self.scenes_part(&film, room, window, cx)),
                ("people", self.people(room, window, cx)),
                ("close", Some(self.close_and_facts(&film, room, window, cx))),
            ];
            for (k, (name, part)) in all.into_iter().filter_map(|(name, part)| Some((name, part?))).enumerate() {
                let come = self.settle(name, k as u64, window);
                let away = if cx.reduce_motion() { 0. } else { 12. * (1. - come) };
                parts.push(div().relative().top(px(away)).opacity(come).child(part).into_any_element());
            }
        }
        let back = square("back", tr("Retour", "Back"), "left", 42., (night::card(), night::raised(), night::ink()));
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .child(
                div()
                    .id("title-page")
                    .track_scroll(&self.page.scroll)
                    .size_full()
                    .overflow_y_scroll()
                    .relative()
                    .child(picture)
                    .child(
                        div()
                            .relative()
                            .px(px(EDGE))
                            .pt(px(TOP))
                            .pb(px(48.))
                            .flex()
                            .flex_col()
                            .gap(px(36.))
                            .child(top)
                            .children(parts),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .left(px(EDGE))
                    .top(px(14.))
                    .child(back.on_click(cx.listener(|this, _, _, cx| this.back_up(cx)))),
            )
            .into_any_element()
    }

    /// How much of a part of the page is there. It comes in once, the `k`-th of those that come together.
    fn settle(&mut self, name: &'static str, k: u64, window: &Window) -> f32 {
        const APART: u64 = 40;
        const LENGTH: u64 = 280;
        let Some(entered) = &mut self.page.entered else { return 1. };
        let come = match entered.iter().find(|(known, _)| *known == name) {
            Some((_, entrance)) => entrance.at(0, 0, LENGTH),
            None => {
                entered.push((name, Entrance::after(APART * k)));
                0.
            }
        };
        if come < 1. {
            window.request_animation_frame();
        }
        come
    }

    /// Where the poster of the page is, in the window.
    pub(super) fn page_poster(&self) -> [f32; 4] {
        let menu = if self.motion.frame.w >= super::front::WORDS { menu::WIDE } else { menu::NARROW };
        let top = super::front::HEAD + TOP + f32::from(self.page.scroll.offset().y);
        [menu + EDGE, top, POSTER.0, POSTER.1]
    }

    /// Its name, what sites say of it, its story and what can be done with it.
    fn what_it_is(
        &self,
        film: &Title,
        here: bool,
        wide: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let sheet = &self.page.sheet;
        let soft = film::soft();
        let name = match film.logo.as_ref().and_then(|a| art::get(a, LOGO.0, 1., window, cx)) {
            Some(image) => {
                let size = image.size(0);
                let (w, h) = (size.width.0.max(1) as f32, size.height.0.max(1) as f32);
                let ratio = (LOGO.0.min(wide) / w).min(LOGO.1 / h);
                div().w(px(w * ratio)).h(px(h * ratio)).child(art::bare(image, 0.))
            }
            None => div()
                .heading(50., "Geist T40")
                .line_height(px(54.))
                .line_clamp(2)
                .text_color(night::ink())
                .child(film.title.clone()),
        };
        let known = |text: String| (!text.is_empty()).then_some(text);
        let facts = [
            known(data::page_facts(film)),
            known(film.age.clone()),
            known(sheet.facts.resolution.clone()).filter(|_| here),
            (here && sheet.facts.hdr).then(|| "HDR".to_owned()),
        ];
        let facts = div()
            .flex()
            .flex_wrap()
            .gap_x(px(16.))
            .body(15.)
            .text_color(soft)
            .children(facts.into_iter().flatten().map(|text| div().child(text)).collect::<Vec<_>>());
        let score = |name: &str, value: String| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(34.))
                .px(px(12.))
                .rounded(px(10.))
                .bg(night::control())
                .child(site(name))
                .child(div().medium(15.).font_weight(FontWeight::SEMIBOLD).text_color(night::ink()).child(value))
        };
        let scores: Vec<_> = sheet.ratings.iter().filter(|_| here).map(|(n, v)| score(n, data::score(v))).collect();
        let link = |id: &'static str, name: &'static str, address: String| {
            press(id, name)
                .rounded(px(6.))
                .medium(13.5)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(night::muted())
                .hover(|s| s.text_color(night::ink()))
                .child(name)
                .on_click(move |_, _, cx| cx.open_url(&address))
        };
        let kind = if film.is_series() { "tv" } else { "movie" };
        let tmdb = on_tmdb(kind, &sheet.tmdb)
            .filter(|_| here)
            .map(|a| link("on-tmdb", tr("Voir sur TMDB", "View on TMDB"), a));
        let imdb =
            on_imdb(&sheet.imdb).filter(|_| here).map(|a| link("on-imdb", tr("Voir sur IMDb", "View on IMDb"), a));
        let screen = cx.entity().downgrade();
        let own = Stars::new("own", tr("Ta note", "Your rating"), film.rated, move |rated, _, cx| {
            _ = screen.update(cx, |this, cx| this.rate(rated, cx));
        });
        let opinions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .children(scores)
            .child(own.over_picture().disabled(self.offline))
            .children(tmdb)
            .children(imdb);
        let tagline = Some(sheet.tagline.clone()).filter(|t| here && !t.is_empty());
        let story = wide.min(760.);
        div()
            .flex_1()
            .min_w_0()
            .pt(px(8.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(name)
            .child(facts)
            .child(opinions)
            .children(tagline.map(|t| div().medium(16.).text_color(night::ink()).child(t)))
            .child(
                div()
                    .body(15.5)
                    .line_height(px(24.))
                    .text_color(soft)
                    .child(Paragraph::new(film.overview.clone(), story).lines(6)),
            )
            .child(self.deeds(film, here, window, cx))
    }

    fn deeds(&self, film: &Title, here: bool, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let started = film.progress > 0. && self.settings.resume;
        let play = match &film.next {
            Some(next) if film.is_series() => {
                let (fr, en) = if started {
                    ("Reprendre l’épisode", "Resume episode")
                } else {
                    ("Regarder l’épisode", "Play episode")
                };
                format!("{} {}", tr(fr, en), next.number)
            }
            _ if started && film.minutes > 0. => {
                let left = ((1. - film.progress) * film.minutes).ceil().max(1.);
                format!("{}, {left} min {}", tr("Reprendre", "Resume"), tr("restantes", "left"))
            }
            _ if started => tr("Reprendre", "Resume").to_owned(),
            _ => tr("Regarder", "Play").to_owned(),
        };
        let control = (night::control(), night::raised(), night::ink());
        let mark = |id: &'static str,
                    k: usize,
                    glyph: &'static str,
                    name: &'static str,
                    on: bool,
                    mark: Mark,
                    window: &mut Window,
                    cx: &mut Context<Self>| {
            // Of this title: the next one that is opened changes nothing.
            let of = |part: &str| SharedString::from(format!("{id}-{part}-{}", film.id));
            let full = use_spring(of("full"), f32::from(on), Tune::FADE, window, cx).clamp(0., 1.);
            let size = use_pop(of("pop"), on, window, cx);
            let (back, over) =
                (mix(night::control(), night::accent(), full), mix(night::raised(), night::accent(), full));
            let act = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                if !this.offline {
                    this.mark(mark, cx);
                }
            };
            around(
                id,
                name,
                sized(icon(glyph, 20., mix(night::ink(), night::on_accent(), full)), size),
                42.,
                (back, over),
            )
            .relative()
            .when(self.offline, |d| d.opacity(0.5).active(|s| s.opacity(0.5)))
            .child(self.spot(("deed", k), 12., None, cx, act))
            .on_click(cx.listener(move |this, _, window, cx| act(this, window, cx)))
        };
        let watch = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| this.watch(window, cx);
        let again = |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| this.watch_again(window, cx);
        let trailer = self.page.sheet.trailer.clone().filter(|_| here);
        div()
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .mt(px(4.))
            .when(self.playable(film), |d| {
                d.child(
                    press("play", play.clone())
                        .relative()
                        .h(px(42.))
                        .px(px(18.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(12.))
                        .bg(night::ink())
                        .hover(|s| s.bg(night::ink_over()))
                        .medium(14.5)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(night::bg())
                        .child(icon("play", 18., night::bg()))
                        .child(play)
                        .child(self.spot(("deed", 0), 12., None, cx, watch))
                        .on_click(cx.listener(move |this, _, window, cx| watch(this, window, cx))),
                )
                .when(started, |d| {
                    d.child(
                        square("again", tr("Depuis le début", "From the start"), "prev", 42., control)
                            .relative()
                            .child(self.spot(("deed", 1), 12., None, cx, again))
                            .on_click(cx.listener(move |this, _, window, cx| again(this, window, cx))),
                    )
                })
            })
            .children(trailer.map(|address| {
                let act = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                    this.open_trailer(address.clone(), cx);
                };
                let pressed = act.clone();
                action("trailer", tr("Bande-annonce", "Trailer"), false)
                    .relative()
                    .child(self.spot(("deed", 2), 12., None, cx, act))
                    .on_click(cx.listener(move |this, _, window, cx| pressed(this, window, cx)))
            }))
            .child(mark(
                "later",
                3,
                "book",
                tr("À voir plus tard", "Watch later"),
                film.wanted,
                Mark::Wanted,
                window,
                cx,
            ))
            .child(mark("seen", 4, "check", tr("Vu", "Watched"), film.seen, Mark::Seen, window, cx))
            .child(mark("liked", 5, "heart", tr("Favori", "Favourite"), film.liked, Mark::Liked, window, cx))
            .children(self.company_button(film, cx))
            .children(self.keep_button(film, cx).filter(|_| here))
    }

    fn seasons(&self, film: &Title, room: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let current = self.season().filter(|_| film.is_series())?;
        let (number, state) = (current.number, current.state);
        let tabs = self.page.sheet.seasons.iter().enumerate().map(|(k, season)| {
            let (n, on) = (season.number, season.number == number);
            let act = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                this.state.season = Some(n);
                this.changed(cx);
            };
            let id = SharedString::from(format!("season-{n}-{}", film.id));
            let full = use_spring(id, f32::from(on), Tune::FADE, window, cx).clamp(0., 1.);
            press(("season", n as usize), season_name(n, true))
                .relative()
                .h(px(38.))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded(px(11.))
                .bg(mix(night::card(), night::ink(), full))
                .when(!on, |d| d.hover(|s| s.bg(night::raised())))
                .medium(14.)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(mix(night::muted(), night::bg(), full))
                .child(season_name(n, true))
                .child(self.spot(("season", k), 11., None, cx, act))
                .on_click(cx.listener(move |this, _, window, cx| act(this, window, cx)))
        });
        let tabs: Vec<_> = tabs.collect();
        let ids: Vec<String> = self.episodes().map(|e| e.id.clone()).collect();
        let seen = !ids.is_empty() && self.episodes().all(|e| e.seen);
        let whole = (!ids.is_empty()).then(|| {
            let name = match seen {
                true => tr("Marquer la saison non vue", "Mark the season as not watched"),
                false => tr("Marquer la saison vue", "Mark the season as watched"),
            };
            press("season-seen", name)
                .rounded(px(6.))
                .medium(14.)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(night::muted())
                .hover(|s| s.text_color(night::ink()))
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.offline {
                        this.mark_episodes(ids.clone(), !seen, cx);
                    }
                }))
        });
        let head = div()
            .flex()
            .items_center()
            .gap(px(20.))
            .pb(px(16.))
            .child(div().flex_1().min_w_0().flex().flex_wrap().gap(px(8.)).children(tabs))
            .children(whole);
        let text = match state {
            SeasonState::Here => {
                let columns = (((room + SCENE_GAP) / (SCENE.0 + SCENE_GAP)) as usize).clamp(1, 6);
                let width = (room - (columns - 1) as f32 * SCENE_GAP) / columns as f32;
                let cards: Vec<_> =
                    self.episodes().enumerate().map(|(k, e)| self.episode(k, e, width, window, cx)).collect();
                let cards = div().flex().flex_wrap().gap_x(px(SCENE_GAP)).gap_y(px(20.)).children(cards);
                return Some(div().child(head).child(cards).into_any_element());
            }
            SeasonState::Requested => format!("{} {}", season_name(number, true), tr("demandée", "requested")),
            SeasonState::Missing if crate::i18n::french() => format!("La saison {number} n’est pas sur Silo"),
            SeasonState::Missing => format!("Season {number} is not on Silo"),
        };
        let ask = (state == SeasonState::Missing && !self.offline).then(|| {
            action("ask", tr("Demander", "Request"), true)
                .on_click(cx.listener(move |this, _, _, cx| this.request_season(number, cx)))
        });
        let text = div().body(15.).text_color(night::muted()).child(text);
        let missing = div().flex().items_center().gap(px(16.)).child(text).children(ask);
        Some(div().child(head).child(missing).into_any_element())
    }

    fn episode(&self, k: usize, e: &Episode, width: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let height = (width * 9. / 16.).round();
        let image = e.image.as_ref().and_then(|a| art::get(a, 320., 180., window, cx));
        let name = format!("{}. {}", e.number, e.name);
        let act = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| this.open_card(k, window, cx);
        let screen = cx.entity().downgrade();
        let menu = move |event: &MouseDownEvent, window: &mut Window, cx: &mut gpui::App| {
            cx.stop_propagation();
            _ = screen.update(cx, |this, cx| {
                this.open_episode_menu(k, ui::frame::inside(event.position, window), window, cx)
            });
        };
        let minutes = if e.minutes > 0. { format!("{:.0} min", e.minutes) } else { String::new() };
        let note = match (e.seen, minutes.is_empty()) {
            (true, true) => tr("Vu", "Watched").to_owned(),
            (true, false) => format!("{minutes}, {}", tr("vu", "watched")),
            _ => minutes,
        };
        let progress = if e.seen { 0. } else { e.progress };
        press(("episode", k), name.clone())
            .w(px(width))
            .group("episode")
            .rounded(px(14.))
            .child(
                div()
                    .relative()
                    .h(px(height))
                    .child(art::cover(image, 14., &theme(cx)))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(14.))
                            .invisible()
                            .bg(gpui::rgba(0x0000_0066))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("play", 34., film::ink()))
                            .group_hover("episode", |s| s.visible()),
                    )
                    .when(progress > 0., |d| {
                        let share = line(progress, 4., film::track(), film::ink());
                        d.child(div().absolute().left(px(10.)).right(px(10.)).bottom(px(10.)).child(share))
                    })
                    .child(self.spot(("episode", k), 14., None, cx, act)),
            )
            .child(caption(name, note))
            .on_mouse_down(MouseButton::Right, menu)
            .on_click(cx.listener(move |this, _, window, cx| act(this, window, cx)))
            .into_any_element()
    }

    /// The scenes of a film, which start it from there.
    fn scenes_part(&self, film: &Title, room: f32, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let scenes = &self.page.sheet.scenes;
        if film.is_series() || scenes.is_empty() || !self.playable(film) {
            return None;
        }
        let columns = (((room + SCENE_GAP) / (SCENE.0 + SCENE_GAP)) as usize).clamp(1, 6);
        let width = (room - (columns - 1) as f32 * SCENE_GAP) / columns as f32;
        let cards = scenes.iter().take(columns).enumerate().map(|(k, scene)| {
            let image = art::get(&scene.image, 320., 180., window, cx);
            let at = library::text::clock(scene.at * film.minutes * 60.);
            let act = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| this.open_card(k, window, cx);
            press(("scene", k), at.clone())
                .w(px(width))
                .rounded(px(14.))
                .child(
                    div()
                        .relative()
                        .h(px((width * 9. / 16.).round()))
                        .child(art::cover(image, 14., &theme(cx)))
                        .child(self.spot(("scene", k), 14., None, cx, act)),
                )
                .child(div().pt(px(8.)).body(13.).text_color(night::muted()).child(at))
                .on_click(cx.listener(move |this, _, window, cx| act(this, window, cx)))
        });
        let cards: Vec<_> = cards.collect();
        let cards = div().flex().gap(px(SCENE_GAP)).children(cards);
        Some(div().child(heading(tr("Scènes", "Scenes"))).child(cards).into_any_element())
    }

    fn people(&self, room: f32, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let cast = &self.page.sheet.cast;
        if cast.is_empty() {
            return None;
        }
        let columns = (((room + FACE_GAP) / (FACE.0 + FACE_GAP)) as usize).max(1);
        let faces = cast.iter().take(2 * columns).enumerate().map(|(k, member)| {
            let image = member.photo.as_ref().and_then(|a| art::get(a, 270., 405., window, cx));
            let initial: String = member.name.chars().take(1).collect();
            let nobody = image.is_none().then(|| {
                let letter = div().heading(34., "Geist T25").text_color(night::faint()).child(initial);
                div().absolute().inset_0().flex().items_center().justify_center().child(letter)
            });
            let who = member.clone();
            let act = move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| match on_imdb(&who.imdb)
                .or_else(|| on_tmdb("person", &who.tmdb))
            {
                Some(address) => cx.open_url(&address),
                None => this.open_person(who.id.clone(), who.name.clone(), who.photo.clone(), cx),
            };
            let pressed = act.clone();
            press(("member", k), member.name.clone())
                .w(px(FACE.0))
                .rounded(px(14.))
                .child(
                    div()
                        .relative()
                        .h(px(FACE.1))
                        .child(art::cover_at(image, 14., 0.2, &theme(cx)))
                        .children(nobody)
                        .child(self.spot(("member", k), 14., None, cx, act)),
                )
                .child(caption(member.name.clone(), member.role.clone()))
                .on_click(cx.listener(move |this, _, window, cx| pressed(this, window, cx)))
        });
        let faces: Vec<_> = faces.collect();
        let faces = div().flex().flex_wrap().gap_x(px(FACE_GAP)).gap_y(px(18.)).children(faces);
        Some(div().child(heading(tr("Distribution", "Cast"))).child(faces).into_any_element())
    }

    fn close_and_facts(&self, film: &Title, room: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let beside = room >= 2. * FACTS;
        let left = if beside { room - FACTS - 40. } else { room };
        let fit = (((left + CLOSE_GAP) / (CLOSE.0 + CLOSE_GAP)) as usize).max(1);
        let other = |k: &usize| *k != self.state.current;
        let sheet = &self.page.sheet;
        let similar: Vec<usize> =
            sheet.similar.iter().filter_map(|id| self.library.on_silo(id)).filter(other).take(fit).collect();
        let maker = film.makers().next().map(str::to_owned);
        let of_maker: Vec<usize> = maker.as_ref().map_or_else(Vec::new, |name| {
            let all = self.library.titles.iter().enumerate();
            let theirs = all.filter(|(_, title)| title.makers().any(|m| m == name)).map(|(k, _)| k);
            theirs.filter(other).take(fit).collect()
        });
        let mut close = div().flex().flex_col().gap(px(30.)).w(px(left)).min_w_0();
        let similar_empty = similar.is_empty() && of_maker.is_empty();
        let by = format!("{} {}", tr("De", "By"), maker.unwrap_or_default());
        let like = tr("Dans le même esprit", "More like this").to_owned();
        for (group, name, titles) in [("similar", like, similar), ("same-maker", by, of_maker)] {
            if titles.is_empty() {
                continue;
            }
            let posters: Vec<_> =
                titles.into_iter().map(|title| self.front_poster(group, title, CLOSE, window, cx)).collect();
            close = close.child(div().child(heading(name)).child(div().flex().gap(px(CLOSE_GAP)).children(posters)));
        }
        let mut some = !similar_empty;
        let within = self.home.collections.iter().enumerate().filter(|(_, c)| c.titles.contains(&self.state.current));
        let within: Vec<_> = within
            .map(|(k, c)| {
                let act = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    this.open_collection(k, window, cx);
                };
                press(("within", k), c.name.clone())
                    .relative()
                    .h(px(38.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .rounded(px(11.))
                    .bg(night::card())
                    .hover(|s| s.bg(night::raised()))
                    .medium(14.)
                    .text_color(night::ink())
                    .child(c.name.clone())
                    .child(self.spot(("within", k), 11., None, cx, act))
                    .on_click(cx.listener(move |this, _, window, cx| act(this, window, cx)))
            })
            .collect();
        if !within.is_empty() {
            some = true;
            let all = div().flex().flex_wrap().gap(px(8.)).children(within);
            close = close.child(div().child(heading("Collections")).child(all));
        }
        let mut facts = data::about(film, sheet);
        if !film.is_series() {
            facts.extend(data::details(film, &sheet.facts));
        }
        let facts = facts.into_iter().filter(|(_, value)| !value.is_empty()).map(|(name, value)| {
            div()
                .w(px((FACTS - 20.) / 2.))
                .child(div().body(13.).text_color(night::faint()).child(name))
                .child(div().mt(px(2.)).medium(14.5).text_color(night::ink()).child(value))
        });
        let facts: Vec<_> = facts.collect();
        // Alone, the facts take the whole line.
        let alone = !some;
        let facts = div()
            .flex_none()
            .w(px(if alone { room } else { FACTS }))
            .child(heading(tr("Détails", "Details")))
            .child(div().flex().flex_wrap().gap_x(px(20.)).gap_y(px(16.)).children(facts));
        div()
            .flex()
            .when(!beside, |d| d.flex_col())
            .gap(px(40.))
            .when(some, |d| d.child(close))
            .child(facts)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_identifiers_go_in_an_address() {
        assert_eq!(on_tmdb("person", "287").as_deref(), Some("https://www.themoviedb.org/person/287"));
        assert_eq!(on_imdb("tt0133093").as_deref(), Some("https://www.imdb.com/title/tt0133093/"));
        assert_eq!(on_imdb("nm0000206").as_deref(), Some("https://www.imdb.com/name/nm0000206/"));
        for wrong in ["", "28/../7", "a", "tt", "nm1/x"] {
            assert_eq!((on_tmdb("person", wrong), on_imdb(wrong)), (None, None), "{wrong}");
        }
    }
}
