//! What can be adjusted, each thing as a list of positions. The menus of the player and the settings page draw the same
//! ones, so that they cannot say two different things.

use crate::i18n::{french, tr};
use crate::settings::{Settings, Style};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Knob {
    Quality,
    // Subtitles.
    Size,
    Font,
    Color,
    Edge,
    Back,
    Height,
    Force,
    // Sound.
    Volume,
    AudioDelay,
    Night,
    Voices,
    Raw,
    // Picture.
    Shape,
    Brightness,
    Contrast,
    Saturation,
    Tone,
    Deinterlace,
}

/// How a knob is handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A few words.
    Words,
    /// Less and more.
    Steps,
    /// Less and more, from the middle.
    Middle,
    Colors,
    Switch,
}

/// Rows of the subtitles.
pub const STYLE: [Knob; 7] = [Knob::Size, Knob::Font, Knob::Color, Knob::Edge, Knob::Back, Knob::Height, Knob::Force];
pub const PICTURE: [Knob; 6] =
    [Knob::Shape, Knob::Brightness, Knob::Contrast, Knob::Saturation, Knob::Tone, Knob::Deinterlace];

/// What a fixed quality asks the server for. The first is the file as it is.
pub const QUALITIES: [&str; 4] = [silo::playback::AUTO, "1080p", "720p", "480p"];
/// Percents of the usual size, which is [`SUBTITLE`] pixels.
const SIZES: [u16; 9] = [50, 60, 75, 90, 100, 125, 150, 175, 200];
/// Usual size of the subtitles, in pixels of a window 900 high.
const SUBTITLE: f32 = 32.;
/// Percents of the height of the window above the usual place.
const HEIGHTS: [u8; 7] = [0, 3, 6, 10, 15, 20, 30];
const BACKS: [u8; 8] = [25, 40, 50, 60, 70, 80, 90, 100];

/// A font of the subtitles.
pub struct Face {
    pub name: &'static str,
    pub family: &'static str,
    /// The name of its only weight, for the player.
    pub full: &'static str,
    /// From the top of the tallest letters to the bottom of the lowest, over the size: what the player calls a size.
    pub tall: f32,
    /// How much lower than here the player puts the letters in that height, over the size: it goes by other numbers of
    /// the font.
    pub drop: f32,
}

pub const FACES: [Face; 4] = [
    Face { name: "Geist", family: "Geist", full: "Geist Medium", tall: 1.35, drop: 0.058 },
    Face {
        name: "Atkinson",
        family: "Atkinson Hyperlegible Next",
        full: "Atkinson Hyperlegible Next Medium",
        tall: 1.407,
        drop: -0.042,
    },
    Face { name: "Noto Serif", family: "Noto Serif", full: "Noto Serif Medium", tall: 1.458, drop: -0.048 },
    Face { name: "Geist Mono", family: "Geist Mono", full: "Geist Mono Medium", tall: 1.482, drop: -0.008 },
];

/// What is around the letters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Outline,
    Shadow,
    Box,
    Nothing,
}

const EDGES: [Edge; 4] = [Edge::Outline, Edge::Shadow, Edge::Box, Edge::Nothing];

/// Ways of bringing a wide range of light back to the screen, as mpv names them.
/// Only those that can be told apart: `bt.2390` gives what `auto` does.
pub const TONES: [&str; 3] = ["auto", "hable", "clip"];
pub const DEINTERLACE: [&str; 3] = ["auto", "yes", "no"];

/// Around the middle, in steps of 5.
const TUNES: usize = 21;
const TUNE: i32 = 5;
/// Two seconds on each side, by steps of 50 ms.
const DELAYS: usize = 81;
pub const DELAY: i32 = 50;
const VOLUMES: usize = 21;

impl Style {
    /// Size of the letters in a window this high.
    pub fn px(&self, window: f32) -> f32 {
        SUBTITLE * f32::from(SIZES[self.size.min(SIZES.len() - 1)]) / 100. * window / 900.
    }

