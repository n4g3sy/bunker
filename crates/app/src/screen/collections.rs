//! The collections, those of the server then those the library makes, and the titles of the one that is open.

use gpui::prelude::*;
use gpui::{AnyElement, Context, FontWeight, Window, div, px};
use ui::theme::{Type, theme};
use ui::{art, night};

use super::Screen;
use super::front::{EDGE, Shown};
use super::posters::DECODED;
use crate::i18n::{count, tr};
use crate::live::look::{press, square};
use crate::state::Page;

/// The least width of a card, its height, and the room between two.
const CARD: (f32, f32) = (270., 236.);
const GAP: f32 = 18.;
const PICTURES: usize = 3;
const PICTURE_GAP: f32 = 8.;
const PICTURE_H: f32 = 142.;
const HEADING: f32 = 58.;
/// Over the headings: the name of the page.
const HEAD: f32 = 52.;

impl Screen {
    /// The titles of the open collection.
    pub(super) fn refresh_shelf(&mut self) {
        let open = self.state.collection.and_then(|k| self.home.collections.get(k));
        self.state.shelf = open.map(|c| c.titles.clone()).unwrap_or_default();
        if open.is_none() {
            self.state.collection = None;
        }
    }

    pub(super) fn open_collection(&mut self, k: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.page != Page::Collections || self.titled() {
            self.go(Page::Collections, window, cx);
        }
        self.state.collection = Some(k);
        self.front_top();
        self.changed(cx);
    }

    /// Back to all of them, on the one that was open.
    pub(super) fn leave_collection(&mut self, cx: &mut Context<Self>) {
        let Some(k) = self.state.collection.take() else { return };
        self.stand_on(Some(("collection", k)));
        self.changed(cx);
    }

    pub(super) fn collections_front(&self, room: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let columns = (((room + GAP) / (CARD.0 + GAP)) as usize).max(1);
        let width = ((room + GAP) / columns as f32 - GAP).floor();
        let shown = Shown::new(&self.front.shelves, window);
        let all = &self.home.collections;
        let mut page = div().w(px(room)).flex().flex_col().child(
            div()
                .h(px(HEAD))
                .pt(px(8.))
                .heading(28., "Geist T25")
                .text_color(night::ink())
                .child(tr("Collections", "Collections")),
        );
        let mut top = HEAD;
        for (server, name) in [
            (true, tr("De ton serveur Silo", "From your Silo server")),
            (false, tr("D’après ta bibliothèque", "Made from your library")),
        ] {
            let ours: Vec<usize> = (0..all.len()).filter(|k| all[*k].server == server).collect();
            if server && !self.settings.server_collections {
                continue;
            }
            page = page
                .child(div().h(px(HEADING)).pt(px(18.)).heading(20., "Geist T18").text_color(night::ink()).child(name));
            top += HEADING;
            if ours.is_empty() {
                let text = tr(
                    "Les collections faites sur ton serveur Silo apparaissent ici.",
                    "Collections made on your Silo server show here.",
                );
                page = page.child(div().h(px(40.)).body(15.).text_color(night::muted()).child(text));
                top += 40.;
                continue;
            }
            for line in ours.chunks(columns) {
                let near = shown.near(top, CARD.1);
                let cards = line.iter().map(|&k| self.collection_card(k, width, window, cx));
                let cards: Vec<_> = if near { cards.collect() } else { Vec::new() };
                page = page.child(div().flex_none().h(px(CARD.1 + GAP)).flex().gap(px(GAP)).children(cards));
                top += CARD.1 + GAP;
            }
        }
        div()
            .id("collections")
            .track_scroll(&self.front.shelves)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(EDGE))
            .pb(px(40.))
            .child(page)
            .into_any_element()
    }

    fn collection_card(&self, k: usize, width: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.home.collections[k];
        let wide = ((width - 28. - (PICTURES - 1) as f32 * PICTURE_GAP) / PICTURES as f32).floor();
        let with = c.titles.iter().filter_map(|t| self.library.titles.get(*t)?.poster.as_ref());
        let mut pictures: Vec<_> = with.take(PICTURES).map(Some).collect();
        pictures.resize(PICTURES, None);
        let pictures = pictures.into_iter().map(|a| {
            let place = div().flex_none().w(px(wide)).h(px(PICTURE_H));
            match a {
                Some(a) => place.child(art::cover(art::get(a, DECODED.0, DECODED.1, window, cx), 10., &theme(cx))),
                None => place.rounded(px(10.)).bg(night::raised()),
            }
        });
        let pictures: Vec<_> = pictures.collect();
        let open =
            move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| this.open_collection(k, window, cx);
        let about = match c.titles.len() {
            0 => tr("Les titres que tu gardes viennent ici", "Titles you save show here").to_owned(),
            n => count(n, ("titre", "title"), ("titres", "titles")),
        };
        press(("collection", k), c.name.clone())
            .relative()
            .w(px(width))
            .h(px(CARD.1))
            .p(px(14.))
            .flex()
            .flex_col()
            .rounded(px(18.))
            .bg(night::card())
            .hover(|s| s.bg(night::raised()))
            .child(div().flex().gap(px(PICTURE_GAP)).children(pictures))
            .child(
                div()
                    .mt(px(14.))
                    .medium(16.)
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .text_color(night::ink())
                    .child(c.name.clone()),
            )
            .child(div().mt(px(2.)).body(13.5).text_color(night::muted()).truncate().child(about))
            .child(self.spot(("collection", k), 18., None, cx, open))
            .on_click(cx.listener(move |this, _, window, cx| open(this, window, cx)))
            .into_any_element()
    }

    /// Over the titles of a collection.
    pub(super) fn collection_head(&self, found: usize, cx: &mut Context<Self>) -> AnyElement {
        let name = self.state.collection.and_then(|k| self.home.collections.get(k)).map(|c| c.name.clone());
        let back = square(
            "leave",
            tr("Toutes les collections", "All collections"),
            "left",
            42.,
            (night::card(), night::raised(), night::ink()),
        );
        div()
            .flex_none()
            .px(px(EDGE))
            .pt(px(8.))
            .pb(px(12.))
            .flex()
            .items_center()
            .gap(px(14.))
            .child(back.on_click(cx.listener(|this, _, _, cx| this.leave_collection(cx))))
            .child(div().min_w_0().truncate().heading(28., "Geist T25").child(name.unwrap_or_default()))
            .child(div().flex_none().pt(px(6.)).body(14.).text_color(night::muted()).child(count(
                found,
                ("titre", "title"),
                ("titres", "titles"),
            )))
            .into_any_element()
    }
}
