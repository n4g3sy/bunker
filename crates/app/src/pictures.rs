//! Where the images of films are kept.

use std::path::{Path, PathBuf};

/// The folder of pictures of the user.
pub fn folder() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let config = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
    let named = std::fs::read_to_string(config.join("user-dirs.dirs")).ok().and_then(|text| named(&text, &home));
    named.unwrap_or_else(|| home.join("Pictures"))
}

/// The line `XDG_PICTURES_DIR="$HOME/Images"`.
fn named(text: &str, home: &Path) -> Option<PathBuf> {
    let value = text.lines().find_map(|line| line.trim().strip_prefix("XDG_PICTURES_DIR="))?.trim_matches('"');
    match value.strip_prefix("$HOME") {
        Some(rest) => Some(home.join(rest.trim_start_matches('/'))),
        None => Some(PathBuf::from(value)).filter(|path| path.is_absolute()),
    }
}

/// A file of this name that does not exist yet. The folder is made when it is missing.
pub fn free(folder: &Path, name: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let name: String = name.chars().map(|c| if c == '/' || c.is_control() { ' ' } else { c }).collect();
    let name = name.trim_start_matches('.');
    let mut names = std::iter::once(format!("{name}.png")).chain((2..1000).map(|n| format!("{name} ({n}).png")));
    names
        .find(|name| !folder.join(name).exists())
        .map(|name| folder.join(name))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::AlreadyExists, "a thousand images have this name"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_the_one_of_the_desktop() {
        let home = Path::new("/home/a");
        let read = |text| named(text, home);
        assert_eq!(read("# x\nXDG_PICTURES_DIR=\"$HOME/Images\"\n"), Some("/home/a/Images".into()));
        assert_eq!(read("XDG_PICTURES_DIR=\"/data/photos\""), Some("/data/photos".into()));
        assert_eq!(read("XDG_MUSIC_DIR=\"$HOME/Musique\""), None);
    }

    #[test]
    fn nothing_is_written_over() {
        let dir = std::env::temp_dir().join(format!("bunker-pictures-{}", std::process::id()));
        let first = free(&dir, "AC/DC 1.02").unwrap();
        assert_eq!(first, dir.join("AC DC 1.02.png"));
        std::fs::write(&first, []).unwrap();
        assert_eq!(free(&dir, "AC/DC 1.02").unwrap(), dir.join("AC DC 1.02 (2).png"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
