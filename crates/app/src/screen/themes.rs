//! Choosing the colours, in the settings and in the setup, and a picture of the home page that wears them.

use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, linear_color_stop, linear_gradient, px, rgb};
use ui::theme::{Type, theme};
use ui::{Scheme, art, icon, night, night::film};

use super::Screen;
use crate::i18n::tr;
use crate::live::look::{line, logo, pills, press};
use crate::menu::WIDE;
use crate::settings::Mode;

/// What each side of a scheme is called where it comes from.
fn about(scheme: Scheme) -> &'static str {
    match scheme {
        Scheme::Bunker => tr("Celui d’origine", "The default"),
        Scheme::Catppuccin => tr("Mocha et Latte", "Mocha and Latte"),
        Scheme::TokyoNight => tr("Night et Day", "Night and Day"),
        Scheme::Gruvbox => tr("Sombre et clair", "Dark and Light"),
        Scheme::RosePine => tr("Main et Dawn", "Main and Dawn"),
    }
}

/// The window in small, on one side of a scheme.
fn side_in_small(scheme: Scheme, light: bool, w: f32, h: f32) -> gpui::Div {
    let p = scheme.palette(light);
    let block = |color: u32, x: f32, y: f32, wide: f32, tall: f32, round: f32| {
        div()
            .absolute()
            .left(px((w * x).round()))
            .top(px((h * y).round()))
            .w(px((w * wide).round()))
            .h(px((h * tall).round()))
            .rounded(px(round))
            .bg(rgb(color))
    };
    div()
        .absolute()
        .top_0()
        .left_0()
        .w(px(w))
        .h(px(h))
        // What holds it cuts along straight lines only.
        .rounded(px(8.))
        .bg(rgb(p.bg))
        .child(block(p.side, 0., 0., 0.22, 1., 0.).rounded_l(px(8.)))
        .child(block(p.ink, 0.06, 0.14, 0.1, 0.07, 2.))
        .child(block(p.muted, 0.06, 0.3, 0.1, 0.05, 1.))
        .child(block(p.muted, 0.06, 0.42, 0.1, 0.05, 1.))
        .child(block(p.raised, 0.3, 0.14, 0.62, 0.42, 4.))
        .child(block(p.accent, 0.35, 0.4, 0.17, 0.09, 2.))
        .child(block(p.control, 0.3, 0.66, 0.18, 0.22, 3.))
        .child(block(p.control, 0.52, 0.66, 0.18, 0.22, 3.))
        .child(block(p.live, 0.74, 0.66, 0.18, 0.22, 3.))
}

impl Screen {
    /// The whole scheme in small: the side that shows, or both when it follows the desktop.
    fn in_small(&self, scheme: Scheme, w: f32, h: f32) -> impl IntoElement + use<> {
        // Inside the border.
        let (w, h) = (w - 2., h - 2.);
        let auto = self.settings.mode == Mode::Auto;
        let light = self.settings.is_light(self.daylight);
        let other = auto.then(|| {
            div()
                .absolute()
                .top_0()
                .left(px(w / 2.))
                .w(px(w / 2.))
                .h(px(h))
                .overflow_hidden()
                .child(side_in_small(scheme, true, w, h).left(px(-w / 2.)))
        });
        div()
            .relative()
            .flex_none()
            .w(px(w + 2.))
            .h(px(h + 2.))
            .rounded(px(9.))
            .overflow_hidden()
            .border_1()
            .border_color(night::control())
            .child(side_in_small(scheme, light && !auto, w, h))
            .children(other)
    }

    fn mode_pills(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let screen = cx.entity().downgrade();
        let items = [("mode-auto", "Auto"), ("mode-dark", tr("Sombre", "Dark")), ("mode-light", tr("Clair", "Light"))];
        let at = Mode::ALL.iter().position(|m| *m == self.settings.mode).unwrap_or(1);
        pills(&items, at, night::raised(), window, cx, move |k, window, cx| {
            _ = screen.update(cx, |this, cx| this.set(|s| s.mode = Mode::ALL[k.min(2)], window, cx));
        })
    }

