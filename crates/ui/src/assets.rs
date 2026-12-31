use std::borrow::Cow;

use gpui::{App, AssetSource, Result, SharedString};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        fn find(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("icons/", $name, ".svg") => Some(include_bytes!(concat!("../icons/", $name, ".svg"))),)*
                _ => None,
            }
        }
    };
}

icons!(
    "back",
    "book",
    "calendar",
    "camera",
    "cc",
    "check",
    "close",
    "corner",
    "cup",
    "down",
    "eye",
    "film",
    "fold",
    "folder",
    "fwd",
    "gear",
    "grid",
    "heart",
    "history",
    "home",
    "inbox",
    "info",
    "left",
    "live",
    "logo",
    "max",
    "min",
    "minus",
    "moon",
    "mute",
    "next",
    "pause",
    "people",
    "play",
    "plus",
    "prev",
    "quiet",
    "refresh",
    "right",
    "search",
    "shuffle",
    "stack",
    "star",
    "star-line",
    "tune",
    "tv",
    "up",
    "vol",
);

/// The icons, built into the program.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(find(path).map(Cow::Borrowed))
    }

    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// The fonts of the subtitles, by the name of their file: the player draws with them, and the settings show them.
pub const SUBTITLE_FONTS: [(&str, &[u8]); 4] = [
    ("Geist-Medium.ttf", include_bytes!("../fonts/Geist-Medium.ttf")),
    ("AtkinsonHyperlegibleNext-Medium.ttf", include_bytes!("../fonts/AtkinsonHyperlegibleNext-Medium.ttf")),
    ("NotoSerif-Medium.ttf", include_bytes!("../fonts/NotoSerif-Medium.ttf")),
    ("GeistMono-Medium.ttf", include_bytes!("../fonts/GeistMono-Medium.ttf")),
];

/// Registers Geist and Geist Mono. To be called before the first window.
pub fn load_fonts(cx: &App) -> Result<()> {
    macro_rules! font {
        ($name:literal) => {
            Cow::Borrowed(include_bytes!(concat!("../fonts/", $name, ".ttf")).as_slice())
        };
    }
    let mut fonts = vec![
        font!("Geist-Regular"),
        font!("Geist-SemiBold"),
        font!("Geist-T18-SemiBold"),
        font!("Geist-T25-SemiBold"),
        font!("Geist-T30-SemiBold"),
        font!("Geist-T35-SemiBold"),
        font!("Geist-T40-SemiBold"),
        font!("GeistMono-Regular"),
    ];
    fonts.extend(SUBTITLE_FONTS.map(|(_, bytes)| Cow::Borrowed(bytes)));
    cx.text_system().add_fonts(fonts)
}
