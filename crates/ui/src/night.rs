//! Colours of the interface, from the chosen scheme. What is over a film or a picture keeps those of [`film`].

use std::cell::Cell;

use gpui::{Rgba, rgb};

use crate::palette::{Palette, Scheme, contrast};
use crate::theme::mix;

thread_local! {
    // The window is drawn by one thread.
    static WORN: Cell<(Scheme, bool)> = const { Cell::new((Scheme::Bunker, false)) };
}

/// From now on, everything is drawn with this scheme, on its light side or its dark one.
pub fn wear(scheme: Scheme, light: bool) {
    WORN.set((scheme, light));
}

/// One side of the scheme, until this is dropped.
#[must_use]
pub struct Side((Scheme, bool));

pub fn on_side(light: bool) -> Side {
    let before = WORN.get();
    WORN.set((before.0, light));
    Side(before)
}

impl Drop for Side {
    fn drop(&mut self) {
        WORN.set(self.0);
    }
}

pub fn worn() -> &'static Palette {
    let (scheme, light) = WORN.get();
    scheme.palette(light)
}

pub fn bg() -> Rgba {
    rgb(worn().bg)
}
/// Behind the main menu.
pub fn side() -> Rgba {
    rgb(worn().side)
}
pub fn card() -> Rgba {
    rgb(worn().card)
}
pub fn raised() -> Rgba {
    rgb(worn().raised)
}
pub fn control() -> Rgba {
    rgb(worn().control)
}
pub fn line() -> Rgba {
    line_of(worn())
}
pub fn line_of(palette: &Palette) -> Rgba {
    if palette.light { Rgba { a: 0.1, ..rgb(0x000000) } } else { Rgba { a: 20. / 255., ..rgb(0xffffff) } }
}
pub fn ink() -> Rgba {
    rgb(worn().ink)
}
/// A button as light as the text, under the pointer.
pub fn ink_over() -> Rgba {
    if worn().light { mix(ink(), bg(), 0.18) } else { rgb(0xffffff) }
}
pub fn muted() -> Rgba {
    rgb(worn().muted)
}
pub fn faint() -> Rgba {
    rgb(worn().faint)
}
/// The main action of a form, and what is chosen.
pub fn accent() -> Rgba {
    rgb(worn().accent)
}
pub fn on_accent() -> Rgba {
    rgb(worn().on_accent)
}
/// Around what has the keyboard.
pub fn ring() -> Rgba {
    if WORN.get() == (Scheme::Bunker, false) { rgb(0x9db0ff) } else { accent() }
}
/// Something is on now.
pub fn live() -> Rgba {
    rgb(worn().live)
}
pub fn on_live() -> Rgba {
    let p = worn();
    let light = if p.light { 0xffffff } else { p.ink };
    rgb(if contrast(light, p.live) >= 4.5 { light } else { p.side })
}
/// The same as words.
pub fn live_ink() -> Rgba {
    if WORN.get() == (Scheme::Bunker, false) { rgb(0xff7c9f) } else { live() }
}
/// Something works as it should.
pub fn good() -> Rgba {
    rgb(worn().good)
}
/// Something did not work.
pub fn warning() -> Rgba {
    rgb(worn().warning)
}
/// What is left of a line of time.
pub fn track() -> Rgba {
    Rgba { a: 0.26, ..ink() }
}
/// What darkens a page under a window.
pub fn shade(opacity: f32) -> Rgba {
    film::shade(opacity)
}

/// Over a film or a picture, whatever the scheme.
pub mod film {
    use gpui::{Rgba, rgb, rgba};

    pub fn bg() -> Rgba {
        rgb(0x111214)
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
    pub fn ink() -> Rgba {
        rgb(0xf4f5f6)
    }
    /// The story of a title.
    pub fn soft() -> Rgba {
        rgb(0xd6d7db)
    }
    pub fn muted() -> Rgba {
        rgb(0xb0b1b7)
    }
    pub fn live() -> Rgba {
        rgb(0xd90845)
    }
    pub fn warning() -> Rgba {
        rgb(0xff9a45)
    }
    /// Buttons and panels.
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
}
