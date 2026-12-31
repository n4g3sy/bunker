//! What the user thinks of a title: five stars, by halves.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, ElementId, IntoElement, MouseButton, SharedString, Window, div, px};

use crate::controls::icon;
use crate::theme::{alpha, over, theme};

const SIZE: f32 = 20.;
const STEP: f32 = 24.;

type OnRate = Rc<dyn Fn(u8, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Stars {
    id: SharedString,
    name: SharedString,
    /// From 1 to 10, 0 for none.
    value: u8,
    over: bool,
    disabled: bool,
    on_rate: OnRate,
}

impl Stars {
    /// `on_rate` is given 0 when the user takes the rating back, by clicking on it again.
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        value: u8,
        on_rate: impl Fn(u8, &mut Window, &mut App) + 'static,
    ) -> Self {
        let on_rate = Rc::new(on_rate);
        Self { id: id.into(), name: name.into(), value: value.min(10), over: false, disabled: false, on_rate }
    }

    /// On the picture: the same in both themes.
    pub fn over_picture(mut self) -> Self {
        self.over = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for Stars {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = theme(cx);
        let (full, empty) = if self.over { (over::text(), over::track()) } else { (t.fg, t.tile) };
        let pointed = window.use_keyed_state(ElementId::from(self.id.clone()), cx, |_, _| 0_u8);
        let value = self.value;
        let shown = match *pointed.read(cx) {
            0 => value,
            pointed => pointed,
        };
        let left = pointed.clone();
        let (by_key, disabled) = (self.on_rate.clone(), self.disabled);
        let keys = move |event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut App| {
            let to = match event.keystroke.key.as_str() {
                "left" => value.saturating_sub(1),
                "right" => (value + 1).min(10),
                _ => return,
            };
            cx.stop_propagation();
            if to != value && !disabled {
                by_key(to, window, cx);
            }
        };
        div()
            .id(self.id.clone())
            .debug_selector(|| self.id.to_string())
            .role(gpui::accesskit::Role::Slider)
            .aria_label(self.name)
            .tab_index(0)
            .on_key_down(keys)
            .rounded(px(STEP / 4.))
            .focus_visible(|s| s.bg(alpha(full, 0.14)))
            .relative()
            .flex_none()
            .w(px(5. * STEP))
            .h(px(STEP))
            .when(self.disabled, |d| d.opacity(0.4))
            .on_hover(move |on, _, cx| {
                if !on {
                    left.update(cx, |pointed, cx| {
                        *pointed = 0;
                        cx.notify();
                    });
                }
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children((0..5_u8).map(|k| {
                let lit = (f32::from(shown) / 2. - f32::from(k)).clamp(0., 1.);
                let star = |color| icon("star", SIZE, color).absolute().top(px(2.)).left_0();
                div().absolute().top_0().left(px(f32::from(k) * STEP)).size(px(STEP)).child(star(empty)).when(
                    lit > 0.,
                    |d| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .h_full()
                                .w(px(SIZE * lit))
                                .overflow_hidden()
                                .child(star(full)),
                        )
                    },
                )
            }))
            .when(!self.disabled, |d| {
                d.children((1..=10_u8).map(|half| {
                    let (pointed, on_rate) = (pointed.clone(), self.on_rate.clone());
                    let id = format!("{}-{half}", self.id);
                    div()
                        .id(SharedString::from(id.clone()))
                        .debug_selector(|| id)
                        .absolute()
                        .top_0()
                        .left(px(f32::from(half - 1) * STEP / 2.))
                        .w(px(STEP / 2.))
                        .h_full()
                        .cursor_pointer()
                        .on_mouse_move(move |_, _, cx| {
                            pointed.update(cx, |pointed, cx| {
                                if *pointed != half {
                                    *pointed = half;
                                    cx.notify();
                                }
                            });
                        })
                        .on_click(move |_, window, cx| on_rate(if half == value { 0 } else { half }, window, cx))
                }))
            })
    }
}
