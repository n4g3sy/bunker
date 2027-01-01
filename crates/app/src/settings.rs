//! What the user chose in the settings, kept in a file next to the databases.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use library::Goes;
use player::{Player, Track, TrackKind};
use serde::{Deserialize, Serialize};

use crate::data::language;
use crate::knob::{DEINTERLACE, Edge, TONES};

/// When subtitles are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    Never,
    /// When the film speaks another language.
    #[default]
    Foreign,
    Always,
}

impl Show {
    pub const ALL: [Self; 3] = [Self::Never, Self::Foreign, Self::Always];

    /// As Silo names it.
    pub fn mode(self) -> &'static str {
        match self {
            Self::Never => "off",
            Self::Foreign => "auto",
            Self::Always => "always",
        }
    }

    pub fn from_mode(mode: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.mode() == mode)
    }
}

/// Which side of the colour scheme is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// The one of the desktop.
    Auto,
    #[default]
    Dark,
    Light,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Dark, Self::Light];
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Films start where they were left.
    pub resume: bool,
    pub skip_intros: bool,
    /// The desktop says when something the profile waited for is there.
    pub notify: bool,
    /// The desktop says when a team that is followed is about to play.
    pub matches: bool,
    /// How many minutes before, out of [`AHEAD`]. 0 is the start.
    pub ahead: Vec<u32>,
    /// GitHub is asked now and then whether a newer version is out.
    pub updates: bool,
    /// Seconds before the next episode. None waits for the user.
    pub next: Option<u32>,
    /// The film runs behind the picture.
    pub animate: bool,
    /// What plays goes to a small window over the others when Bunker is minimised.
    pub small: bool,
    /// Where that window was left.
    pub small_place: Small,
    /// The screen it was left on. Empty: that of Bunker.
    pub small_screen: String,
    /// The browser whose YouTube sign-in yt-dlp may use for trailers, as yt-dlp names it. None keeps it out.
    pub trailers: Option<String>,
    /// The film covers the window rather than showing black bars.
    pub fill: bool,
    /// Output of the sound as mpv names it. None is the one of the desktop.
    pub output: Option<String>,
    pub passthrough: bool,
    pub night: bool,
    /// Language heard first. None is the original one.
    pub audio: Option<String>,
    pub subtitles: Show,
    pub style: Style,
    /// What Silo is asked for: the file as it is, or a height.
    pub quality: String,
    /// In percent.
    pub volume: u8,
    /// Milliseconds the sound comes later.
    pub audio_delay: i32,
    pub voices: bool,
    /// The film takes the shape of the window.
    pub stretch: bool,
    /// From −50 to 50, as the two next ones.
    pub brightness: i32,
    pub contrast: i32,
    pub saturation: i32,
    pub tone: usize,
    pub deinterlace: usize,
    /// The player says how much is left rather than the length.
    pub time_left: bool,
    /// The folders of this PC that hold films.
    pub folders: Vec<PathBuf>,
    /// The section of each library of the server, by its identifier. Those that are not here go where they say.
    pub libraries: HashMap<String, Goes>,
    pub reduced: bool,
    /// Size of the interface, one of [`ZOOMS`].
    pub size: usize,
    pub mode: Mode,
    /// The colour scheme, by its name. A newer version may know more of them.
    pub scheme: String,
    /// The collections made on the server are shown next to those Bunker makes.
    pub server_collections: bool,
    /// How many channels may play side by side. None at first: each is one more stream of the provider.
    pub multiview: u8,
    pub multi: Kept,
    /// The setup of the first launch was started and not finished.
    pub setting_up: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            resume: true,
            skip_intros: false,
            notify: true,
            matches: true,
            ahead: AHEAD.to_vec(),
            updates: true,
            next: Some(10),
            animate: true,
            small: true,
            small_place: Small::default(),
            small_screen: String::new(),
            trailers: None,
            fill: false,
            output: None,
            passthrough: false,
            night: false,
            audio: None,
            subtitles: Show::Foreign,
            style: Style::default(),
            quality: silo::playback::AUTO.to_owned(),
            volume: 100,
            audio_delay: 0,
            voices: false,
            stretch: false,
            brightness: 0,
            contrast: 0,
            saturation: 0,
            tone: 0,
            deinterlace: 0,
            time_left: false,
            folders: Vec::new(),
            libraries: HashMap::new(),
            reduced: false,
            size: 1,
            mode: Mode::Dark,
            scheme: ui::Scheme::default().id().to_owned(),
            server_collections: true,
            multiview: 0,
            multi: Kept::default(),
            setting_up: false,
        }
    }
}

