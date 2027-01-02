//! The frame of the window where the desktop draws none, as on GNOME: a title bar to move it, its buttons, and edges to
//! size it. Everywhere else, and in full screen, there is only the page.

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, CursorStyle, Decorations, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point,
    ResizeEdge, Size, Tiling, Window, WindowButton, WindowButtonLayout, div, linear_color_stop, linear_gradient, px,
};
use ui::frame::BAR;
use ui::night;
use ui::theme::Type;

use super::Screen;
use crate::i18n::tr;

/// How far from its edges the window is taken to be sized.
const GRIP: f32 = 6.;
/// The corners are wider: they are harder to find.
const CORNER: f32 = 14.;
const BUTTON: f32 = 26.;
const SHADOW: f32 = 14.;

/// The page, in the frame when that is for Bunker to draw.
pub(super) fn around(page: AnyElement, window: &mut Window, cx: &mut Context<Screen>) -> AnyElement {
    let Decorations::Client { tiling } = window.window_decorations() else { return page };
    if !ui::frame::is_ours(window) {
        return page;
    }
    let whole = tiling == Tiling::tiled();
    div()
        .size_full()
        .relative()
        .flex()
        .flex_col()
        .bg(night::bg())
        .child(bar(window, cx))
        .child(div().relative().flex_1().min_h_0().w_full().overflow_hidden().child(page).child(shadow()))
        // Nothing else tells a dark window from a dark one behind it.
        .children((!whole).then(|| div().absolute().inset_0().border_1().border_color(night::line())))
        .children(grips(window.viewport_size(), tiling))
        .into_any_element()
}

/// Of the bar on the page, so that what starts under it does not look cut. Two ramps, one short and one long: a single
/// one ends in a line.
fn shadow() -> impl IntoElement {
    let dark = if night::worn().light { 0.07 } else { 0.32 };
    let ramp = |high: f32| {
        let from = linear_color_stop(gpui::black().opacity(dark), 0.);
        let to = linear_color_stop(gpui::black().opacity(0.), 1.);
        div().absolute().top_0().left_0().w_full().h(px(high)).bg(linear_gradient(180., from, to))
    };
    div().absolute().top_0().left_0().w_full().h(px(SHADOW)).child(ramp(SHADOW)).child(ramp(SHADOW / 2.))
}

fn bar(window: &mut Window, cx: &mut Context<Screen>) -> impl IntoElement + use<> {
    // Where the button went down on the bar.
    let held = window.use_keyed_state("titlebar-held", cx, |_, _| None::<Point<Pixels>>);
    let (down, moved, up) = (held.clone(), held.clone(), held);
    let layout = cx.button_layout().unwrap_or_else(WindowButtonLayout::linux_default);
    let side = |buttons: [Option<WindowButton>; 3], window: &Window, cx: &mut Context<Screen>| {
        let buttons = buttons.into_iter().flatten().filter_map(|which| button(which, window, cx));
        div().flex().items_center().gap(px(6.)).children(buttons.collect::<Vec<_>>())
    };
    let (left, right) = (side(layout.left, window, cx), side(layout.right, window, cx));
    div()
        .id("titlebar")
        .debug_selector(|| "titlebar".into())
        .relative()
        .flex_none()
        .w_full()
        .h(px(BAR))
        // A step above the page.
        .bg(night::card())
        .border_b_1()
        .border_color(night::line())
        .px(px(8.))
        .flex()
        .items_center()
        .justify_between()
        .on_mouse_down(MouseButton::Left, move |event: &MouseDownEvent, window, cx| {
            // The second click of a double one.
            let second = event.click_count == 2;
            down.update(cx, |held, _| *held = (!second).then_some(event.position));
            if second {
                window.zoom_window();
            }
        })
        // Not before it moves: the desktop keeps the pointer from then on, and there would be no double click.
        .on_mouse_move(move |event: &MouseMoveEvent, window, cx| {
            let Some(from) = *moved.read(cx) else { return };
            if event.pressed_button != Some(MouseButton::Left) {
                moved.update(cx, |held, _| *held = None);
            } else if event.position != from {
                moved.update(cx, |held, _| *held = None);
                window.start_window_move();
            }
        })
        .capture_any_mouse_up(move |_, _, cx| up.update(cx, |held, _| *held = None))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, event: &MouseDownEvent, window, _| {
                // The desktop counts before the size of the interface.
                let zoom = this.settings.zoom();
                window.show_window_menu(event.position.map(|side| side * zoom));
            }),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .medium(13.)
                .text_color(night::muted())
                .child(crate::NAME),
        )
        .child(left)
        .child(right)
}

