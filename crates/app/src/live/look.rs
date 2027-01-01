//! What the pages of the channels are made of.

use gpui::accesskit::Toggled;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Div, ElementId, Entity, FontWeight, MouseButton, Rgba, SharedString, Stateful, Svg, Window,
    canvas, div, px,
};
use library::Art;
use ui::anim::{use_pop, use_spring};
use ui::controls::sized;
use ui::spring::Tune;
use ui::theme::{Type, mix};
use ui::{TextField, art, icon, night};

/// How much of a button shows while it is held down.
const PRESSED: f32 = 0.8;

/// Something that is pressed, with the mouse or the keyboard.
pub fn press(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Stateful<Div> {
    let id = id.into();
    let selector = id.to_string();
    div()
        .id(id)
        .debug_selector(|| selector)
        .role(gpui::accesskit::Role::Button)
        .aria_label(name.into())
        .tab_index(0)
        .flex_none()
        .cursor_pointer()
        .active(|s| s.opacity(PRESSED))
        .focus_visible(|s| s.border_2().border_color(night::ring()))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// A square button with an icon.
pub fn square(
    id: &'static str,
    name: &'static str,
    glyph: &'static str,
    side: f32,
    (back, over, ink): (Rgba, Rgba, Rgba),
) -> Stateful<Div> {
    around(id, name, icon(glyph, 20., ink), side, (back, over))
}

/// The same around an icon of its own.
pub fn around(
    id: &'static str,
    name: &'static str,
    glyph: impl IntoElement,
    side: f32,
    (back, over): (Rgba, Rgba),
) -> Stateful<Div> {
    press(id, name)
        .size(px(side))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(12.))
        .bg(back)
        .hover(move |s| s.bg(over))
        .child(glyph)
}

/// An icon that answers when it is turned on. `id` is what it is about, not where it is drawn.
#[derive(IntoElement)]
pub struct Popping {
    id: SharedString,
    on: bool,
    glyph: Svg,
}

pub fn popping(id: impl Into<SharedString>, on: bool, glyph: Svg) -> Popping {
    Popping { id: id.into(), on, glyph }
}

impl RenderOnce for Popping {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = use_pop(self.id, self.on, window, cx);
        sized(self.glyph, size)
    }
}

/// A button with words.
pub fn action(id: &'static str, label: &'static str, main: bool) -> Stateful<Div> {
    let (back, over) = if main { (night::accent(), night::accent()) } else { (night::control(), night::raised()) };
    let ink = if main { night::on_accent() } else { night::ink() };
    press(id, label)
        .h(px(if main { 46. } else { 42. }))
        .px(px(18.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .rounded(px(12.))
        .bg(back)
        .hover(move |s| s.bg(over))
        .medium(14.5)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink)
        .child(label)
}

/// A choice between a few words that share the whole width. The light part goes from one to the other.
pub fn pills(
    items: &[(&'static str, &'static str)],
    chosen: usize,
    back: Rgba,
    window: &mut Window,
    cx: &mut App,
    on_pick: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    let part = 1. / items.len().max(1) as f32;
    let id = SharedString::from(format!("{}-at", items.first().map_or("pills", |i| i.0)));
    let at = use_spring(id, chosen as f32, Tune::PANEL, window, cx);
    let light = div().absolute().inset_0().p(px(4.)).child(
        div().relative().size_full().child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(gpui::relative(part * at))
                .w(gpui::relative(part))
                .rounded(px(10.))
                .bg(night::ink()),
        ),
    );
    let items = items.iter().enumerate().map(|(k, (id, label))| {
        let under = (1. - (at - k as f32).abs()).clamp(0., 1.);
        let pick = on_pick.clone();
        press(*id, *label)
            .role(gpui::accesskit::Role::RadioButton)
            .flex_1()
            .h(px(38.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .medium(14.)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(mix(night::muted(), night::bg(), under))
            .child(*label)
            .on_click(move |_, window, cx| pick(k, window, cx))
    });
    let items: Vec<_> = items.collect();
    div().relative().flex().p(px(4.)).rounded(px(13.)).bg(back).child(light).children(items)
}

/// A field to search with.
pub fn search(field: &Entity<TextField>, height: f32) -> Div {
    div()
        .h(px(height))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(14.))
        .rounded(px(13.))
        .bg(night::card())
        .medium(14.)
        .text_color(night::ink())
        .child(icon("search", 17., night::faint()))
        .child(div().flex_1().min_w_0().h_full().child(field.clone()))
}

/// The logo of a channel, whole, in a box. Nothing until it is there.
pub fn logo(logo: Option<&Art>, width: f32, height: f32, window: &Window, cx: &App) -> Option<AnyElement> {
    let image = art::get(logo?, width, height, window, cx)?;
    let natural = image.size(0);
    let (w, h) = (natural.width.0.max(1) as f32, natural.height.0.max(1) as f32);
    let ratio = (width / w).min(height / h);
    Some(div().w(px(w * ratio)).h(px(h * ratio)).child(art::bare(image, 0.)).into_any_element())
}

/// How far something is, on a line.
pub fn line(share: f32, height: f32, back: Rgba, full: Rgba) -> Div {
    div()
        .w_full()
        .h(px(height))
        .rounded(px(height / 2.))
        .bg(back)
        .overflow_hidden()
        .child(div().h_full().w(gpui::relative(share.clamp(0., 1.))).bg(full))
}

/// Drawn after everything else: the lists have asked for their logos by then, and decoding can start.
#[derive(IntoElement)]
pub struct Last;

impl RenderOnce for Last {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        canvas(|_, window, cx| art::end_frame(window, cx), |_, (), _, _| ()).absolute().size_0()
    }
}

/// Something that is on, off, or on for a part of it. `of` is what it is about: the lines of a list are drawn again for
/// others.
#[derive(IntoElement)]
struct Switch {
    of: SharedString,
    share: f32,
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let at = use_spring(self.of, self.share, Tune::PANEL, window, cx);
        let full = at.clamp(0., 1.);
        let knob = div().absolute().top(px(3.)).left(px(3. + 16. * at)).size(px(18.)).rounded_full();
        div()
            .relative()
            .w(px(40.))
            .h(px(24.))
            .flex_none()
            .rounded_full()
            .bg(mix(night::control(), night::accent(), full))
            .child(knob.bg(mix(night::faint(), night::on_accent(), full)))
    }
}

pub fn toggle(
    id: impl Into<ElementId>,
    of: &str,
    name: impl Into<SharedString>,
    on: impl Into<Toggled>,
) -> Stateful<Div> {
    let on = on.into();
    let share = match on {
        Toggled::False => 0.,
        Toggled::Mixed => 0.5,
        Toggled::True => 1.,
    };
    let switch = Switch { of: format!("switch-{of}").into(), share };
    press(id, name).role(gpui::accesskit::Role::Switch).aria_toggled(on).rounded_full().child(switch)
}