/// The multiview as it was left.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// By its name. A newer version may know more of them.
    pub layout: String,
    pub channels: Vec<Option<KeptChannel>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptChannel {
    pub playlist: i64,
    /// The name of its playlist: a backup that is restored gives playlists other numbers.
    #[serde(default)]
    pub list: String,
    pub name: String,
    pub guide: String,
    pub nth: u32,
}

/// What the user can choose for `Settings::multiview`.
pub const MULTIVIEW: [u8; 4] = [0, 2, 3, 4];
pub const AHEAD: [u32; 4] = [30, 10, 5, 0];
pub const NEXT: [Option<u32>; 3] = [None, Some(5), Some(10)];
pub const ZOOMS: [f32; 3] = [0.9, 1., 1.15];
/// Raises the voices, in percent of what the player can do.
const VOICES: u8 = 60;

/// A small window, by the corner of the screen at the bottom right, in pixels of the layout.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Small {
    pub width: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Default for Small {
    fn default() -> Self {
        Self { width: 480., right: 24., bottom: 24. }
    }
}

/// How the subtitles look, each field a position of its knob.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub size: usize,
    pub font: usize,
    pub color: usize,
    pub edge: usize,
    /// Opacity of the box.
    pub back: usize,
    pub height: usize,
    /// Also for subtitles that bring their own style.
    pub force: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self { size: 4, font: 0, color: 0, edge: 0, back: 5, height: 0, force: false }
    }
}

/// Where the film is in the window, in pixels: mpv only knows the picture, and measures everything on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sight {
    pub window: f32,
    pub picture: f32,
    /// What the controls cover at the bottom of the window.
    pub covered: f32,
}

/// mpv measures the letters on a picture this high.
const MPV: f32 = 720.;
/// Between the picture and the subtitles at their usual place, over the height of the window.
const MARGIN: f32 = 0.045;
/// Thickness of the outline, distance of the shadow and space in the box, over the size of the letters.
pub const OUTLINE: f32 = 0.045;
pub const SHADOW: f32 = 0.06;
pub const PAD: f32 = 0.16;
const SHADE: f32 = 0.8;

impl Style {
    /// From the bottom of the window to the bottom of the letters.
    pub fn bottom(&self, sight: Sight) -> f32 {
        let bar = ((sight.window - sight.picture) / 2.).max(0.);
        (bar + (MARGIN + self.lift()) * sight.window).max(sight.covered)
    }

    pub fn options(&self, sight: Sight) -> Vec<(&'static str, String)> {
        let (window, picture) = (sight.window.max(1.), sight.picture.max(1.));
        let size = self.px(window) * MPV / picture;
        let margin = (MARGIN * window * MPV / picture).round();
        // mpv moves the text by a share of what is above its margin.
        let kept = margin * picture / MPV;
        let up = self.bottom(sight) - (window - picture) / 2. - kept;
        let place = 100. - up.max(0.) / (picture - kept).max(1.) * 100.;
        let black = |opacity: f32| format!("#{:02X}000000", (opacity * 255.).round() as u8);
        let (style, back, outline, shadow) = match self.edge() {
            Edge::Outline => ("outline-and-shadow", 0., OUTLINE, 0.),
            Edge::Shadow => ("outline-and-shadow", SHADE, 0., SHADOW),
            Edge::Box => ("background-box", self.back(), 0., PAD),
            Edge::Nothing => ("outline-and-shadow", 0., 0., 0.),
        };
        let color = ui::theme::over::SUBTITLES[self.color.min(ui::theme::over::SUBTITLES.len() - 1)];
        vec![
            ("sub-font", self.face().full.to_owned()),
            ("sub-font-size", (size * self.face().tall).to_string()),
            ("sub-color", format!("#{color:06X}")),
            ("sub-border-style", style.to_owned()),
            ("sub-back-color", black(back)),
            ("sub-border-size", (outline * size).to_string()),
            ("sub-shadow-offset", (shadow * size).to_string()),
            ("sub-margin-y", margin.to_string()),
            ("sub-pos", place.to_string()),
            ("sub-ass-override", if self.force { "force" } else { "scale" }.to_owned()),
        ]
    }
}