    /// What Auto does now.
    fn mode_note(&self) -> Option<&'static str> {
        (self.settings.mode == Mode::Auto).then_some(match self.daylight {
            true => tr("Suit ton PC, qui est en clair.", "Follows your PC. It is set to light now."),
            false => tr("Suit ton PC, qui est en sombre.", "Follows your PC. It is set to dark now."),
        })
    }

    fn scheme_button(&self, scheme: Scheme, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let on = self.settings.scheme() == scheme;
        press(SharedString::from(format!("scheme-{}", scheme.id())), scheme.name())
            .aria_selected(on)
            .border_2()
            .border_color(if on { night::accent() } else { gpui::rgba(0) })
            .when(on, |d| d.bg(night::raised()))
            .hover(|s| s.bg(night::raised()))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.set(|s| s.scheme = scheme.id().to_owned(), window, cx);
            }))
    }

    /// In the settings: the sides, then the schemes next to each other.
    pub(super) fn theme_choice(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let columns = if width >= 700. { 5. } else { 3. };
        let each = ((width - 2. * 14. - (columns - 1.) * 8.) / columns).floor();
        let schemes = Scheme::ALL.map(|scheme| {
            let on = self.settings.scheme() == scheme;
            self.scheme_button(scheme, cx)
                .w(px(each))
                .p(px(6.))
                .pb(px(9.))
                .rounded(px(14.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(self.in_small(scheme, each - 16., ((each - 16.) * 0.58).round()))
                .child(
                    div()
                        .px(px(4.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .medium(14.)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(night::ink())
                        .child(scheme.name())
                        .children(on.then(|| icon("check", 16., night::accent()))),
                )
        });
        div()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(px(16.))
            .bg(night::card())
            .child(div().max_w(px(420.)).child(self.mode_pills(window, cx)))
            .children(self.mode_note().map(|note| div().body(13.5).text_color(night::muted()).child(note)))
            .child(div().flex().flex_wrap().gap(px(8.)).children(schemes))
    }

    /// In the setup: one scheme under the other.
    pub(super) fn theme_list(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let schemes = Scheme::ALL.map(|scheme| {
            let on = self.settings.scheme() == scheme;
            self.scheme_button(scheme, cx)
                .w_full()
                .h(px(72.))
                .pl(px(8.))
                .pr(px(16.))
                .rounded(px(15.))
                .flex()
                .items_center()
                .gap(px(16.))
                .child(self.in_small(scheme, 88., 50.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .medium(15.)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(night::ink())
                                .child(scheme.name()),
                        )
                        .child(div().body(13.5).text_color(night::muted()).child(about(scheme))),
                )
                .children(on.then(|| icon("check", 20., night::accent())))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(self.mode_pills(window, cx))
            .children(self.mode_note().map(|note| div().px(px(4.)).body(13.5).text_color(night::muted()).child(note)))
            .child(div().h(px(2.)))
            .children(schemes)
    }

    // ---- a picture of the home page ------------------------------------------------------

    /// The home page as it is now, or will be: what is not there yet is only an outline. Nothing in it can be pressed.
    pub(super) fn sketch(&self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        const PAD: f32 = 24.;
        const NOW: f32 = 280.;
        const HERO: f32 = 330.;
        let item = |glyph, name: &'static str, on: bool| {
            let color = if on { night::ink() } else { night::muted() };
            div()
                .h(px(42.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(13.))
                .rounded(px(11.))
                .when(on, |d| d.bg(night::raised()))
                .child(icon(glyph, 20., color))
                .child(div().medium(14.5).text_color(color).child(name))
        };
        let side = div()
            .w(px(WIDE - 30.))
            .h_full()
            .flex_none()
            .py(px(20.))
            .px(px(12.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .bg(night::side())
            .border_r_1()
            .border_color(night::line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(8.))
                    .mb(px(18.))
                    .child(icon("logo", 28., night::ink()))
                    .child(div().heading(21., "Geist T25").text_color(night::ink()).child(crate::NAME)),
            )
            .child(item("home", tr("Accueil", "Home"), true))
            .child(item("film", tr("Films", "Movies"), false))
            .child(item("tv", tr("Séries", "Shows"), false))
            .child(item("live", tr("Direct", "Live TV"), false))
            .child(item("cup", "Sport", false))
            .child(div().h(px(1.)).my(px(10.)).mx(px(12.)).bg(night::line()))
            .child(item("calendar", tr("Calendrier", "Calendar"), false))
            .child(item("stack", "Collections", false))
            .child(item("inbox", tr("Demandes", "Requests"), false))
            .child(item("gear", tr("Réglages", "Settings"), false));
        let room = w - (WIDE - 30.) - 2. * PAD;
        let top = div()
            .flex_none()
            .h(px(HERO))
            .flex()
            .gap(px(16.))
            .child(div().w(px(room - NOW - 16.)).h_full().child(self.sketched_hero(window, cx)))
            .child(
                div()
                    .w(px(NOW))
                    .h_full()
                    .p(px(18.))
                    .rounded(px(18.))
                    .overflow_hidden()
                    .bg(night::card())
                    .flex()
                    .flex_col()
                    .gap(px(15.))
                    .child(div().heading(17., "Geist T18").text_color(night::ink()).child(tr("En ce moment", "On now")))
                    .children(self.sketched_channels(4, false, window, cx)),
            );
        let scene = ((room - 3. * 16.) / 4.).floor();
        let scenes = (0..4).map(|k| self.sketched_scene(k, scene, window, cx));
        let scenes: Vec<_> = scenes.collect();
        let wide = ((room - 5. * 14.) / 6.).floor();
        let posters = (0..6).map(|k| {
            let title = self.home.recent.get(k).and_then(|t| self.library.titles.get(*t));
            let image = title.and_then(|t| t.poster.as_ref());
            let (dw, dh) = super::posters::DECODED;
            let image = image.and_then(|a| art::get(a, dw, dh, window, cx));
            let place = div().w(px(wide)).h(px(wide * 1.5)).flex_none();
            match image {
                Some(image) => place.child(art::cover(Some(image), 12., &theme(cx))),
                None => place.rounded(px(12.)).bg(night::raised()),
            }
        });
        let posters: Vec<_> = posters.collect();
        let head = |name| div().mb(px(12.)).heading(18., "Geist T18").text_color(night::ink()).child(name);
        div()
            .w(px(w))
            .h(px(h))
            .flex()
            .overflow_hidden()
            .bg(night::bg())
            .text_color(night::ink())
            .child(side)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(PAD))
                    .py(px(22.))
                    .flex()
                    .flex_col()
                    .gap(px(24.))
                    .child(top)
                    .child(
                        div()
                            .flex_none()
                            .child(head(tr("Reprendre", "Continue watching")))
                            .child(div().flex().gap(px(16.)).children(scenes)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .child(head(tr("Ajoutés récemment", "Recently added")))
                            .child(div().flex().gap(px(14.)).children(posters)),
                    ),
            )
            .into_any_element()
    }

    fn sketched_hero(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = ui::frame::view(window);
        let film = self.hero().map(|k| &self.library.titles[k]);
        let image = film.and_then(|f| f.backdrop.as_ref());
        let image = image.and_then(|a| art::get(a, view.width.into(), view.height.into(), window, cx));
        let Some((film, image)) = film.zip(image) else {
            return div()
                .size_full()
                .p(px(26.))
                .rounded(px(18.))
                .bg(night::card())
                .flex()
                .flex_col()
                .justify_end()
                .gap(px(12.))
                .child(bar(240., 26., 8.))
                .child(bar(150., 11., 6.))
                .child(bar(110., 38., 11.))
                .into_any_element();
        };
        let shade =
            linear_gradient(0., linear_color_stop(film::shade(0.85), 0.), linear_color_stop(film::shade(0.), 0.75));
        div()
            .size_full()
            .relative()
            .child(art::cover(Some(image), 18., &theme(cx)))
            .child(div().absolute().inset_0().rounded(px(18.)).bg(shade))
            .child(
                div()
                    .absolute()
                    .left(px(26.))
                    .right(px(26.))
                    .bottom(px(26.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(div().heading(32., "Geist T30").text_color(film::ink()).truncate().child(film.title.clone()))
                    .child(
                        div()
                            .w(px(110.))
                            .h(px(38.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(8.))
                            .rounded(px(11.))
                            .bg(film::ink())
                            .medium(14.)
                            .text_color(film::bg())
                            .child(icon("play", 16., film::bg()))
                            .child(tr("Regarder", "Play")),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn sketched_scene(&self, k: usize, w: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let film = self.home.resume.get(k).and_then(|t| self.library.titles.get(*t));
        let image = film.and_then(|f| f.backdrop.as_ref()).and_then(|a| art::get(a, 640., 360., window, cx));
        let tall = (w * 9. / 16.).round();
        let picture = div().relative().w(px(w)).h(px(tall));
        let (picture, share) = match (image, film) {
            (Some(image), Some(film)) => (picture.child(art::cover(Some(image), 13., &theme(cx))), film.progress),
            _ => (picture.rounded(px(13.)).bg(night::raised()), 0.),
        };
        let run = div().absolute().left(px(10.)).right(px(10.)).bottom(px(9.)).child(line(
            share,
            3.,
            film::track(),
            film::ink(),
        ));
        let name = film.map(|f| {
            div().mt(px(8.)).medium(14.).text_color(night::ink()).truncate().child(f.title.clone()).into_any_element()
        });
        let name = name.unwrap_or_else(|| {
            div().mt(px(12.)).child(bar(w * 0.6, 10., 5.)).child(bar(w * 0.4, 9., 5.).mt(px(8.))).into_any_element()
        });
        div().flex_none().w(px(w)).child(picture.when(share > 0., |d| d.child(run))).child(name).into_any_element()
    }

    /// Channels and what they show. Without any, an outline, or made-up ones when they are an `example`.
    pub(super) fn sketched_channels(
        &self,
        count: usize,
        example: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let lines = self.front.airing.as_ref().map(|airing| airing.read(cx).glimpse()).unwrap_or_default();
        let box_of = |inside: Option<AnyElement>| {
            div()
                .w(px(50.))
                .h(px(44.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(11.))
                .bg(night::raised())
                .children(inside)
        };
        let row = |inside: AnyElement, title: SharedString, below: SharedString, share: f32| {
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .child(box_of(Some(inside)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().medium(14.5).text_color(night::ink()).truncate().child(title))
                        .child(div().body(13.).text_color(night::muted()).truncate().child(below))
                        .child(div().pt(px(5.)).child(line(share, 3., night::control(), night::ink()))),
                )
                .into_any_element()
        };
        if !lines.is_empty() {
            let rows = lines.into_iter().take(count).map(|(title, below, art, share)| {
                let picture = logo(art.as_ref(), 40., 32., window, cx);
                let inside = picture.unwrap_or_else(|| icon("live", 20., night::faint()).into_any_element());
                row(inside, title, below, share)
            });
            return rows.collect();
        }
        if example {
            let made_up = [
                ("cup", "Northport v Eastvale", tr("38 min restantes, Ridge Sport", "38 min left, Ridge Sport"), 0.68),
                (
                    "live",
                    "Mill Town v Lakeshore",
                    tr("1 h 08 restantes, Court Side", "1 h 8 min left, Court Side"),
                    0.55,
                ),
                ("film", "The Long Harbour", tr("24 min restantes, Lantern Films", "24 min left, Lantern Films"), 0.58),
                ("tv", "How It Was Drawn", tr("8 min restantes, Lantern Two", "8 min left, Lantern Two"), 0.74),
            ];
            let rows = made_up.into_iter().take(count).map(|(glyph, title, below, share)| {
                row(icon(glyph, 22., night::muted()).into_any_element(), title.into(), below.into(), share)
            });
            return rows.collect();
        }
        let outline = (0..count).map(|_| {
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .child(box_of(None))
                .child(div().flex_1().child(bar(150., 10., 5.)).child(bar(100., 9., 5.).mt(px(8.))))
                .into_any_element()
        });
        outline.collect()
    }
}

/// Where words will be.
pub(super) fn bar(w: f32, h: f32, round: f32) -> gpui::Div {
    div().w(px(w)).h(px(h)).flex_none().rounded(px(round)).bg(night::raised())
}
