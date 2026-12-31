//! The control of each knob, in a menu of the player or on the settings page, and the sample of the subtitles.

use gpui::prelude::*;
use gpui::{AnyElement, Context, SharedString, Window, div, px};
use ui::anim::use_spring;
use ui::controls::text_width;
use ui::spring::Tune;
use ui::theme::{Type, over, theme};
use ui::{Button, Look, Segments, Slider, Theme, Tip, Toggle};

use super::Screen;
use crate::i18n::tr;
use crate::knob::{Edge, Kind, Knob};
use crate::settings::{OUTLINE, PAD, SHADOW, Style};

/// Between two controls of a row, and the room a value keeps so that its neighbours stay in place.
const GAP: f32 = 2.;
const VALUE_W: f32 = 72.;
const WORD_W: f32 = 96.;
const SLIDER_W: f32 = 104.;
const SWATCH: f32 = 18.;

/// Where a control is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum On {
    Film,
    Page,
}

impl Screen {
    pub(super) fn knob(&self, knob: Knob, on: On, cx: &mut Context<Self>) -> AnyElement {
        let (at, count) = (knob.get(&self.settings), knob.count());
        let film = on == On::Film;
        let screen = cx.entity().downgrade();
        let put = move |k: usize, window: &mut Window, cx: &mut gpui::App| {
            _ = screen.update(cx, |this, cx| this.set(|s| knob.set(s, k), window, cx));
        };
        let t = if film { Theme::dark() } else { theme(cx) };
        match knob.kind() {
            Kind::Words if !film => {
                let names: Vec<String> = (0..count).map(|k| knob.text(k)).collect();
                Segments::new(knob.id(), names, at, put).into_any_element()
            }
            Kind::Words => self.stepper(knob.id(), knob.text(at), WORD_W, ["left", "right"], [true; 2], on, cx, {
                move |this, up, window, cx| this.set(|s| knob.turn(s, up), window, cx)
            }),
            Kind::Steps if knob != Knob::Volume => {
                let open = [at > 0, at + 1 < count];
                self.stepper(knob.id(), knob.text(at), VALUE_W, ["minus", "plus"], open, on, cx, {
                    move |this, up, window, cx| this.set(|s| knob.turn(s, up), window, cx)
                })
            }
            Kind::Steps | Kind::Middle => {
                let last = (count - 1) as f32;
                let to = move |share: f32, window: &mut Window, cx: &mut gpui::App| {
                    put((share * last).round() as usize, window, cx);
                };
                let slider = Slider::new(knob.id(), knob.name(), at as f32 / last, to).width(SLIDER_W).steps(count - 1);
                let slider = if film { slider.over_film() } else { slider };
                let slider = if knob.kind() == Kind::Middle { slider.from_middle() } else { slider };
                let value = div().w(px(46.)).flex().justify_end().body(14.).text_color(t.muted).child(knob.text(at));
                div().flex().flex_none().items_center().child(slider).child(value).into_any_element()
            }
            Kind::Switch => {
                let toggle = Toggle::new(knob.id(), knob.name(), at > 0, move |on, window, cx| {
                    put(on as usize, window, cx);
                });
                if film { toggle.over_film() } else { toggle }.into_any_element()
            }
            Kind::Colors => {
                let swatches = over::SUBTITLES.iter().enumerate().map(|(k, color)| {
                    let put = put.clone();
                    let name = SharedString::from(knob.text(k));
                    div()
                        .id((knob.id(), k))
                        .debug_selector(|| format!("{}-{k}", knob.id()))
                        .role(gpui::accesskit::Role::RadioButton)
                        .aria_label(name)
                        .tab_index(0)
                        .size(px(SWATCH + 12.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(9.))
                        .cursor_pointer()
                        .when(k == at, |d| d.bg(t.tile))
                        .hover(|s| s.bg(t.tile))
                        .focus_visible(|s| s.border_1().border_color(t.muted))
                        .child(div().size(px(SWATCH)).rounded(px(5.)).bg(gpui::rgb(*color)))
                        .on_click(move |_, window, cx| put(k, window, cx))
                });
                div().flex().flex_none().gap(px(GAP)).children(swatches.collect::<Vec<_>>()).into_any_element()
            }
        }
    }

    /// Less, the value, more.
    #[allow(clippy::too_many_arguments, reason = "two buttons and what is between them")]
    pub(super) fn stepper(
        &self,
        id: &'static str,
        value: String,
        width: f32,
        icons: [&'static str; 2],
        open: [bool; 2],
        on: On,
        cx: &mut Context<Self>,
        turn: impl Fn(&mut Self, bool, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> AnyElement {
        let look = if on == On::Film { Look::Clear } else { Look::Tile };
        let color = if on == On::Film { over::text() } else { theme(cx).fg };
        let end = |k: usize, cx: &mut Context<Self>| {
            let turn = turn.clone();
            let name = if k == 0 { tr("Moins", "Less") } else { tr("Plus", "More") };
            let name =
                if icons[0] == "minus" { name } else { [tr("Précédent", "Previous"), tr("Suivant", "Next")][k] };
            Button::new(SharedString::from(format!("{id}-{}", ["less", "more"][k])), look)
                .small()
                .icon(icons[k])
                .name(name)
                .disabled(!open[k])
                .on_click(cx.listener(move |this, _, window, cx| {
                    // The arrows stay those of the menu.
                    if on == On::Film {
                        window.focus(&this.focus, cx);
                    }
                    turn(this, k == 1, window, cx);
                }))
        };
        let (less, more) = (end(0, cx), end(1, cx));
        let value = div().w(px(width)).flex().justify_center().medium(14.).text_color(color).truncate().child(value);
        div().flex().flex_none().items_center().gap(px(GAP)).child(less).child(value).child(more).into_any_element()
    }

    /// A line of dialogue as mpv would draw it: same font, same size, same colours. `bottom` is where the letters end,
    /// from the top of the window.
    pub(super) fn letters(
        &self,
        id: &'static str,
        text: SharedString,
        bottom: f32,
        opacity: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let style: Style = self.settings.style;
        let f = self.motion.frame;
        let part = |name: &str| SharedString::from(format!("{id}-{name}"));
        let face = style.face();
        let size = use_spring(part("size"), style.px(f.h), Tune::PANEL, window, cx).max(1.);
        let bottom = use_spring(part("bottom"), bottom, Tune::PANEL, window, cx);
        let of = |edge: Edge, value: f32| if style.edge() == edge { value } else { 0. };
        let back = use_spring(part("back"), of(Edge::Box, style.back()), Tune::FADE, window, cx).clamp(0., 1.);
        let color = gpui::rgb(over::SUBTITLES[style.color.min(over::SUBTITLES.len() - 1)]);
        // The player leaves the letters as far apart as the font has them, whatever they are.
        let apart = gpui::FontFeatures(std::sync::Arc::new(vec![("kern".into(), 0)]));
        let font = gpui::Font { weight: gpui::FontWeight::MEDIUM, features: apart, ..gpui::font(face.family) };
        let width = text_width(&text, font.clone(), size, window).ceil() + 2.;
        let drop = size * face.drop + 1.;
        let (height, pad) = (size * face.tall, size * PAD);
        let line = |color, dx: f32, dy: f32| {
            let text = div()
                .font(font.clone())
                .text_size(px(size))
                .line_height(px(height))
                .whitespace_nowrap()
                .text_color(color)
                .child(text.clone());
            div().absolute().left(px(pad + dx)).top(px(pad + drop + dy)).child(text)
        };
        // Text has no outline here: it is the text itself, in black, all around.
        let around = size * OUTLINE;
        let turn = |k: usize| std::f32::consts::TAU * k as f32 / 12.;
        let ring = (0..12).map(|k| (around * turn(k).cos(), around * turn(k).sin()));
        let under: Vec<_> = match style.edge() {
            Edge::Outline => ring.map(|(dx, dy)| line(gpui::rgb(0x000000), dx, dy)).collect(),
            Edge::Shadow => vec![line(over::shade(), size * SHADOW, size * SHADOW)],
            Edge::Box | Edge::Nothing => Vec::new(),
        };
        div()
            .absolute()
            .left(px((f.w - width) / 2. - pad))
            .top(px(bottom - height - pad))
            .w(px(width + 2. * pad))
            .h(px(height + 2. * pad))
            .bg(gpui::black().opacity(back))
            .opacity(opacity)
            .children(under)
            .child(line(color, 0., 0.))
            .into_any_element()
    }

    /// The words of the sample.
    pub(super) fn sample_text() -> SharedString {
        tr("Tu crois qu’ils nous entendent, de là-haut ?", "Do you think they hear us up there?").into()
    }

    /// The same next to a menu, which must not cover it whatever its size.
    pub(super) fn short_sample() -> SharedString {
        tr("Tu nous entends ?", "Can you hear us?").into()
    }
}

/// A name and its key, for a button over the film.
pub(super) fn tip(name: &str, key: &'static str) -> Tip {
    let tip = Tip::new(name.to_owned()).over_film();
    if key.is_empty() { tip } else { tip.key(key) }
}
