//! Colours and type.

use gpui::{
    App, FontWeight, Global, IntoElement, Rgba, SharedString, Styled, div, linear_color_stop, linear_gradient, px, rgb,
    rgba,
};

use crate::palette::Palette;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    /// Background and drawer.
    pub bg: Rgba,
    pub panel: Rgba,
    pub raised: Rgba,
    pub tile: Rgba,
    pub line: Rgba,
    pub fg: Rgba,
    pub muted: Rgba,
    pub primary: Rgba,
    pub on_primary: Rgba,
}

impl Global for Theme {}

impl Theme {
    /// Over a film, whatever the scheme.
    pub fn dark() -> Self {
        Self {
            dark: true,
            bg: rgb(0x111214),
            panel: rgb(0x191a1d),
            raised: rgb(0x232427),
            tile: rgb(0x303136),
            line: rgb(0x2a2b2f),
            fg: rgb(0xf4f5f6),
            muted: rgb(0xb0b1b7),
            primary: rgb(0xf4f5f6),
            on_primary: rgb(0x111214),
        }
    }

    /// The colours of a scheme.
    pub fn of(p: &Palette) -> Self {
        let (bg, ink) = (rgb(p.bg), rgb(p.ink));
        Self {
            dark: !p.light,
            bg,
            panel: rgb(p.card),
            raised: rgb(p.raised),
            tile: rgb(p.control),
            line: mix(bg, ink, 0.11),
            fg: ink,
            muted: rgb(p.muted),
            primary: ink,
            on_primary: bg,
        }
    }
}

/// The current theme. Dark until the settings say otherwise.
pub fn theme(cx: &App) -> Theme {
    cx.try_global::<Theme>().copied().unwrap_or_else(Theme::dark)
}

/// What sits on the picture keeps these colours in both themes.
pub mod over {
    use super::*;

    pub fn text() -> Rgba {
        rgb(0xffffff)
    }
    /// Metadata and overview.
    pub fn soft() -> Rgba {
        rgba(0xffffffd9)
    }
    pub fn faint() -> Rgba {
        rgba(0xffffffa8)
    }
    pub fn primary() -> Rgba {
        rgb(0xffffff)
    }
    pub fn primary_hover() -> Rgba {
        rgb(0xdedede)
    }
    pub fn on_primary() -> Rgba {
        rgb(0x111111)
    }
    pub fn tile() -> Rgba {
        rgb(0x2b2b2b)
    }
    pub fn tile_hover() -> Rgba {
        rgb(0x3b3b3b)
    }
    pub fn hover() -> Rgba {
        rgba(0xffffff1f)
    }
    /// Menus of the player, their border, the line under the pointer and secondary text.
    pub fn panel() -> Rgba {
        rgb(0x1b1b1b)
    }
    pub fn line() -> Rgba {
        rgb(0x333333)
    }
    pub fn row_hover() -> Rgba {
        rgb(0x2a2a2a)
    }
    pub fn muted() -> Rgba {
        rgb(0x9b9b9b)
    }
    /// Colours of the subtitles, as the player is told them too.
    pub const SUBTITLES: [u32; 5] = [0xffffff, 0xc8c8c8, 0xffe25a, 0x9fd8ff, 0xa9efa0];
    /// Shadow of the letters of a subtitle.
    pub fn shade() -> Rgba {
        rgba(0x000000cc)
    }
    /// Progress bars on artwork.
    pub fn track() -> Rgba {
        rgba(0xffffff55)
    }
}

pub fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let m = |a: f32, b: f32| a + (b - a) * t;
    Rgba { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: m(a.a, b.a) }
}

pub fn alpha(color: Rgba, a: f32) -> Rgba {
    Rgba { a: color.a * a.clamp(0., 1.), ..color }
}

/// What passes under a heading fades there instead of being cut. `gone` is how far the page is scrolled.
pub fn veil(gone: f32, cx: &App) -> impl IntoElement + use<> {
    let t = theme(cx);
    div().absolute().top_0().left_0().right_0().h(px(18.)).opacity((gone / 18.).clamp(0., 1.)).bg(linear_gradient(
        180.,
        linear_color_stop(t.bg, 0.),
        linear_color_stop(alpha(t.bg, 0.), 1.),
    ))
}

pub const SANS: &str = "Geist";
pub const MONO: &str = "Geist Mono";

/// Text styles. GPUI has no letter spacing: headings use cuts of Geist whose advance widths are tighter.
pub trait Type: Styled + Sized {
    fn heading(self, size: f32, cut: &'static str) -> Self {
        self.font_family(SharedString::from(cut)).font_weight(FontWeight::SEMIBOLD).text_size(px(size))
    }
    /// The title on the picture.
    fn display(self) -> Self {
        self.heading(54., "Geist T35").line_height(px(56.))
    }
    fn page(self) -> Self {
        self.heading(24., "Geist T25").line_height(px(34.))
    }
    fn section(self) -> Self {
        self.heading(18., "Geist T18").line_height(px(25.))
    }
    fn body(self, size: f32) -> Self {
        self.font_family(SANS).font_weight(FontWeight::NORMAL).text_size(px(size)).line_height(px(size * 1.4))
    }
    fn medium(self, size: f32) -> Self {
        self.body(size).font_weight(FontWeight::MEDIUM)
    }
    fn mono(self, size: f32) -> Self {
        self.font_family(MONO).font_weight(FontWeight::NORMAL).text_size(px(size)).line_height(px(size * 1.4))
    }
}

impl<T: Styled> Type for T {}
