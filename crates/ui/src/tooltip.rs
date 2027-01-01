//! The name of a control that only shows an icon, and its key. It comes when the pointer rests, at once when it goes
//! from one control to the next, and leaves at the first press.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    Anchor, App, Bounds, ElementId, Global, Pixels, Point, SharedString, Task, WeakEntity, Window, canvas, div, point,
    px,
};

use crate::anim::use_spring;
use crate::spring::Tune;
use crate::theme::{Theme, Type, theme};

/// The pointer rests this long before the first one.
const REST: Duration = Duration::from_millis(450);
/// For this long after one left, the next one does not wait.
const WARM: Duration = Duration::from_millis(350);
/// From the control, and from the edges of the window.
const GAP: f32 = 8.;
const EDGE: f32 = 12.;
/// How far it comes from.
const RISE: f32 = 4.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Side {
    #[default]
    Above,
    Below,
    Right,
}

#[derive(Clone, Debug)]
pub struct Tip {
    name: SharedString,
    key: Option<SharedString>,
    side: Side,
    over: bool,
}

/// The tip on screen. The next control may hear of the pointer before the one it left.
enum Last {
    /// Gone when its control is.
    Here(WeakEntity<Hover>),
    Left(Instant),
}
impl Global for Last {}

struct Hover {
    shown: bool,
    /// It follows another one: no motion.
    warm: bool,
    wait: Task<()>,
    /// Where the control is, from the last frame.
    at: Rc<Cell<Bounds<Pixels>>>,
}

impl Hover {
    fn show(&mut self, cx: &mut Context<Self>) {
        self.shown = true;
        cx.set_global(Last::Here(cx.weak_entity()));
        cx.notify();
    }

    fn hide(&mut self, cx: &mut Context<Self>) {
        self.wait = Task::ready(());
        if std::mem::take(&mut self.shown) {
            cx.set_global(Last::Left(Instant::now()));
            cx.notify();
        }
    }
}