fn button(which: WindowButton, window: &Window, cx: &mut Context<Screen>) -> Option<AnyElement> {
    let can = window.window_controls();
    let (id, name, glyph) = match which {
        WindowButton::Minimize if can.minimize => ("window-minimise", tr("Réduire", "Minimise"), "minus"),
        WindowButton::Maximize if can.maximize && window.is_maximized() => {
            ("window-maximise", tr("Restaurer", "Restore"), "squares")
        }
        WindowButton::Maximize if can.maximize => ("window-maximise", tr("Agrandir", "Maximise"), "square"),
        WindowButton::Close => ("window-close", tr("Fermer", "Close"), "close"),
        _ => return None,
    };
    // It never has the keyboard: the page keeps it.
    let button = div()
        .id(id)
        .debug_selector(|| id.into())
        .role(gpui::accesskit::Role::Button)
        .aria_label(name)
        .flex_none()
        .size(px(BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .bg(night::raised())
        .hover(|s| s.bg(night::control()))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(ui::icon(glyph, 16., night::ink()));
    let act = cx.listener(move |this: &mut Screen, _, window, cx| match which {
        WindowButton::Minimize => window.minimize_window(),
        WindowButton::Maximize => window.zoom_window(),
        WindowButton::Close => {
            this.end_film(cx);
            window.remove_window();
        }
    });
    Some(button.on_click(act).into_any_element())
}

/// The edges that are free, to size the window.
fn grips(view: Size<Pixels>, tiling: Tiling) -> Vec<AnyElement> {
    let (w, h) = (f32::from(view.width), f32::from(view.height));
    let (left, right, top, bottom) = (!tiling.left, !tiling.right, !tiling.top, !tiling.bottom);
    let (across, along) = (w - 2. * CORNER, h - 2. * CORNER);
    let all = [
        (left, ResizeEdge::Left, [0., CORNER, GRIP, along], CursorStyle::ResizeLeftRight),
        (right, ResizeEdge::Right, [w - GRIP, CORNER, GRIP, along], CursorStyle::ResizeLeftRight),
        (top, ResizeEdge::Top, [CORNER, 0., across, GRIP], CursorStyle::ResizeUpDown),
        (bottom, ResizeEdge::Bottom, [CORNER, h - GRIP, across, GRIP], CursorStyle::ResizeUpDown),
    ];
    // A corner is two strips, so that what is next to it can still be pressed.
    let corners = [
        (top && left, ResizeEdge::TopLeft, (0., 0.), CursorStyle::ResizeUpLeftDownRight),
        (bottom && right, ResizeEdge::BottomRight, (w, h), CursorStyle::ResizeUpLeftDownRight),
        (top && right, ResizeEdge::TopRight, (w, 0.), CursorStyle::ResizeUpRightDownLeft),
        (bottom && left, ResizeEdge::BottomLeft, (0., h), CursorStyle::ResizeUpRightDownLeft),
    ];
    let corners = corners.into_iter().flat_map(|(free, edge, (x, y), cursor)| {
        let at = |x: f32, y: f32, wide: f32, high: f32| [x.min(w - wide), y.min(h - high), wide, high];
        [(free, edge, at(x, y, CORNER, GRIP), cursor), (free, edge, at(x, y, GRIP, CORNER), cursor)]
    });
    let strip = |(_, edge, [x, y, w, h], cursor): (bool, ResizeEdge, [f32; 4], CursorStyle)| {
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .occlude()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(edge);
            })
            .into_any_element()
    };
    all.into_iter().chain(corners).filter(|(free, ..)| *free).map(strip).collect()
}
