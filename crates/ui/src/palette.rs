//! The colour schemes. Each one has a dark and a light side, so that the window can follow the desktop with any of them.

/// What the interface is drawn with, as `0xrrggbb`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub light: bool,
    pub bg: u32,
    /// Behind the main menu.
    pub side: u32,
    pub card: u32,
    pub raised: u32,
    pub control: u32,
    pub ink: u32,
    pub muted: u32,
    pub faint: u32,
    /// The main action, and what is chosen.
    pub accent: u32,
    pub on_accent: u32,
    pub live: u32,
    pub warning: u32,
    pub good: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scheme {
    #[default]
    Bunker,
    Catppuccin,
    TokyoNight,
    Gruvbox,
    RosePine,
}

impl Scheme {
    pub const ALL: [Self; 5] = [Self::Bunker, Self::Catppuccin, Self::TokyoNight, Self::Gruvbox, Self::RosePine];

    pub fn name(self) -> &'static str {
        match self {
            Self::Bunker => "Bunker",
            Self::Catppuccin => "Catppuccin",
            Self::TokyoNight => "Tokyo Night",
            Self::Gruvbox => "Gruvbox",
            Self::RosePine => "Rosé Pine",
        }
    }

    /// As it is written in the settings.
    pub fn id(self) -> &'static str {
        match self {
            Self::Bunker => "bunker",
            Self::Catppuccin => "catppuccin",
            Self::TokyoNight => "tokyo-night",
            Self::Gruvbox => "gruvbox",
            Self::RosePine => "rose-pine",
        }
    }

    /// The first one when nobody knows it: the settings may come from a newer version.
    pub fn from_id(id: &str) -> Self {
        Self::ALL.into_iter().find(|s| s.id() == id).unwrap_or_default()
    }

    pub fn palette(self, light: bool) -> &'static Palette {
        match (self, light) {
            (Self::Bunker, false) => &BUNKER_DARK,
            (Self::Bunker, true) => &BUNKER_LIGHT,
            (Self::Catppuccin, false) => &CATPPUCCIN_DARK,
            (Self::Catppuccin, true) => &CATPPUCCIN_LIGHT,
            (Self::TokyoNight, false) => &TOKYO_DARK,
            (Self::TokyoNight, true) => &TOKYO_LIGHT,
            (Self::Gruvbox, false) => &GRUVBOX_DARK,
            (Self::Gruvbox, true) => &GRUVBOX_LIGHT,
            (Self::RosePine, false) => &ROSE_DARK,
            (Self::RosePine, true) => &ROSE_LIGHT,
        }
    }
}

const BUNKER_DARK: Palette = Palette {
    light: false,
    bg: 0x111214,
    side: 0x0d0e10,
    card: 0x191a1d,
    raised: 0x232427,
    control: 0x303136,
    ink: 0xf4f5f6,
    muted: 0xb0b1b7,
    faint: 0x8e9097,
    accent: 0x3560ff,
    on_accent: 0xf4f5f6,
    live: 0xd90845,
    warning: 0xff9a45,
    good: 0x4cc38a,
};

const BUNKER_LIGHT: Palette = Palette {
    light: true,
    bg: 0xf3f4f6,
    side: 0xe9eaee,
    card: 0xffffff,
    raised: 0xdfe1e6,
    control: 0xd1d4db,
    ink: 0x16171a,
    muted: 0x4c4e56,
    faint: 0x62646d,
    accent: 0x2f57eb,
    on_accent: 0xffffff,
    live: 0xd00842,
    warning: 0xa85300,
    good: 0x1c7a50,
};

const CATPPUCCIN_DARK: Palette = Palette {
    light: false,
    bg: 0x1e1e2e,
    side: 0x181825,
    card: 0x27273a,
    raised: 0x313244,
    control: 0x45475a,
    ink: 0xcdd6f4,
    muted: 0xbac2de,
    faint: 0xa6adc8,
    accent: 0xcba6f7,
    on_accent: 0x11111b,
    live: 0xf38ba8,
    warning: 0xfab387,
    good: 0xa6e3a1,
};

const CATPPUCCIN_LIGHT: Palette = Palette {
    light: true,
    bg: 0xeff1f5,
    side: 0xe6e9ef,
    card: 0xffffff,
    raised: 0xdce0e8,
    control: 0xccd0da,
    ink: 0x4c4f69,
    muted: 0x5c5f77,
    faint: 0x5e6177,
    accent: 0x8839ef,
    on_accent: 0xffffff,
    live: 0xd20f39,
    warning: 0xb84a05,
    good: 0x2f7a20,
};

