//! A value between two ends. The hand holds it anywhere on its line, and the wheel turns it.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, CursorStyle, DispatchPhase, Entity, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, SharedString,
    Window, canvas, div, px,
};

use crate::anim::use_spring;
use crate::spring::Tune;
use crate::theme::{Theme, alpha, over, theme};

/// What answers to the pointer, the line and its knob.
const TALL: f32 = 30.;
const LINE: f32 = 4.;
const KNOB: f32 = 12.;
/// How much the knob grows under the pointer.
const GROWN: f32 = 3.;
/// Pixels of wheel for one step: a touchpad sends a few at a time.
const NOTCH: f32 = 30.;
/// Lines GPUI gives for one notch of a mouse wheel.
const NOTCH_LINES: f32 = 3.;

type OnMove = Rc<dyn Fn(f32, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Slider {
    id: SharedString,
    name: SharedString,
    value: f32,
    from: f32,
    width: f32,
    steps: usize,
    over: bool,
    on_move: OnMove,
}

struct Hand {
    held: bool,
    over: bool,
    wheel: f32,
    /// Where the line is, from the last frame.
    at: Rc<Cell<Bounds<Pixels>>>,
}

impl Slider {
    /// `value` and what `on_move` gets go from 0 to 1.
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        value: f32,
        on_move: impl Fn(f32, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            value: value.clamp(0., 1.),
            from: 0.,
            width: 120.,
            steps: 20,
            over: false,
            on_move: Rc::new(on_move),
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// How many steps there are from one end to the other.
    pub fn steps(mut self, steps: usize) -> Self {
        self.steps = steps.max(1);
        self
    }

    /// It is filled from its middle: nothing is adjusted there.
    pub fn from_middle(mut self) -> Self {
        self.from = 0.5;
        self
    }

    /// On the picture: always light on dark.
    pub fn over_film(mut self) -> Self {
        self.over = true;
        self
    }
}

/// The nearest step to a place on the line.
fn step(share: f32, steps: usize) -> f32 {
    (share.clamp(0., 1.) * steps as f32).round() / steps as f32
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = theme(cx);
        let (line, full) = match self.over {
            true => (alpha(over::text(), 0.3), over::text()),
            false => (t.tile, t.fg),
        };
        let part = |name: &str| SharedString::from(format!("{}-{name}", self.id));
        let hand: Entity<Hand> = window.use_keyed_state(part("hand"), cx, |_, _| Hand {
            held: false,
            over: false,
            wheel: 0.,
            at: Rc::default(),
        });
        let (held, hovered, at) = hand.read_with(cx, |h, _| (h.held, h.over, h.at.clone()));
        let grown = use_spring(part("grown"), (held || hovered) as u8 as f32, Tune::LINE, window, cx).max(0.);
        let knob = KNOB + GROWN * grown;
        let way = self.width - KNOB;
        let place = use_spring(part("at"), self.value * way, Tune::LINE_AT, window, cx);
        // Under the hand it does not run after it.
        let place = if held { self.value * way } else { place.clamp(0., way) };
        let start = self.from * way;
        let (low, high) = (place.min(start), place.max(start));
        let (value, steps, on_move) = (self.value, self.steps, self.on_move);
        let keys = {
            let on_move = on_move.clone();
            move |event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut App| {
                let by = match event.keystroke.key.as_str() {
                    "left" => -1.,
                    "right" => 1.,
                    _ => return,
                };
                cx.stop_propagation();
                on_move(step(value + by / steps as f32, steps), window, cx);
            }
        };
        let share = {
            let at = at.clone();
            move |x: Pixels| step(f32::from(x - at.get().left() - px(KNOB / 2.)) / way, steps)
        };
        let press = {
            let (hand, share, on_move) = (hand.clone(), share.clone(), on_move.clone());
            move |event: &gpui::MouseDownEvent, window: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                hand.update(cx, |hand, cx| {
                    hand.held = true;
                    cx.notify();
                });
                on_move(share(event.position.x), window, cx);
            }
        };
        let turn = {
            let (hand, on_move) = (hand.clone(), on_move.clone());
            move |event: &gpui::ScrollEvent, window: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                let (x, y) = match event.delta {
                    gpui::ScrollDelta::Lines(by) => (by.x / NOTCH_LINES, by.y / NOTCH_LINES),
                    gpui::ScrollDelta::Pixels(by) => (f32::from(by.x) / NOTCH, f32::from(by.y) / NOTCH),
                };
                let notches = hand.update(cx, |hand, _| {
                    hand.wheel += if y.abs() > x.abs() { y } else { -x };
                    let whole = hand.wheel.trunc();
                    hand.wheel -= whole;
                    whole
                });
                if notches != 0. {
                    on_move(step(value + notches / steps as f32, steps), window, cx);
                }
            }
        };
        let hover = hand.clone();
        let follow = canvas(
            move |bounds, _, _| at.set(bounds),
            move |_, (), window, _| {
                if !held {
                    return;
                }
                // Before what is under the pointer: the hand may leave the line without letting go.
                let (moved, moving) = (share.clone(), on_move.clone());
                let holding = hand.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    cx.stop_propagation();
                    if event.pressed_button == Some(MouseButton::Left) {
                        return moving(moved(event.position.x), window, cx);
                    }
                    holding.update(cx, |hand, cx| {
                        hand.held = false;
                        cx.notify();
                    });
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        cx.stop_propagation();
                        hand.update(cx, |hand, cx| {
                            hand.held = false;
                            cx.notify();
                        });
                    }
                });
            },
        );
        let middle = |tall: f32| (TALL - tall) / 2.;
        let bar = |x: f32, w: f32, color| {
            div().absolute().top(px(middle(LINE))).left(px(x)).w(px(w)).h(px(LINE)).rounded(px(LINE / 2.)).bg(color)
        };
        let selector = self.id.to_string();
        div()
            .id(self.id)
            .debug_selector(|| selector)
            .role(gpui::accesskit::Role::Slider)
            .aria_label(self.name)
            .tab_index(0)
            .on_key_down(keys)
            .rounded(px(TALL / 2.))
            .focus_visible(|s| s.bg(alpha(full, 0.14)))
            .relative()
            .flex_none()
            .w(px(self.width))
            .h(px(TALL))
            .cursor(CursorStyle::PointingHand)
            .on_hover(move |over, _, cx| {
                hover.update(cx, |hand, cx| {
                    hand.over = *over;
                    cx.notify();
                });
            })
            .on_mouse_down(MouseButton::Left, press)
            .on_scroll(turn)
            .child(follow.absolute().inset_0())
            .child(bar(KNOB / 2. - 1., way + 2., line))
            .children((high - low > 0.5).then(|| bar(KNOB / 2. + low - 1., high - low + 2., full)))
            .child(
                div()
                    .absolute()
                    .top(px(middle(knob)))
                    .left(px(KNOB / 2. + place - knob / 2.))
                    .size(px(knob))
                    .rounded(px(knob / 2.))
                    .bg(if self.over { Theme::dark().primary } else { t.primary }),
            )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use gpui::{Context, Modifiers, Render, TestAppContext, point, size};

    use super::*;

    struct One(f32);

    impl Render for One {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let one = cx.entity().downgrade();
            let slider = Slider::new("one", "One", self.0, move |to, _, cx| {
                _ = one.update(cx, |one, cx| {
                    one.0 = to;
                    cx.notify();
                });
            });
            div().size_full().p(px(50.)).child(slider.width(112.).steps(10))
        }
    }

    #[gpui::test]
    fn the_hand_keeps_it_outside_of_its_line(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (one, cx) = cx.add_window_view(|_, _| One(0.5));
        cx.simulate_resize(size(px(400.), px(300.)));
        cx.run_until_parked();
        let b = cx.debug_bounds("one").unwrap();
        let at = |share: f32, down: f32| b.origin + point(px(6. + share * 100.), px(15. + down));
        let left = Some(MouseButton::Left);
        cx.simulate_mouse_down(at(0.21, 0.), MouseButton::Left, Modifiers::none());
        assert_eq!(one.read_with(cx, |one, _| one.0), 0.2, "the nearest step");
        cx.simulate_mouse_move(at(0.8, 120.), left, Modifiers::none());
        assert_eq!(one.read_with(cx, |one, _| one.0), 0.8);
        cx.simulate_mouse_move(at(4., 120.), left, Modifiers::none());
        assert_eq!(one.read_with(cx, |one, _| one.0), 1.);
        cx.simulate_mouse_up(at(4., 120.), MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(at(0.3, 0.), None, Modifiers::none());
        assert_eq!(one.read_with(cx, |one, _| one.0), 1., "it was let go");
    }

    #[gpui::test]
    fn a_notch_of_the_wheel_is_one_step(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (one, cx) = cx.add_window_view(|_, _| One(0.5));
        cx.simulate_resize(size(px(400.), px(300.)));
        cx.run_until_parked();
        let position = cx.debug_bounds("one").unwrap().center();
        let mut turn = |delta| {
            cx.simulate_event(gpui::ScrollEvent { position, delta, ..Default::default() });
            one.read_with(cx, |one, _| (one.0 * 10.).round())
        };
        assert_eq!(turn(gpui::ScrollDelta::Lines(point(0., 3.))), 6.);
        assert_eq!(turn(gpui::ScrollDelta::Lines(point(0., -3.))), 5.);
        assert_eq!(turn(gpui::ScrollDelta::Pixels(point(px(0.), px(20.)))), 5., "a finger adds up");
        assert_eq!(turn(gpui::ScrollDelta::Pixels(point(px(0.), px(20.)))), 6.);
    }
}
