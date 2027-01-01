//! A backup: one file with what was set up on this PC, to find it again on another. The playlists with what was chosen
//! for them, what is followed in sport, and the settings. Never the session of Silo, which stays in the keyring.
//!
//! What is added to [`Settings`] is in it without doing anything.

use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use feeds::backup::Saved;
use feeds::matches::{Kept, Matches};
use feeds::store::Store;
use jiff::civil::Date;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::settings::Settings;

/// Raised when an older Bunker could no longer read the file.
const VERSION: u32 = 1;
/// A playlist of 20,000 channels, each one moved, weighs a few MB.
const MOST: u64 = 64 << 20;

/// It holds logins, so it never prints itself.
#[derive(Clone, Serialize, Deserialize)]
pub struct Backup {
    /// Also says what the file is.
    bunker_backup: u32,
    pub made: Date,
    /// The links and the logins of the playlists are in it.
    pub logins: bool,
    /// The address of Silo.
    #[serde(default)]
    pub server: Option<String>,
    settings: Value,
    #[serde(default)]
    pub playlists: Vec<Saved>,
    #[serde(default)]
    pub sport: Kept,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Wrong {
    /// The file cannot be read.
    Unreadable,
    /// It is something else, or it is damaged.
    NotOne,
    TooNew,
}

/// What the channels and the matches are kept in.
#[derive(Clone)]
pub struct Files {
    pub channels: PathBuf,
    pub matches: PathBuf,
}

impl Files {
    pub fn of(channels: PathBuf) -> Self {
        Self { matches: channels.with_file_name("matches.db"), channels }
    }
}

impl Backup {
    /// Reads what there is, logins and all.
    pub fn make(files: &Files, settings: &Settings, server: Option<&str>) -> feeds::Result<Self> {
        let server = server.and_then(|server| silo::Url::parse(server).ok()).map(|mut server| {
            _ = server.set_username("");
            _ = server.set_password(None);
            server.to_string()
        });
        Ok(Self {
            bunker_backup: VERSION,
            made: jiff::Zoned::now().date(),
            logins: true,
            server,
            settings: serde_json::to_value(settings).map_err(|_| feeds::Error::Unexpected)?,
            playlists: feeds::backup::save(&Store::open(&files.channels)?)?,
            sport: Matches::open(&files.matches)?.keep()?,
        })
    }

    pub fn without_logins(self) -> Self {
        let playlists = self.playlists.into_iter().map(Saved::without_login).collect();
        Self { logins: false, playlists, ..self }
    }

    /// The name of the file, unless another is chosen.
    pub fn name(&self) -> String {
        format!("bunker-backup-{}.json", self.made)
    }

    /// Only its owner may read it. Written in place: a sandbox lets nothing else be made next to the file.
    pub fn write(&self, file: &Path) -> std::io::Result<()> {
        let text = serde_json::to_vec_pretty(self)?;
        let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(file)?;
        // It was there already, or the disk knows no owners.
        if let Err(error) = file.set_permissions(PermissionsExt::from_mode(0o600)) {
            log::warn!("others may be able to read the backup: {error}");
        }
        file.write_all(&text)?;
        file.sync_all()
    }

    pub fn read(file: &Path) -> Result<Self, Wrong> {
        let mut text = Vec::new();
        let read = std::fs::File::open(file).and_then(|file| file.take(MOST + 1).read_to_end(&mut text));
        read.map_err(|_| Wrong::Unreadable)?;
        if text.len() as u64 > MOST {
            return Err(Wrong::NotOne);
        }
        // An error of the reader may repeat what it read: it is not logged.
        let all: Value = serde_json::from_slice(&text).map_err(|_| Wrong::NotOne)?;
        match all["bunker_backup"].as_u64() {
            None => Err(Wrong::NotOne),
            Some(version) if version > u64::from(VERSION) => Err(Wrong::TooNew),
            Some(_) => serde_json::from_value(all).map_err(|_| Wrong::NotOne),
        }
    }

