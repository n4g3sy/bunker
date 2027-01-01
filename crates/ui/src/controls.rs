//! Buttons, segments, switches. Few of them, on purpose.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, CursorStyle, ElementId, FontWeight, IntoElement, MouseButton, Rgba, SharedString, Svg,
    Transformation, Window, div, px, svg,
};

use crate::anim::use_spring;
use crate::spring::Tune;
use crate::theme::{Theme, Type, mix, over, theme};
use crate::tooltip::Tip;

pub type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub fn icon(name: &'static str, size: f32, color: Rgba) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(px(size)).flex_none().text_color(color)
}

/// The same icon, drawn `scale` times as large around its middle. It takes no more room.
pub fn sized(icon: Svg, scale: f32) -> Svg {
    if scale == 1. { icon } else { icon.with_transformation(Transformation::scale(gpui::size(scale, scale))) }
}

/// How a button looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    Tile,
    /// The main action of a page.
    Primary,
    /// The main action, on the picture.
    White,
    /// Another action, on the picture.
    Dark,
    /// Over the film: only the icon until the pointer comes.
    Clear,
    /// A panel with a border, over the picture.
    Panel,
    /// In a page, next to a heading: nothing but its text until the pointer comes.
    Bare,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    look: Look,
    icon: Option<&'static str>,
    label: Option<SharedString>,
    name: Option<SharedString>,
    small: bool,
    wide: bool,
    on: bool,
    disabled: bool,
    shy: Option<SharedString>,
    tip: Option<Tip>,
    on_click: Option<OnClick>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, look: Look) -> Self {
        Self {
            id: id.into(),
            look,
            icon: None,
            label: None,
            name: None,
            small: false,
            wide: false,
            on: false,
            disabled: false,
            shy: None,
            tip: None,
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// What a screen reader says for a button without a label.
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Says its name next to it when the pointer rests, and to a screen reader.
    pub fn tip(mut self, tip: Tip) -> Self {
        self.tip = Some(tip);
        self
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// Only shows while the pointer is on its group, or while it has the keyboard.
    pub fn shy(mut self, group: impl Into<SharedString>) -> Self {
        self.shy = Some(group.into());
        self
    }

    /// As wide as its container.
    pub fn wide(mut self) -> Self {
        self.wide = true;
        self
    }

    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }

    fn colors(&self, t: &Theme) -> (Rgba, Rgba, Rgba) {
        let clear = Rgba { a: 0., ..over::hover() };
        match self.look {
            Look::Primary => (t.primary, mix(t.primary, t.bg, 0.14), t.on_primary),
            Look::Tile if self.on => (t.primary, mix(t.primary, t.bg, 0.14), t.on_primary),
            Look::Tile => (t.tile, mix(t.tile, t.fg, 0.09), t.fg),
            Look::White => (over::primary(), over::primary_hover(), over::on_primary()),
            Look::Dark if self.on => (over::primary(), over::primary_hover(), over::on_primary()),
            Look::Dark => (over::tile(), over::tile_hover(), over::text()),
            Look::Clear if self.on => (over::hover(), over::hover(), over::text()),
            Look::Clear => (clear, over::hover(), over::text()),
            Look::Panel => (t.panel, mix(t.panel, t.fg, 0.09), t.fg),
            Look::Bare => (Rgba { a: 0., ..t.tile }, t.tile, t.muted),
        }
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = theme(cx);
        let (bg, hover, fg) = self.colors(&t);
        let height = if self.small { 34. } else { 44. };
        let name = self.name.clone().or(self.label.clone()).or(self.tip.as_ref().map(Tip::name)).unwrap_or_default();
        let labelled = self.label.is_some();
        let selector = self.id.to_string();
        let button = div()
            .id(self.id.clone())
            .debug_selector(|| selector)
            .role(gpui::accesskit::Role::Button)
            .aria_label(name)
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(9.))
            .h(px(height))
            .min_w(px(height))
            .when(labelled, |d| d.px(px(if self.small { 13. } else { 18. })))
            .when(self.wide, |d| d.w_full())
            .rounded(px(if self.small { 10. } else { 12. }))
            .bg(bg)
            .when(self.look == Look::Panel, |d| d.border_1().border_color(t.line))
            .medium(if self.small { 13.5 } else { 15. })
            .text_color(fg)
            .whitespace_nowrap()
            // The ring takes its place from the margins: the button keeps its width.
            .focus_visible(|s| {
                let s = s.border_2().border_color(t.muted).opacity(1.);
                if labelled { s.px(px(if self.small { 11. } else { 16. })) } else { s }
            })
            .children(self.icon.map(|name| icon(name, 18., fg)))
            .children(self.label)
            .when_some(self.shy, |d, group| d.opacity(0.).group_hover(group, |s| s.opacity(1.)))
            .when(self.disabled, |d| d.opacity(0.4))
            .when(!self.disabled, |d| {
                d.cursor(CursorStyle::PointingHand).hover(|s| s.bg(hover)).active(|s| s.bg(hover).opacity(0.85))
            })
            // A press on a button is not the start of a drag of what is under it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(self.on_click.filter(|_| !self.disabled), |d, f| {
                d.on_click(move |event, window, cx| f(event, window, cx))
            });
        match self.tip {
            Some(tip) => tip.on(&self.id, button, window, cx),
            None => button,
        }
    }
}

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// A choice between a few words. The highlight slides from one to the other.
#[derive(IntoElement)]
pub struct Segments {
    id: SharedString,
    items: Vec<SharedString>,
    selected: usize,
    over: bool,
    on_pick: OnPick,
}