const TOKYO_DARK: Palette = Palette {
    light: false,
    bg: 0x1a1b26,
    side: 0x16161e,
    card: 0x20222f,
    raised: 0x292e42,
    control: 0x3b4261,
    ink: 0xc0caf5,
    muted: 0xa9b1d6,
    faint: 0x8f98c0,
    accent: 0x7aa2f7,
    on_accent: 0x15161e,
    live: 0xf7768e,
    warning: 0xff9e64,
    good: 0x9ece6a,
};

const TOKYO_LIGHT: Palette = Palette {
    light: true,
    bg: 0xe1e2e7,
    side: 0xd0d5e3,
    card: 0xf0f1f5,
    raised: 0xc6ccdf,
    control: 0xbac1d7,
    ink: 0x2f4e9e,
    muted: 0x4b5a90,
    faint: 0x4e5884,
    accent: 0x2567c9,
    on_accent: 0xffffff,
    live: 0xc22a52,
    warning: 0x8f4a00,
    good: 0x4a6330,
};

const GRUVBOX_DARK: Palette = Palette {
    light: false,
    bg: 0x282828,
    side: 0x1d2021,
    card: 0x32302f,
    raised: 0x3c3836,
    control: 0x504945,
    ink: 0xebdbb2,
    muted: 0xd5c4a1,
    faint: 0xb8a994,
    accent: 0xfe8019,
    on_accent: 0x1d2021,
    live: 0xfb4934,
    warning: 0xfabd2f,
    good: 0xb8bb26,
};

const GRUVBOX_LIGHT: Palette = Palette {
    light: true,
    bg: 0xfbf1c7,
    side: 0xf2e5bc,
    card: 0xfff9df,
    raised: 0xebdbb2,
    control: 0xd5c4a1,
    ink: 0x3c3836,
    muted: 0x504945,
    faint: 0x665c54,
    accent: 0xaf3a03,
    on_accent: 0xffffff,
    live: 0x9d0006,
    warning: 0x8f5a0e,
    good: 0x5f5b0b,
};

const ROSE_DARK: Palette = Palette {
    light: false,
    bg: 0x191724,
    side: 0x14121e,
    card: 0x1f1d2e,
    raised: 0x26233a,
    control: 0x403d52,
    ink: 0xe0def4,
    muted: 0xb5b1cf,
    faint: 0x9893b4,
    accent: 0x9ccfd8,
    on_accent: 0x191724,
    live: 0xeb6f92,
    warning: 0xf6c177,
    good: 0x9ccfd8,
};

const ROSE_LIGHT: Palette = Palette {
    light: true,
    bg: 0xfaf4ed,
    side: 0xf2e9e1,
    card: 0xfffaf3,
    raised: 0xe9ddd4,
    control: 0xdfdad9,
    ink: 0x464261,
    muted: 0x5b5778,
    faint: 0x676284,
    accent: 0x286983,
    on_accent: 0xffffff,
    live: 0xa3506a,
    warning: 0x93590a,
    good: 0x286983,
};

/// How much lighter one colour is than another, from 1 to 21, as the accessibility rules of the web count it.
pub fn contrast(a: u32, b: u32) -> f32 {
    let light = |hex: u32| {
        let [_, r, g, b] = hex.to_be_bytes().map(|b| {
            let c = f32::from(b) / 255.;
            if c <= 0.040_45 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scheme_can_be_read() {
        for scheme in Scheme::ALL {
            assert_eq!(Scheme::from_id(scheme.id()), scheme);
            for light in [false, true] {
                let p = scheme.palette(light);
                assert_eq!(p.light, light);
                for back in [p.bg, p.card] {
                    for (what, ink) in [("ink", p.ink), ("muted", p.muted), ("faint", p.faint), ("warning", p.warning)]
                    {
                        let c = contrast(ink, back);
                        assert!(c >= 4.5, "{} {light} {what}: {c}", scheme.name());
                    }
                }
                assert!(contrast(p.on_accent, p.accent) >= 4.5, "{} {light}", scheme.name());
            }
        }
        assert_eq!(Scheme::from_id("from-a-newer-version"), Scheme::Bunker);
    }
}