    pub fn face(&self) -> &'static Face {
        &FACES[self.font.min(FACES.len() - 1)]
    }

    pub fn edge(&self) -> Edge {
        EDGES[self.edge.min(EDGES.len() - 1)]
    }

    /// Opacity of the box, from 0 to 1.
    pub fn back(&self) -> f32 {
        f32::from(BACKS[self.back.min(BACKS.len() - 1)]) / 100.
    }

    /// Share of the height of the window above the usual place.
    pub fn lift(&self) -> f32 {
        f32::from(HEIGHTS[self.height.min(HEIGHTS.len() - 1)]) / 100.
    }
}

impl Knob {
    pub fn id(self) -> &'static str {
        match self {
            Self::Quality => "quality",
            Self::Size => "sub-size",
            Self::Font => "sub-font",
            Self::Color => "sub-color",
            Self::Edge => "sub-edge",
            Self::Back => "sub-back",
            Self::Height => "sub-height",
            Self::Force => "sub-force",
            Self::Volume => "volume",
            Self::AudioDelay => "audio-delay",
            Self::Night => "night",
            Self::Voices => "voices",
            Self::Raw => "raw",
            Self::Shape => "shape",
            Self::Brightness => "brightness",
            Self::Contrast => "contrast",
            Self::Saturation => "saturation",
            Self::Tone => "tone",
            Self::Deinterlace => "deinterlace",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Quality => tr("Qualité", "Quality"),
            Self::Size => tr("Taille", "Size"),
            Self::Font => tr("Police", "Font"),
            Self::Color => tr("Couleur", "Colour"),
            Self::Edge => tr("Bord", "Edge"),
            Self::Back => tr("Opacité du fond", "Box opacity"),
            Self::Height => tr("Hauteur", "Height"),
            Self::Force => tr("Aussi pour les styles du film", "Also over the film’s own styles"),
            Self::Volume => tr("Volume", "Volume"),
            Self::AudioDelay => tr("Décalage", "Delay"),
            Self::Night => tr("Mode nuit", "Night mode"),
            Self::Voices => tr("Voix plus fortes", "Louder voices"),
            Self::Raw => tr("Son tel quel à l’ampli", "Untouched to the amplifier"),
            Self::Shape => tr("Format", "Fit"),
            Self::Brightness => tr("Luminosité", "Brightness"),
            Self::Contrast => tr("Contraste", "Contrast"),
            Self::Saturation => tr("Saturation", "Saturation"),
            Self::Tone => tr("Rendu HDR", "HDR rendering"),
            Self::Deinterlace => tr("Désentrelacer", "Deinterlace"),
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Self::Size | Self::Back | Self::Height | Self::AudioDelay | Self::Volume => Kind::Steps,
            Self::Brightness | Self::Contrast | Self::Saturation => Kind::Middle,
            Self::Color => Kind::Colors,
            Self::Force | Self::Night | Self::Voices | Self::Raw => Kind::Switch,
            Self::Quality | Self::Font | Self::Edge | Self::Shape | Self::Tone | Self::Deinterlace => Kind::Words,
        }
    }

    /// How many positions it has.
    pub fn count(self) -> usize {
        match self {
            Self::Quality => QUALITIES.len(),
            Self::Size => SIZES.len(),
            Self::Font => FACES.len(),
            Self::Color => ui::theme::over::SUBTITLES.len(),
            Self::Edge => EDGES.len(),
            Self::Back => BACKS.len(),
            Self::Height => HEIGHTS.len(),
            Self::Force | Self::Night | Self::Voices | Self::Raw => 2,
            Self::Volume => VOLUMES,
            Self::AudioDelay => DELAYS,
            Self::Shape => 3,
            Self::Brightness | Self::Contrast | Self::Saturation => TUNES,
            Self::Tone => TONES.len(),
            Self::Deinterlace => DEINTERLACE.len(),
        }
    }

    /// The position `k`, in words.
    pub fn text(self, k: usize) -> String {
        let k = k.min(self.count() - 1);
        let word = |words: &[&'static str]| words.get(k).copied().unwrap_or_default().to_owned();
        match self {
            Self::Quality => word(&[tr("Originale", "Original"), "1080p", "720p", "480p"]),
            Self::Size => percent(i32::from(SIZES[k])),
            Self::Font => FACES[k].name.to_owned(),
            Self::Color => word(&[
                tr("Blanc", "White"),
                tr("Gris", "Grey"),
                tr("Jaune", "Yellow"),
                tr("Bleu", "Blue"),
                tr("Vert", "Green"),
            ]),
            Self::Edge => {
                word(&[tr("Contour", "Outline"), tr("Ombre", "Shadow"), tr("Fond", "Box"), tr("Aucun", "None")])
            }
            Self::Back => percent(i32::from(BACKS[k])),
            Self::Height if k == 0 => tr("En bas", "Bottom").to_owned(),
            Self::Height => format!("+{}", percent(i32::from(HEIGHTS[k]))),
            Self::Force | Self::Night | Self::Voices | Self::Raw => word(&[tr("Non", "Off"), tr("Oui", "On")]),
            Self::Volume => percent(k as i32 * 5),
            Self::AudioDelay => seconds(delay(k)),
            Self::Shape => word(&[tr("Entière", "Fit"), tr("Remplie", "Fill"), tr("Étirée", "Stretch")]),
            Self::Brightness | Self::Contrast | Self::Saturation => match tune(k) {
                0 => "0".to_owned(),
                n if n > 0 => format!("+{n}"),
                n => format!("−{}", -n),
            },
            Self::Tone => word(&["Auto", tr("Douce", "Soft"), tr("Vive", "Vivid")]),
            Self::Deinterlace => word(&["Auto", tr("Toujours", "Always"), tr("Jamais", "Never")]),
        }
    }

    pub fn get(self, s: &Settings) -> usize {
        match self {
            Self::Quality => QUALITIES.iter().position(|q| *q == s.quality).unwrap_or(0),
            Self::Size => s.style.size,
            Self::Font => s.style.font,
            Self::Color => s.style.color,
            Self::Edge => s.style.edge,
            Self::Back => s.style.back,
            Self::Height => s.style.height,
            Self::Force => s.style.force as usize,
            Self::Volume => usize::from(s.volume.min(100).div_ceil(5)),
            Self::AudioDelay => ((s.audio_delay + delay(DELAYS - 1)) / DELAY).max(0) as usize,
            Self::Night => s.night as usize,
            Self::Voices => s.voices as usize,
            Self::Raw => s.passthrough as usize,
            Self::Shape if s.stretch => 2,
            Self::Shape => s.fill as usize,
            Self::Brightness => untune(s.brightness),
            Self::Contrast => untune(s.contrast),
            Self::Saturation => untune(s.saturation),
            Self::Tone => s.tone,
            Self::Deinterlace => s.deinterlace,
        }
        .min(self.count() - 1)
    }

    pub fn set(self, s: &mut Settings, k: usize) {
        let k = k.min(self.count() - 1);
        match self {
            Self::Quality => s.quality = QUALITIES[k].to_owned(),
            Self::Size => s.style.size = k,
            Self::Font => s.style.font = k,
            Self::Color => s.style.color = k,
            Self::Edge => s.style.edge = k,
            Self::Back => s.style.back = k,
            Self::Height => s.style.height = k,
            Self::Force => s.style.force = k > 0,
            Self::Volume => s.volume = k as u8 * 5,
            Self::AudioDelay => s.audio_delay = delay(k),
            Self::Night => s.night = k > 0,
            Self::Voices => s.voices = k > 0,
            Self::Raw => s.passthrough = k > 0,
            Self::Shape => (s.fill, s.stretch) = (k == 1, k == 2),
            Self::Brightness => s.brightness = tune(k),
            Self::Contrast => s.contrast = tune(k),
            Self::Saturation => s.saturation = tune(k),
            Self::Tone => s.tone = k,
            Self::Deinterlace => s.deinterlace = k,
        }
        // What changes the sound needs it decoded: one or the other.
        match self {
            Self::Raw if s.passthrough => (s.night, s.voices) = (false, false),
            Self::Night | Self::Voices if s.night || s.voices => s.passthrough = false,
            _ => {}
        }
    }

    /// One position further. A list of words starts again at its end.
    pub fn turn(self, s: &mut Settings, forward: bool) {
        let (at, count) = (self.get(s), self.count());
        let round = matches!(self.kind(), Kind::Words | Kind::Colors | Kind::Switch);
        let to = match (forward, round) {
            (true, true) => (at + 1) % count,
            (false, true) => (at + count - 1) % count,
            (true, false) => (at + 1).min(count - 1),
            (false, false) => at.saturating_sub(1),
        };
        self.set(s, to);
    }

    /// Whether there is something to adjust: the opacity of a box needs a box.
    pub fn useful(self, s: &Settings) -> bool {
        self != Self::Back || s.style.edge() == Edge::Box
    }
}

