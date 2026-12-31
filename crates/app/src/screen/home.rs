//! The line of a request.

use gpui::prelude::*;
use gpui::{Context, FontWeight, Window, div, px};
use library::Art;
use ui::art;
use ui::theme::{Type, theme};

use super::Screen;
use crate::asked::Request;

const ROW: f32 = 68.;

impl Screen {
    fn row_of(&self, art: Option<&Art>, last: bool, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let t = theme(cx);
        let image = art.and_then(|a| art::get(a, 200., 300., window, cx));
        div()
            .relative()
            .flex()
            .items_center()
            .gap(px(14.))
            .h(px(ROW))
            .w_full()
            .when(!last, |d| d.border_b_1().border_color(t.line))
            .child(div().flex_none().w(px(36.)).h(px(54.)).child(art::cover(image, 6., &t)))
    }

    pub(super) fn request_row(&self, r: &Request, last: bool, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let t = theme(cx);
        self.row_of(r.art.as_ref(), last, window, cx)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().medium(14.5).text_color(t.fg).truncate().child(r.name.clone()))
                    .child(div().body(14.5).text_color(t.muted).truncate().child(r.status.clone()))
                    .children(r.done.map(|done| {
                        div()
                            .mt(px(8.))
                            .h(px(4.))
                            .w(px(240.))
                            .rounded(px(2.))
                            .bg(t.tile)
                            .child(div().h_full().w(gpui::relative(done.clamp(0., 1.))).rounded(px(2.)).bg(t.fg))
                    })),
            )
            .children(r.done.map(|done| {
                div()
                    .mono(12.5)
                    .font_weight(FontWeight::NORMAL)
                    .text_color(t.muted)
                    .child(format!("{:.0} %", done * 100.))
            }))
    }
}