impl Segments {
    pub fn new(
        id: impl Into<SharedString>,
        items: impl IntoIterator<Item = impl Into<SharedString>>,
        selected: usize,
        on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        let items = items.into_iter().map(Into::into).collect();
        Self { id: id.into(), items, selected, over: false, on_pick: Rc::new(on_pick) }
    }

    /// In the player: always dark.
    pub fn over_film(mut self) -> Self {
        self.over = true;
        self
    }
}

/// Width of a line of text.
pub fn text_width(text: &SharedString, font: gpui::Font, size: f32, window: &Window) -> f32 {
    let run = gpui::TextRun {
        len: text.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window.text_system().shape_line(text.clone(), px(size), &[run], None).width().into()
}

impl RenderOnce for Segments {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        const PAD: f32 = 13.;
        const SIZE: f32 = 14.;
        let t = if self.over { Theme::dark() } else { theme(cx) };
        let font = gpui::Font { weight: FontWeight::MEDIUM, ..gpui::font(crate::theme::SANS) };
        let widths: Vec<f32> =
            self.items.iter().map(|text| (text_width(text, font.clone(), SIZE, window) + 2. * PAD).ceil()).collect();
        let selected = self.selected.min(self.items.len().saturating_sub(1));
        let x: f32 = widths[..selected].iter().sum();
        let id = |part: &str| SharedString::from(format!("{}-{part}", self.id));
        let x = use_spring(id("x"), x, Tune::PANEL, window, cx);
        let w = use_spring(id("w"), widths.get(selected).copied().unwrap_or(0.), Tune::PANEL, window, cx);
        let on_pick = self.on_pick;
        div()
            .id(self.id.clone())
            .relative()
            .flex()
            .flex_none()
            .p(px(3.))
            .rounded(px(12.))
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().absolute().top(px(3.)).left(px(3. + x)).w(px(w)).h(px(30.)).rounded(px(9.)).bg(t.tile))
            .children(self.items.into_iter().zip(widths).enumerate().map(|(i, (label, width))| {
                let on_pick = on_pick.clone();
                let color = if i == selected { t.fg } else { t.muted };
                div()
                    .id(("segment", i))
                    .debug_selector(|| format!("{}-{i}", self.id))
                    .role(gpui::accesskit::Role::RadioButton)
                    .aria_label(label.clone())
                    .tab_index(0)
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(width))
                    .h(px(30.))
                    .rounded(px(9.))
                    .medium(SIZE)
                    .text_color(color)
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.text_color(t.fg))
                    .focus_visible(|s| s.border_1().border_color(t.muted))
                    .child(label)
                    .on_click(move |_, window, cx| on_pick(i, window, cx))
            }))
    }
}

type OnToggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// On or off.
#[derive(IntoElement)]
pub struct Toggle {
    id: SharedString,
    name: SharedString,
    on: bool,
    over: bool,
    on_change: OnToggle,
}

impl Toggle {
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        on: bool,
        on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { id: id.into(), name: name.into(), on, over: false, on_change: Rc::new(on_change) }
    }

    /// In the player: always dark.
    pub fn over_film(mut self) -> Self {
        self.over = true;
        self
    }
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = if self.over { Theme::dark() } else { theme(cx) };
        let at =
            use_spring(SharedString::from(format!("{}-at", self.id)), self.on as u8 as f32, Tune::PANEL, window, cx);
        let shade = at.clamp(0., 1.);
        let (on, on_change) = (self.on, self.on_change);
        div()
            .id(self.id.clone())
            .debug_selector(|| self.id.to_string())
            .role(gpui::accesskit::Role::Switch)
            .aria_label(self.name)
            .tab_index(0)
            .relative()
            .flex_none()
            .w(px(46.))
            .h(px(28.))
            .rounded(px(14.))
            .bg(mix(t.tile, t.primary, shade))
            .cursor(CursorStyle::PointingHand)
            // Not a border: it would push the thumb off its place.
            .focus_visible(|s| {
                s.shadow(vec![gpui::BoxShadow {
                    color: t.muted.into(),
                    offset: gpui::point(px(0.), px(0.)),
                    blur_radius: px(0.),
                    spread_radius: px(2.),
                    inset: false,
                }])
            })
            .child(div().absolute().top(px(3.)).left(px(3. + 18. * at)).size(px(22.)).rounded(px(11.)).bg(mix(
                t.muted,
                t.on_primary,
                shade,
            )))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| on_change(!on, window, cx))
    }
}
