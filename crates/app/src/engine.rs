//! mpv and the frames it makes, built and closed away from the window: both take a tenth of a second or more.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use player::{Backend, Decoders, Player, PlayerConfig, PlayerEvent};
use silo::playback::{Decoder, Machine};

pub struct Engine {
    /// None once dropped. The frames go before the player they come from.
    parts: Option<(stage::Film, Player)>,
    pub frames: flume::Receiver<()>,
    pub events: flume::Receiver<PlayerEvent>,
    pub machine: Arc<Machine>,
}

/// Measured once: a graphics card does not change while the app runs.
static MACHINE: OnceLock<Arc<Machine>> = OnceLock::new();

impl Engine {
    /// Not on the UI thread.
    pub fn new() -> player::Result<Self> {
        Self::make(None)
    }

    /// One of several that show side by side. Not on the UI thread.
    pub fn beside(studio: &stage::Studio) -> player::Result<Self> {
        Self::make(Some(studio))
    }

    fn make(studio: Option<&stage::Studio>) -> player::Result<Self> {
        let option = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        let mut extra_options = vec![
            option("audio-client-name", crate::NAME),
            // The server is asked again after ten seconds without a picture: mpv must have given up by then.
            option("network-timeout", "10"),
            // With its default filters a picture takes a laptop on battery the time of a whole refresh, and the
            // interface that moves over the film loses one. These take half.
            option("scale", "catmull_rom"),
            option("dscale", "bilinear"),
            option("cscale", "bilinear"),
        ];
        if studio.is_some() {
            // Nobody waits for the time of a picture: it must not come before.
            extra_options.push(option("video-timing-offset", "0"));
        }
        match fonts() {
            Ok(dir) => extra_options.push(option("sub-fonts-dir", &dir.to_string_lossy())),
            Err(error) => log::warn!("the subtitles have the fonts of this PC only: {error}"),
        }
        // It holds the addresses of the streams, which open them: for a developer only.
        #[cfg(debug_assertions)]
        if let Ok(file) = std::env::var("BUNKER_MPV_LOG") {
            extra_options.push(option("log-file", &file));
        }
        let config = PlayerConfig { extra_options, ..PlayerConfig::default() };
        let (player, events) = Player::new(config, Backend::Embedded)?;
        let (film, frames) = match studio {
            Some(studio) => stage::Film::beside(&player, studio)?,
            None => stage::Film::new(&player)?,
        };
        let machine = MACHINE.get_or_init(|| Arc::new(machine(player::decoders(&player, film.device())))).clone();
        Ok(Self { parts: Some((film, player)), frames, events, machine })
    }

    pub fn film(&self) -> Option<&stage::Film> {
        self.parts.as_ref().map(|(film, _)| film)
    }

    /// Runs a command of the player. What it refuses is only worth a line in the log: the picture tells the rest.
    pub fn tell(&self, command: impl FnOnce(&Player) -> player::Result<()>) {
        if let Some((_, player)) = &self.parts
            && let Err(error) = command(player)
        {
            log::warn!("{error}");
        }
    }

    pub fn player(&self) -> Option<&Player> {
        self.parts.as_ref().map(|(_, player)| player)
    }
}

/// The fonts of the subtitles as files: mpv does not take them from memory.
fn fonts() -> std::io::Result<PathBuf> {
    let dir = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) => PathBuf::from(dir).join("bunker-fonts"),
        // Shared with other users: a folder of that name may be somebody else's.
        None => std::env::temp_dir().join(format!("bunker-fonts-{}", std::process::id())),
    };
    std::fs::create_dir_all(&dir)?;
    for (name, bytes) in ui::assets::SUBTITLE_FONTS {
        let file = dir.join(name);
        if std::fs::metadata(&file).map(|m| m.len()).ok() != Some(bytes.len() as u64) {
            // Another window may be reading it.
            let part = dir.join(format!("{name}.{}", std::process::id()));
            std::fs::write(&part, bytes)?;
            std::fs::rename(&part, &file)?;
        }
    }
    Ok(dir)
}

/// Players that are being closed on their own thread.
static CLOSING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

struct Closing;

impl Closing {
    fn new() -> Self {
        *CLOSING.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Self
    }
}

impl Drop for Closing {
    fn drop(&mut self) {
        *CLOSING.0.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        CLOSING.1.notify_all();
    }
}

/// Waits for the players that are being closed. The app cannot end under them: the graphics driver would go away while
/// they still use it.
pub fn wait_closed(most: Duration) {
    let count = CLOSING.0.lock().unwrap_or_else(PoisonError::into_inner);
    let (count, _) = CLOSING.1.wait_timeout_while(count, most, |n| *n > 0).unwrap_or_else(PoisonError::into_inner);
    if *count > 0 {
        log::warn!("a player takes long to close");
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let Some(parts) = self.parts.take() else { return };
        // Last to go in the thread.
        let parts = (parts, Closing::new());
        let closing = std::thread::Builder::new().name("closing-film".into()).spawn(move || drop(parts));
        if let Err(error) = closing {
            log::warn!("a film is closed by the window: {error}");
        }
    }
}

fn machine(measured: Decoders) -> Machine {
    let video = measured.video.into_iter().map(|d| Decoder {
        codec: d.codec,
        hardware: d.hardware,
        depths: d.depths,
        width: d.width,
        height: d.height,
        frame_rate: d.frame_rate,
    });
    Machine { video: video.collect(), audio: measured.audio }
}