impl Tip {
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self { name: name.into(), key: None, side: Side::Above, over: false }
    }

    /// The key that does the same.
    pub fn key(mut self, key: impl Into<SharedString>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn below(mut self) -> Self {
        self.side = Side::Below;
        self
    }

    /// For a column of controls.
    pub fn right(mut self) -> Self {
        self.side = Side::Right;
        self
    }

    /// On the picture: always dark.
    pub fn over_film(mut self) -> Self {
        self.over = true;
        self
    }

    pub fn name(&self) -> SharedString {
        self.name.clone()
    }

    /// Shows this when the pointer rests on `element`. `id` is the one of the element.
    pub fn on<E>(self, id: &ElementId, element: E, window: &mut Window, cx: &mut App) -> E
    where
        E: StatefulInteractiveElement + ParentElement,
    {
        let key = |part: &str| SharedString::from(format!("{id}-{part}"));
        let hover = window.use_keyed_state(key("tip"), cx, |_, _| Hover {
            shown: false,
            warm: false,
            wait: Task::ready(()),
            at: Rc::default(),
        });
        let (shown, warm, at) = hover.read_with(cx, |h, _| (h.shown, h.warm, h.at.clone()));
        let goal = shown as u8 as f32;
        let spring = use_spring(key("tip-in"), goal, Tune::FADE, window, cx);
        let alpha = if shown && warm { 1. } else { spring.clamp(0., 1.) };
        let place = at.get();
        let entity = hover.downgrade();
        let pressed = entity.clone();
        element
            .on_hover(move |over, _, cx| {
                let warm = match cx.try_global::<Last>() {
                    None => false,
                    Some(Last::Here(tip)) => tip.upgrade().is_some(),
                    Some(Last::Left(at)) => at.elapsed() < WARM,
                };
                _ = entity.update(cx, |hover, cx| {
                    if !over {
                        return hover.hide(cx);
                    }
                    hover.warm = warm;
                    if warm {
                        return hover.show(cx);
                    }
                    hover.wait = cx.spawn(async move |hover, cx| {
                        cx.background_executor().timer(REST).await;
                        _ = hover.update(cx, Hover::show);
                    });
                });
            })
            // Before the control takes the press for itself.
            .capture_any_mouse_down(move |_, _, cx| _ = pressed.update(cx, |hover, cx| hover.hide(cx)))
            .child(canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| ()).absolute().inset_0())
            .children((alpha > 0.02).then(|| self.panel(place, alpha, cx)))
    }

    fn panel(self, of: Bounds<Pixels>, alpha: f32, cx: &App) -> impl IntoElement + use<> {
        let t = if self.over { Theme::dark() } else { theme(cx) };
        let far = GAP - RISE * (1. - alpha);
        // The corner of the tip, the one of the control it goes to, and the way between them.
        let (own, other, away): (_, _, Point<Pixels>) = match self.side {
            Side::Above => (Anchor::BottomCenter, Anchor::TopCenter, point(px(0.), px(-far))),
            Side::Below => (Anchor::TopCenter, Anchor::BottomCenter, point(px(0.), px(far))),
            Side::Right => (Anchor::LeftCenter, Anchor::RightCenter, point(px(far), px(0.))),
        };
        let selector = format!("tip-{}", self.name);
        let panel = div()
            .debug_selector(|| selector)
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(11.))
            .py(px(6.))
            .rounded(px(9.))
            .bg(t.raised)
            .border_1()
            .border_color(t.line)
            .medium(13.)
            .text_color(t.fg)
            .whitespace_nowrap()
            .opacity(alpha)
            .child(self.name)
            .children(self.key.map(|key| div().mono(12.5).text_color(t.muted).child(key)));
        gpui::deferred(
            gpui::anchored()
                .anchor(own)
                .attach(of, other)
                .offset(away)
                .snap_to_window_with_margin(px(EDGE))
                .child(panel),
        )
        .with_priority(1)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, size};

    use super::*;
    use crate::{Button, Look};

    struct Two;

    impl Render for Two {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let button = |id: &'static str, name: &'static str| {
                Button::new(id, Look::Clear).icon("play").tip(Tip::new(name).key("K"))
            };
            div().size_full().flex().items_center().child(button("one", "First")).child(button("two", "Second"))
        }
    }

    fn pass(cx: &mut VisualTestContext, time: Duration) {
        cx.executor().advance_clock(time);
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }

    /// Fades follow the real clock, not the one of the test.
    fn fade(cx: &mut VisualTestContext) {
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(12));
            cx.update(|window, cx| {
                crate::anim::start_frame(cx);
                window.refresh();
            });
            cx.run_until_parked();
        }
    }

    #[gpui::test]
    fn a_tip_waits_once_and_leaves_at_a_press(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (_, cx) = cx.add_window_view(|_, _| Two);
        cx.simulate_resize(size(px(400.), px(300.)));
        pass(cx, Duration::ZERO);
        let [one, two] = ["one", "two"].map(|id| cx.debug_bounds(id).unwrap().center());
        cx.simulate_mouse_move(one, None, Modifiers::none());
        pass(cx, REST / 2);
        assert!(cx.debug_bounds("tip-First").is_none(), "too soon");
        pass(cx, REST);
        fade(cx);
        assert!(cx.debug_bounds("tip-First").unwrap().bottom() < one.y - px(22.), "above the control");
        cx.simulate_mouse_move(two, None, Modifiers::none());
        pass(cx, Duration::ZERO);
        assert!(cx.debug_bounds("tip-Second").is_some(), "at once");
        fade(cx);
        assert!(cx.debug_bounds("tip-First").is_none());
        cx.simulate_mouse_down(two, MouseButton::Left, Modifiers::none());
        pass(cx, Duration::ZERO);
        fade(cx);
        assert!(cx.debug_bounds("tip-Second").is_none());
    }
}
