//! The browsers of this PC whose YouTube sign-in yt-dlp can use for trailers.

use std::path::{Path, PathBuf};

struct Browser {
    /// As the settings keep it.
    id: &'static str,
    name: &'static str,
    /// Where it keeps its profiles, under the home folder.
    folders: &'static [&'static str],
    /// The browser yt-dlp knows that this one is made from. None when yt-dlp knows it by its identifier.
    from: Option<&'static str>,
}

const fn known(id: &'static str, name: &'static str, folders: &'static [&'static str]) -> Browser {
    Browser { id, name, folders, from: None }
}

const fn made_from(
    from: &'static str,
    id: &'static str,
    name: &'static str,
    folders: &'static [&'static str],
) -> Browser {
    Browser { id, name, folders, from: Some(from) }
}

const BROWSERS: [Browser; 10] = [
    known("firefox", "Firefox", &[".mozilla/firefox", ".config/mozilla/firefox"]),
    known("chrome", "Chrome", &[".config/google-chrome"]),
    known("chromium", "Chromium", &[".config/chromium"]),
    known("brave", "Brave", &[".config/BraveSoftware/Brave-Browser"]),
    known("edge", "Edge", &[".config/microsoft-edge"]),
    known("vivaldi", "Vivaldi", &[".config/vivaldi"]),
    known("opera", "Opera", &[".config/opera"]),
    made_from("chromium", "helium", "Helium", &[".config/net.imput.helium"]),
    made_from("firefox", "zen", "Zen", &[".zen", ".config/zen"]),
    made_from("firefox", "librewolf", "LibreWolf", &[".librewolf", ".config/librewolf/librewolf"]),
];

impl Browser {
    /// The folder of its profiles, once it was opened here.
    fn folder(&self, home: &Path) -> Option<PathBuf> {
        let mut folders = self.folders.iter().map(|f| home.join(f));
        folders.find(|f| f.join("profiles.ini").exists() || f.join("Local State").exists())
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// Those that were opened here at least once: identifier and name.
pub fn here() -> Vec<(&'static str, &'static str)> {
    found(&home())
}

fn found(home: &Path) -> Vec<(&'static str, &'static str)> {
    BROWSERS.iter().filter(|b| b.folder(home).is_some()).map(|b| (b.id, b.name)).collect()
}

/// What yt-dlp is given to find it. Only for one of the list: the setting comes from a file anybody can edit.
pub fn for_ytdlp(id: &str) -> Option<String> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    named(id, &home(), &desktop)
}

fn named(id: &str, home: &Path, desktop: &str) -> Option<String> {
    let browser = BROWSERS.iter().find(|b| b.id == id)?;
    let folder = browser.folder(home)?;
    let kind = browser.from.unwrap_or(browser.id);
    // The browsers made from Chromium lock their cookies with a key of the keyring. yt-dlp looks for it only on the
    // desktops it knows: on the others it has to be told. KDE has its own, which it finds.
    let keyring = kind != "firefox" && !desktop.split(':').any(|d| d.eq_ignore_ascii_case("kde"));
    let mut found = kind.to_owned();
    if keyring {
        found.push_str("+gnomekeyring");
    }
    if browser.from.is_some() {
        found.push(':');
        found.push_str(folder.to_str()?);
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_is_offered_once_it_was_opened() {
        let home = std::env::temp_dir().join(format!("bunker-browsers-{}", std::process::id()));
        for (folder, file) in [
            (".mozilla/firefox", "profiles.ini"),
            (".config/net.imput.helium", "Local State"),
            // Password managers leave this one behind.
            (".config/opera", "NativeMessagingHosts"),
        ] {
            std::fs::create_dir_all(home.join(folder)).unwrap();
            std::fs::write(home.join(folder).join(file), "").unwrap();
        }
        assert_eq!(found(&home), [("firefox", "Firefox"), ("helium", "Helium")]);
        assert_eq!(named("firefox", &home, "sway").as_deref(), Some("firefox"));
        let folder = home.join(".config/net.imput.helium");
        let helium = |desktop| named("helium", &home, desktop).unwrap();
        assert_eq!(helium("sway:wlroots"), format!("chromium+gnomekeyring:{}", folder.display()));
        assert_eq!(helium("KDE"), format!("chromium:{}", folder.display()));
        assert_eq!((named("opera", &home, ""), named("brave:/etc", &home, "")), (None, None));
        std::fs::remove_dir_all(&home).unwrap();
    }
}
