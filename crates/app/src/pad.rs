//! A game controller, from the sofa. It types what the keyboard would: all that has a key can be reached with it.

use std::time::{Duration, Instant};

use gilrs::{Axis, Button, EventType, Gilrs};
use gpui::{AsyncWindowContext, Keystroke, WeakEntity};

use crate::screen::Screen;

/// A direction that is held comes again after this long, then this often.
const HOLD: Duration = Duration::from_millis(420);
const AGAIN: Duration = Duration::from_millis(110);
/// How far the stick goes to count, and how near it comes back before it can count again.
const PUSHED: f32 = 0.6;
const LEFT_ALONE: f32 = 0.35;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Up,
    Down,
    Left,
    Right,
    /// The button below, on the right, on the left and above.
    South,
    East,
    West,
    North,
    /// The upper triggers, then the lower ones.
    Before,
    After,
    FarBefore,
    FarAfter,
    Start,
    Select,
}

/// Where the user is, for the buttons that do not mean the same everywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Over a film, with nothing on it.
    Film,
    /// In a menu of the film, its scenes, or what comes next.
    OverFilm,
    /// Anywhere else, with a film in the corner or not.
    Library { corner: bool },
}

impl Press {
    /// The key it stands for.
    pub fn key(self, place: Place) -> Option<&'static str> {
        use Place::{Film, Library, OverFilm};
        Some(match (self, place) {
            (Self::Up, _) => "up",
            (Self::Down, _) => "down",
            (Self::Left, _) => "left",
            (Self::Right, _) => "right",
            (Self::East, _) => "escape",
            (Self::South, Film) => "space",
            (Self::South, _) => "enter",
            (Self::West, Library { .. }) => "menu",
            (Self::West, _) => "c",
            (Self::North, Library { .. }) => "ctrl-k",
            (Self::North, _) => "s",
            (Self::Before, Film) => "p",
            (Self::After, Film) => "n",
            (Self::FarBefore, Film) => "pageup",
            (Self::FarAfter, Film) => "pagedown",
            (Self::Start, Film | OverFilm) => "space",
            (Self::Start, Library { corner: true }) => "ctrl-space",
            (Self::Select, Film) => "r",
            (Self::Select, Library { corner: true }) => "ctrl-r",
            _ => return None,
        })
    }

    /// Which way the upper triggers go in the rail, from anywhere in the library.
    pub fn page(self, place: Place) -> Option<bool> {
        match (self, place) {
            (Self::Before, Place::Library { .. }) => Some(false),
            (Self::After, Place::Library { .. }) => Some(true),
            _ => None,
        }
    }

    fn of(button: Button) -> Option<Self> {
        Some(match button {
            Button::DPadUp => Self::Up,
            Button::DPadDown => Self::Down,
            Button::DPadLeft => Self::Left,
            Button::DPadRight => Self::Right,
            Button::South => Self::South,
            Button::East => Self::East,
            Button::West => Self::West,
            Button::North => Self::North,
            Button::LeftTrigger => Self::Before,
            Button::RightTrigger => Self::After,
            Button::LeftTrigger2 => Self::FarBefore,
            Button::RightTrigger2 => Self::FarAfter,
            Button::Start => Self::Start,
            Button::Select => Self::Select,
            _ => return None,
        })
    }

    fn is_direction(self) -> bool {
        matches!(self, Self::Up | Self::Down | Self::Left | Self::Right)
    }
}

/// The direction that is held, if any.
#[derive(Default)]
struct Held {
    now: Option<(Press, Instant)>,
    /// The stick is pushed, sideways and up or down.
    stick: [bool; 2],
}

impl Held {
    /// What an event of the controller asks for.
    fn hear(&mut self, event: EventType, now: Instant) -> Option<Press> {
        let press = match event {
            EventType::ButtonPressed(button, _) => Press::of(button)?,
            EventType::ButtonReleased(button, _) => {
                if self.now.is_some_and(|(held, _)| Press::of(button) == Some(held)) {
                    self.now = None;
                }
                return None;
            }
            EventType::AxisChanged(axis @ (Axis::LeftStickX | Axis::LeftStickY), to, _) => {
                return self.push(axis == Axis::LeftStickY, to, now);
            }
            EventType::Disconnected => {
                *self = Self::default();
                return None;
            }
            _ => return None,
        };
        if press.is_direction() {
            self.now = Some((press, now + HOLD));
        }
        Some(press)
    }

