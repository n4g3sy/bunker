//! Colours of the new design. The pages that follow it take them from here, the older ones from [`crate::theme`].

use gpui::{Rgba, rgb, rgba};

pub fn bg() -> Rgba {
    rgb(0x111214)
}
/// Behind the main menu.
pub fn side() -> Rgba {
    rgb(0x0d0e10)
}
pub fn card() -> Rgba {
    rgb(0x191a1d)
}
pub fn raised() -> Rgba {
    rgb(0x232427)
}
pub fn control() -> Rgba {
    rgb(0x303136)
}
pub fn line() -> Rgba {
    rgba(0xffffff14)
}
pub fn ink() -> Rgba {
    rgb(0xf4f5f6)
}
pub fn muted() -> Rgba {
    rgb(0xb0b1b7)
}
pub fn faint() -> Rgba {
    rgb(0x8e9097)
}
/// The main action of a form, and what has the keyboard.
pub fn blue() -> Rgba {
    rgb(0x3560ff)
}
pub fn ring() -> Rgba {
    rgb(0x9db0ff)
}
/// Something is on now.
pub fn live() -> Rgba {
    rgb(0xd90845)
}
/// Something works as it should.
pub fn good() -> Rgba {
    rgb(0x4cc38a)
}
/// Something did not work.
pub fn warning() -> Rgba {
    rgb(0xff9a45)
}
/// Buttons and panels over a film.
pub fn glass() -> Rgba {
    rgba(0x111214d1)
}
pub fn sheet() -> Rgba {
    rgba(0x191a1df5)
}
/// What is left of a line of time.
pub fn track() -> Rgba {
    rgba(0xffffff42)
}
/// The ends of a film, under its controls.
pub fn shade(opacity: f32) -> Rgba {
    Rgba { a: opacity, ..rgb(0x060708) }
}