    /// The settings of the backup, on a PC that has `now`. What this version does not understand keeps its first value.
    pub fn settings(&self, now: &Settings, browsers: &[(&str, &str)]) -> Settings {
        let mut settings = Settings::default();
        let Ok(Value::Object(mut all)) = serde_json::to_value(&settings) else { return settings };
        for (name, value) in self.settings.as_object().into_iter().flatten() {
            let Some(before) = all.get(name).cloned() else { continue };
            all.insert(name.clone(), value.clone());
            match serde_json::from_value(Value::Object(all.clone())) {
                Ok(read) => settings = read,
                Err(_) => _ = all.insert(name.clone(), before),
            }
        }
        // Those are of a PC: its loudspeakers, a browser it may not have.
        settings.output = now.output.clone();
        settings.trailers = settings.trailers.filter(|name| browsers.iter().any(|(id, _)| id == name));
        settings.setting_up = now.setting_up;
        settings
    }

    /// Puts the playlists and what is followed in the place of what there is. Answers with the playlists that wait for
    /// a login or a file.
    pub fn restore(&self, files: &Files) -> feeds::Result<Vec<String>> {
        // Opened first: when one cannot be, nothing changes.
        let (mut channels, mut matches) = (Store::open(&files.channels)?, Matches::open(&files.matches)?);
        let lost = feeds::backup::restore(&mut channels, &self.playlists)?;
        matches.replace(&self.sport)?;
        Ok(lost)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;
    use crate::settings::Mode;

    fn with(settings: Value) -> Backup {
        serde_json::from_value(json!({
            "bunker_backup": 1, "made": "2027-01-01", "logins": true, "settings": settings,
        }))
        .unwrap()
    }

    #[test]
    fn the_settings_come_back_but_not_what_is_of_the_pc() {
        let here = Settings { output: Some("here".into()), setting_up: true, ..Settings::default() };
        let there = Settings {
            output: Some("there".into()),
            trailers: Some("firefox".into()),
            mode: Mode::Light,
            next: None,
            ..Settings::default()
        };
        let backup = with(serde_json::to_value(&there).unwrap());
        let expected = Settings { output: here.output.clone(), setting_up: true, ..there.clone() };
        assert_eq!(backup.settings(&here, &[("firefox", "Firefox")]), expected);
        assert_eq!(backup.settings(&here, &[]), Settings { trailers: None, ..expected });
        // From a newer version: only what is not understood is lost.
        let newer = with(json!({ "night": true, "mode": "sepia", "volume": 40, "later": 1 }));
        let expected = Settings { night: true, volume: 40, ..Settings::default() };
        assert_eq!(newer.settings(&Settings::default(), &[]), expected);
    }

    #[test]
    fn a_file_is_private_and_another_one_is_refused() {
        let dir = std::env::temp_dir().join(format!("bunker-backup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("backup.json");
        let files = Files::of(dir.join("channels.db"));
        std::fs::write(&file, "old").unwrap();
        std::fs::set_permissions(&file, PermissionsExt::from_mode(0o644)).unwrap();
        let backup = Backup::make(&files, &Settings::default(), Some("https://me:pass@silo.example.org/")).unwrap();
        assert_eq!(backup.server.as_deref(), Some("https://silo.example.org/"));
        backup.write(&file).unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(Backup::read(&file).is_ok());
        let wrong = |text: &str| {
            std::fs::write(&file, text).unwrap();
            Backup::read(&file).err()
        };
        for text in ["", "{", "[]", r#"{"night":true}"#, r#"{"bunker_backup":1}"#] {
            assert_eq!(wrong(text), Some(Wrong::NotOne), "{text}");
        }
        assert_eq!(wrong(r#"{"bunker_backup":2}"#), Some(Wrong::TooNew));
        assert_eq!(Backup::read(&dir.join("gone")).err(), Some(Wrong::Unreadable));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