    fn push(&mut self, upright: bool, to: f32, now: Instant) -> Option<Press> {
        let pushed = &mut self.stick[usize::from(upright)];
        if to.abs() < LEFT_ALONE && std::mem::take(pushed) {
            self.now = None;
        }
        if to.abs() < PUSHED || *pushed {
            return None;
        }
        *pushed = true;
        let press = match (upright, to > 0.) {
            (true, true) => Press::Up,
            (true, false) => Press::Down,
            (false, true) => Press::Right,
            (false, false) => Press::Left,
        };
        self.now = Some((press, now + HOLD));
        Some(press)
    }

    /// The direction again, once it was held for long enough.
    fn again(&mut self, now: Instant) -> Option<Press> {
        let (press, at) = self.now.as_mut()?;
        (*at <= now).then(|| {
            *at = now + AGAIN;
            *press
        })
    }
}

/// Listens to every controller, those plugged in later included, until nobody hears.
fn listen(tell: &flume::Sender<Press>) {
    let mut pads = match Gilrs::new() {
        Ok(pads) => pads,
        Err(error) => return log::warn!("no game controller: {error}"),
    };
    let mut held = Held::default();
    loop {
        let wait = held.now.map(|(_, at)| at.saturating_duration_since(Instant::now()));
        let event = pads.next_event_blocking(wait);
        let now = Instant::now();
        let press = event.and_then(|event| held.hear(event.event, now)).or_else(|| held.again(now));
        if press.is_some_and(|press| tell.send(press).is_err()) {
            return;
        }
    }
}

/// Types for the controller, for as long as the screen is there.
pub async fn run(screen: WeakEntity<Screen>, cx: &mut AsyncWindowContext) {
    let (tell, presses) = flume::unbounded();
    if let Err(error) = std::thread::Builder::new().name("bunker-pad".into()).spawn(move || listen(&tell)) {
        return log::warn!("no game controller: {error}");
    }
    while let Ok(press) = presses.recv_async().await {
        let key = screen.update_in(cx, |screen, window, cx| {
            // Another program has the eyes, and the controller with them.
            if !window.is_window_active() {
                return None;
            }
            let place = screen.place();
            if let Some(forward) = press.page(place) {
                screen.turn_page(forward, window, cx);
            }
            press.key(place)
        });
        let Ok(key) = key else { return };
        if let Some(stroke) = key.and_then(|key| Keystroke::parse(key).ok()) {
            _ = cx.update(|window, cx| window.dispatch_keystroke(stroke, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_stick_repeats_until_it_is_let_go() {
        let (mut held, start) = (Held::default(), Instant::now());
        assert_eq!(held.push(false, 0.4, start), None);
        assert_eq!(held.push(false, 0.8, start), Some(Press::Right));
        assert_eq!(held.push(false, 1., start), None);
        assert_eq!(held.again(start + AGAIN), None);
        assert_eq!(held.again(start + HOLD), Some(Press::Right));
        assert_eq!(held.again(start + HOLD + AGAIN), Some(Press::Right));
        // Not quite in the middle: a thumb that trembles there does nothing.
        assert_eq!(held.push(false, 0.5, start), None);
        assert_eq!(held.push(false, 0.1, start), None);
        assert_eq!(held.again(start + HOLD * 9), None);
        assert_eq!(held.push(true, -0.9, start), Some(Press::Down));
    }

    #[test]
    fn every_key_exists() {
        use Press::*;
        let all = [Up, Down, Left, Right, South, East, West, North, Before, After, FarBefore, FarAfter, Start, Select];
        for place in [Place::Film, Place::OverFilm, Place::Library { corner: false }, Place::Library { corner: true }] {
            for key in all.into_iter().filter_map(|press| press.key(place)) {
                assert!(Keystroke::parse(key).is_ok(), "{key}");
            }
        }
    }
}