impl Settings {
    /// A file that is missing or damaged gives the settings of the first launch.
    pub fn load(file: &Path) -> Self {
        let text = match std::fs::read(file) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(error) => {
                log::error!("the settings cannot be read: {error}");
                return Self::default();
            }
        };
        serde_json::from_slice(&text).unwrap_or_else(|error| {
            log::error!("the settings are damaged: {error}");
            Self::default()
        })
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let text = serde_json::to_vec_pretty(self)?;
        // A cut must not leave half a file.
        let part = file.with_extension("part");
        std::fs::write(&part, text)?;
        std::fs::rename(&part, file)
    }

    pub fn scheme(&self) -> ui::Scheme {
        ui::Scheme::from_id(&self.scheme)
    }

    /// Whether the light side shows, on a desktop that is light or not.
    pub fn is_light(&self, desktop: bool) -> bool {
        match self.mode {
            Mode::Auto => desktop,
            Mode::Dark => false,
            Mode::Light => true,
        }
    }

    pub fn zoom(&self) -> f32 {
        ZOOMS[self.size.min(ZOOMS.len() - 1)]
    }

    /// What mpv is told, by the names of its options.
    pub fn options(&self, sight: Sight) -> Vec<(&'static str, String)> {
        let mut options = self.style.options(sight);
        let spdif = if self.passthrough { "ac3,eac3,dts,dts-hd,truehd" } else { "" };
        options.extend([
            ("audio-spdif", spdif.to_owned()),
            ("audio-delay", (f64::from(self.audio_delay) / 1000.).to_string()),
            ("volume", self.volume.min(100).to_string()),
            ("keepaspect", if self.stretch { "no" } else { "yes" }.to_owned()),
            ("brightness", self.brightness.to_string()),
            ("contrast", self.contrast.to_string()),
            ("saturation", self.saturation.to_string()),
            ("tone-mapping", TONES[self.tone.min(TONES.len() - 1)].to_owned()),
            ("deinterlace", DEINTERLACE[self.deinterlace.min(DEINTERLACE.len() - 1)].to_owned()),
        ]);
        options
    }

    /// Tells mpv what changed since `told`. The output is told apart: it is slow.
    pub fn apply(&self, player: &Player, sight: Sight, told: &mut Vec<(&'static str, String)>) {
        let options = self.options(sight);
        for option in options.iter().filter(|o| !told.contains(o)) {
            if let Err(error) = player.set_option(option.0, &option.1) {
                log::warn!("{error}");
            }
        }
        // Built again, the filters cut the sound for a moment: only when they are others.
        let filters = ("af", format!("{} {}", self.night, self.voices));
        if !told.contains(&filters)
            && let Err(error) = player.set_audio_filters(self.night, if self.voices { VOICES } else { 0 })
        {
            log::warn!("{error}");
        }
        *told = options;
        told.push(filters);
    }

    /// The tracks of a file of this PC to play, by their mpv numbers, for somebody who reads `mine`. The server does the
    /// same for its own films.
    pub fn tracks(&self, tracks: &[Track], mine: &str) -> (Option<i64>, Option<i64>) {
        let speaks =
            |track: &&Track, wanted: &str| track.lang.as_deref().is_some_and(|l| language(l) == language(wanted));
        let of = |kind| tracks.iter().filter(move |t| t.kind == kind);
        // Without a preference mpv takes the main track of the file.
        let heard = self
            .audio
            .as_deref()
            .and_then(|wanted| of(TrackKind::Audio).find(|t| speaks(t, wanted)))
            .or_else(|| of(TrackKind::Audio).find(|t| t.selected))
            .or_else(|| of(TrackKind::Audio).next());
        let understood = heard.is_none_or(|t| t.lang.is_none() || speaks(&t, mine));
        let whole = || of(TrackKind::Subtitle).filter(|t| !t.forced);
        let read = match self.subtitles {
            Show::Never => None,
            Show::Foreign if understood => of(TrackKind::Subtitle).find(|t| t.forced && speaks(t, mine)),
            Show::Foreign => whole().find(|t| speaks(t, mine)),
            Show::Always => whole().find(|t| speaks(t, mine)).or_else(|| whole().next()),
        };
        (heard.map(|t| t.id), read.map(|t| t.id))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn track(id: i64, kind: TrackKind, lang: &str, forced: bool) -> Track {
        Track {
            id,
            stream: None,
            kind,
            title: None,
            lang: Some(lang.into()),
            codec: None,
            channels: None,
            default: false,
            forced,
            external: false,
            selected: id == 1,
            dolby_vision_profile: None,
        }
    }

    #[test]
    fn tracks_follow_the_settings() {
        use TrackKind::{Audio, Subtitle};
        let file = [
            track(1, Audio, "eng", false),
            track(2, Audio, "fre", false),
            track(1, Subtitle, "fre", true),
            track(2, Subtitle, "fre", false),
            track(3, Subtitle, "eng", false),
        ];
        let choose = |audio: Option<&str>, subtitles| {
            Settings { audio: audio.map(Into::into), subtitles, ..Settings::default() }.tracks(&file, "fr")
        };
        assert_eq!(choose(None, Show::Foreign), (Some(1), Some(2)));
        assert_eq!(choose(Some("fr"), Show::Foreign), (Some(2), Some(1)), "only what is written on the picture");
        assert_eq!(choose(Some("fr"), Show::Always), (Some(2), Some(2)));
        assert_eq!(choose(Some("ja"), Show::Never), (Some(1), None));
        assert_eq!(Settings::default().tracks(&[], "fr"), (None, None));
    }

    #[test]
    fn a_damaged_file_gives_the_first_settings() {
        let dir = std::env::temp_dir().join(format!("bunker-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        assert_eq!(Settings::load(&file), Settings::default());
        let mine = Settings { night: true, next: None, size: 2, ..Settings::default() };
        mine.save(&file).unwrap();
        assert_eq!(Settings::load(&file), mine);
        std::fs::write(&file, r#"{"night":true}"#).unwrap();
        assert_eq!(Settings::load(&file), Settings { night: true, ..Settings::default() }, "from an older version");
        std::fs::write(&file, "{").unwrap();
        assert_eq!(Settings::load(&file), Settings::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    const WHOLE: Sight = Sight { window: 900., picture: 900., covered: 0. };

    fn value(style: Style, sight: Sight, name: &str) -> f32 {
        let options = style.options(sight);
        options.iter().find(|o| o.0 == name).unwrap().1.parse().unwrap()
    }

    #[test]
    fn subtitles_keep_their_size_whatever_the_picture_leaves_black() {
        let style = Style::default();
        // 32 pixels of a window 900 high, as mpv counts them on a picture 720 high.
        assert!((value(style, WHOLE, "sub-font-size") - 32. * 0.8 * 1.35).abs() < 0.01);
        let wide = Sight { picture: 600., ..WHOLE };
        let on_screen = |sight: Sight| value(style, sight, "sub-font-size") * sight.picture / 720.;
        assert!((on_screen(WHOLE) - on_screen(wide)).abs() < 0.01);
        assert!((value(style, wide, "sub-pos") - 100.).abs() < 0.1, "on the picture, not in the black");
    }

    #[test]
    fn subtitles_stay_above_what_covers_them() {
        // Where mpv puts the bottom of the text, in pixels from the bottom of the window.
        let place = |style: Style, sight: Sight| {
            let margin = value(style, sight, "sub-margin-y") * sight.picture / 720.;
            let up = (100. - value(style, sight, "sub-pos")) / 100. * (sight.picture - margin);
            (sight.window - sight.picture) / 2. + margin + up
        };
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1., "{a} {b}");
        let (low, high) = (Style::default(), Style { height: 3, ..Style::default() });
        near(place(low, WHOLE), 40.5);
        near(place(high, WHOLE), 130.5);
        // A film that covers the window loses its bottom, not its subtitles.
        near(place(low, Sight { picture: 1100., ..WHOLE }), 40.5);
        let controls = Sight { covered: 120., ..WHOLE };
        near(place(low, controls), 120.);
        near(place(high, controls), 130.5);
        for sight in [WHOLE, controls, Sight { picture: 600., ..controls }] {
            near(place(high, sight), high.bottom(sight));
        }
    }

    #[test]
    fn each_edge_is_its_own_options() {
        let of = |edge: usize| {
            let style = Style { edge, back: 2, ..Style::default() };
            let options = style.options(WHOLE);
            let text = |name: &str| options.iter().find(|o| o.0 == name).unwrap().1.clone();
            let (outline, shadow) = (value(style, WHOLE, "sub-border-size"), value(style, WHOLE, "sub-shadow-offset"));
            (text("sub-border-style"), text("sub-back-color"), outline > 0., shadow > 0.)
        };
        assert_eq!(of(0), ("outline-and-shadow".into(), "#00000000".into(), true, false));
        assert_eq!(of(1), ("outline-and-shadow".into(), "#CC000000".into(), false, true));
        assert_eq!(of(2), ("background-box".into(), "#80000000".into(), false, true));
        assert_eq!(of(3), ("outline-and-shadow".into(), "#00000000".into(), false, false));
    }

    #[test]
    fn the_player_takes_every_setting() {
        let (player, _events) = Player::new(player::PlayerConfig::default(), player::Backend::Headless).unwrap();
        for k in 0..5 {
            let style = Style { size: k * 2, font: k, color: k, edge: k, back: k, height: k, force: k == 1 };
            let settings = Settings {
                night: k == 1,
                voices: k == 2,
                passthrough: k == 3,
                volume: k as u8 * 25,
                audio_delay: k as i32 * -50,
                stretch: k == 1,
                brightness: k as i32 * 10,
                tone: k,
                deinterlace: k,
                style,
                ..Settings::default()
            };
            for (name, value) in settings.options(WHOLE) {
                player.set_option(name, &value).unwrap();
            }
            let mut told = Vec::new();
            settings.apply(&player, WHOLE, &mut told);
            assert_eq!(player.property("af").unwrap().is_empty(), k != 1 && k != 2);
            let late: f64 = player.option("audio-delay").unwrap().parse().unwrap();
            assert!((late - k as f64 * -0.05).abs() < 1e-6, "{late}");
        }
    }
}
