//! The main menu of the new design, on the left: with its words beside the pages, or only its icons next to channels.

use gpui::prelude::*;
use gpui::{AnyElement, App, FontWeight, Global, Rgba, Window, div, px};
use library::Section;
use ui::theme::Type;
use ui::{icon, night};

use crate::i18n::tr;
use crate::live::look::press;
use crate::state::Page;
use crate::update::Update;

/// Width with the words, and without.
pub const WIDE: f32 = 228.;
pub const NARROW: f32 = 72.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum To {
    Page(Page),
    Live,
    Sport,
}

/// What the last line says of the server.
pub struct Server {
    pub text: &'static str,
    pub color: Rgba,
}

type Item = (&'static str, To, &'static str, (&'static str, &'static str));

/// Selector, page, icon, and the name in French and in English.
const PLACES: [Item; 6] = [
    ("go-home", To::Page(Page::Home), "home", ("Accueil", "Home")),
    ("go-movies", To::Page(Page::Films), "film", ("Films", "Movies")),
    ("go-shows", To::Page(Page::Series), "tv", ("Séries", "Shows")),
    ("go-anime", To::Page(Page::Anime), "anime", ("Animés", "Anime")),
    ("go-live", To::Live, "live", ("Direct", "Live TV")),
    ("go-sport", To::Sport, "cup", ("Sport", "Sport")),
];
const OTHERS: [Item; 4] = [
    ("go-calendar", To::Page(Page::Calendar), "calendar", ("Calendrier", "Calendar")),
    ("go-collections", To::Page(Page::Collections), "stack", ("Collections", "Collections")),
    ("go-requests", To::Page(Page::Requests), "inbox", ("Demandes", "Requests")),
    ("go-settings", To::Page(Page::Settings), "gear", ("Réglages", "Settings")),
];

/// The sections of the library there are.
#[derive(Clone, PartialEq)]
pub struct Sections(pub Vec<Section>);

impl Global for Sections {}

impl Sections {
    /// Whether a page has something to show, or may have.
    pub fn has(page: Page, cx: &App) -> bool {
        let shown = |section| match cx.try_global::<Self>() {
            Some(Self(all)) => all.contains(&section),
            None => section != Section::Anime,
        };
        page.section().is_none_or(shown)
    }
}

pub fn menu(
    here: To,
    wide: bool,
    server: Option<Server>,
    go: impl Fn(To, &mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> AnyElement {
    let item = |(id, to, glyph, (fr, en)): Item| {
        let on = to == here;
        let color = if on { night::ink() } else { night::muted() };
        let go = go.clone();
        press(id, tr(fr, en))
            .h(px(46.))
            .flex()
            .items_center()
            .rounded(px(12.))
            .when(on, |d| d.bg(night::raised()))
            .hover(|s| s.bg(night::raised()))
            .when(wide, |d| d.w_full().px(px(14.)).gap(px(15.)))
            .when(!wide, |d| d.w(px(48.)).justify_center())
            .relative()
            .child(icon(glyph, if wide { 21. } else { 22. }, color))
            .when(wide, |d| {
                let weight = if on { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM };
                d.child(div().body(15.5).font_weight(weight).text_color(color).child(tr(fr, en)))
            })
            // A newer version is out: the settings say which.
            .when(id == "go-settings" && Update::is_out(cx), |d| {
                let dot = div().debug_selector(|| "update-dot".into()).size(px(8.)).rounded_full().bg(night::accent());
                d.child(if wide { dot.ml_auto() } else { dot.absolute().top(px(9.)).right(px(9.)) })
            })
            .when(!on, |d| d.on_click(move |_, window, cx| go(to, window, cx)))
    };
    let places = PLACES.into_iter().filter(|(_, to, ..)| !matches!(to, To::Page(page) if !Sections::has(*page, cx)));
    let mark = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(11.))
        .mb(px(22.))
        .when(wide, |d| d.pl(px(10.)))
        .child(icon("logo", 34., night::ink()))
        .when(wide, |d| d.child(div().heading(25., "Geist T25").text_color(night::ink()).child(crate::NAME)));
    div()
        .id("menu")
        .w(px(if wide { WIDE } else { NARROW }))
        .h_full()
        .flex_none()
        .py(px(18.))
        .when(wide, |d| d.px(px(14.)))
        .flex()
        .flex_col()
        .when(!wide, |d| d.items_center())
        .gap(px(4.))
        .overflow_y_scroll()
        .bg(night::side())
        .border_r_1()
        .border_color(night::line())
        .child(mark)
        .children(places.map(&item).collect::<Vec<_>>())
        .child(
            div()
                .flex_none()
                .h(px(1.))
                .my(px(12.))
                .bg(night::line())
                .when(wide, |d| d.mx(px(14.)))
                .when(!wide, |d| d.w(px(28.))),
        )
        .children(OTHERS.map(&item))
        .child(div().flex_1())
        .children(server.filter(|_| wide).map(|server| {
            div()
                .flex_none()
                .pl(px(14.))
                .pt(px(12.))
                .flex()
                .items_center()
                .gap(px(9.))
                .body(13.)
                .text_color(night::muted())
                .child(div().size(px(8.)).rounded_full().bg(server.color))
                .child(server.text)
        }))
        .into_any_element()
}