/// Puts these back as they were at the first launch.
pub fn reset(knobs: &[Knob], s: &mut Settings) {
    let first = Settings::default();
    knobs.iter().for_each(|knob| knob.set(s, knob.get(&first)));
}

pub fn changed(knobs: &[Knob], s: &Settings) -> bool {
    let first = Settings::default();
    knobs.iter().any(|knob| knob.get(s) != knob.get(&first))
}

fn percent(n: i32) -> String {
    if french() { format!("{n} %") } else { format!("{n}%") }
}

fn delay(k: usize) -> i32 {
    (k as i32 - (DELAYS as i32 - 1) / 2) * DELAY
}

fn tune(k: usize) -> i32 {
    (k as i32 - (TUNES as i32 - 1) / 2) * TUNE
}

fn untune(n: i32) -> usize {
    (n / TUNE + (TUNES as i32 - 1) / 2).max(0) as usize
}

/// `+0,15 s`, from milliseconds.
pub fn seconds(ms: i32) -> String {
    if ms == 0 {
        return "0 s".to_owned();
    }
    let sign = if ms > 0 { "+" } else { "−" };
    let text = format!("{:.2}", f64::from(ms.abs()) / 1000.);
    format!("{sign}{} s", if french() { text.replace('.', ",") } else { text })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Knob; 19] = [
        Knob::Quality,
        Knob::Size,
        Knob::Font,
        Knob::Color,
        Knob::Edge,
        Knob::Back,
        Knob::Height,
        Knob::Force,
        Knob::Volume,
        Knob::AudioDelay,
        Knob::Night,
        Knob::Voices,
        Knob::Raw,
        Knob::Shape,
        Knob::Brightness,
        Knob::Contrast,
        Knob::Saturation,
        Knob::Tone,
        Knob::Deinterlace,
    ];

    #[test]
    fn every_position_is_kept_and_has_its_words() {
        for knob in ALL {
            let mut s = Settings::default();
            let mut texts = Vec::new();
            for k in 0..knob.count() {
                knob.set(&mut s, k);
                assert_eq!(knob.get(&s), k, "{knob:?}");
                texts.push(knob.text(k));
            }
            let count = texts.len();
            texts.dedup();
            assert!(texts.len() == count && texts.iter().all(|t| !t.is_empty()), "{knob:?}: {texts:?}");
            reset(&[knob], &mut s);
            assert_eq!(knob.get(&s), knob.get(&Settings::default()), "{knob:?}");
        }
    }

    #[test]
    fn numbers_stop_and_words_go_round() {
        let mut s = Settings::default();
        for _ in 0..30 {
            Knob::Size.turn(&mut s, true);
        }
        assert_eq!(Knob::Size.get(&s), SIZES.len() - 1);
        Knob::Font.turn(&mut s, false);
        assert_eq!(Knob::Font.get(&s), FACES.len() - 1);
        Knob::Font.turn(&mut s, true);
        assert_eq!(Knob::Font.get(&s), 0);
        Knob::AudioDelay.turn(&mut s, true);
        assert_eq!(s.audio_delay, 50);
    }

    #[test]
    fn what_changes_the_sound_needs_it_decoded() {
        let mut s = Settings::default();
        Knob::Raw.set(&mut s, 1);
        Knob::Night.set(&mut s, 1);
        Knob::Voices.set(&mut s, 1);
        assert!(s.night && s.voices && !s.passthrough);
        Knob::Raw.set(&mut s, 1);
        assert!(s.passthrough && !s.night && !s.voices);
    }

    #[test]
    fn a_delay_reads_as_seconds() {
        crate::i18n::set_french(true);
        assert_eq!([seconds(0), seconds(50), seconds(-1250)], ["0 s", "+0,05 s", "−1,25 s"]);
    }
}
