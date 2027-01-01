//! A report of a problem: the form on GitHub, filled in with what the app knows of this PC. Nothing is posted until the
//! user does it there.
//!
//! The reports are public. What is filled in comes from a short list: names of the app itself, of the system and of the
//! graphics card. A text from a server, a playlist or a file never gets here.

use std::path::Path;

use gpui::prelude::*;
use gpui::{App, Div, ElementId, Stateful, Window};
use silo::Url;
use ui::night;
use ui::theme::Type;

use crate::i18n::tr;
use crate::live::look::press;
use crate::update;

/// The fields are in `.github/ISSUE_TEMPLATE/bug.yml`, under the names used here.
const FORM: &str = "https://github.com/n4g3sy/bunker/issues/new?template=bug.yml";

/// What went wrong, in words that are safe to publish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    /// A text of the app: `'static`, so that no name or address can be in it.
    said: &'static str,
    code: Option<String>,
}

impl Fault {
    pub fn new(said: &'static str) -> Self {
        Self { said, code: None }
    }

    /// With a name for the cause. Anything that does not look like one is left out.
    pub fn coded(said: &'static str, code: &str) -> Self {
        Self { said, code: name(code) }
    }

    pub fn said(&self) -> &'static str {
        self.said
    }

    /// None for what is not for Bunker to repair: no network, a session that is over, a right or a title that the user
    /// does not have.
    pub fn of_silo(said: &'static str, error: &silo::Error) -> Option<Self> {
        let code = match error {
            silo::Error::Offline | silo::Error::SignedOut | silo::Error::Locked | silo::Error::NotSilo => return None,
            silo::Error::Refused { status: 401 | 403 | 404 | 409 | 429, .. } => return None,
            silo::Error::Refused { status, kind, .. } => match name(kind) {
                Some(kind) => format!("Silo {status} {kind}"),
                None => format!("Silo {status}"),
            },
            // The rest of it may quote the answer.
            silo::Error::Unexpected(_) => "Silo unexpected answer".to_owned(),
        };
        Some(Self { said, code: Some(code) })
    }

    /// Same for a playlist, a guide or the matches.
    pub fn of_feed(said: &'static str, error: &feeds::Error) -> Option<Self> {
        use feeds::Error;
        let code = match error {
            Error::BadAddress | Error::Offline | Error::Login | Error::Gone => return None,
            Error::Refused(status) => format!("refused {status}"),
            Error::TooBig => "too big".to_owned(),
            Error::NoChannels => "no channels".to_owned(),
            Error::NoProgrammes => "no programmes".to_owned(),
            Error::Unexpected => "unexpected answer".to_owned(),
            Error::TooNew => "newer database".to_owned(),
            Error::Guide(error) => format!("guide: {error}"),
            // Both can name a file in the folder of the user.
            Error::Io(error) => format!("file: {:?}", error.kind()),
            Error::Sql(error) => format!("database: {:?}", error.sqlite_error_code()),
        };
        Some(Self { said, code: Some(code) })
    }

    /// Same for a channel, from what mpv said as it gave up. A stream that ends or does not load is for the provider.
    pub fn of_channel(said: &'static str, why: &str) -> Option<Self> {
        let number: u8 = why.strip_prefix("Raw(-")?.strip_suffix(')')?.parse().ok()?;
        (number != LOADING_FAILED).then(|| Self { said, code: Some(format!("mpv error {number}")) })
    }
}

/// `MPV_ERROR_LOADING_FAILED`, without its sign.
const LOADING_FAILED: u8 = 13;

/// A code of a program, such as `load_failed`.
fn name(code: &str) -> Option<String> {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    (!code.is_empty() && code.len() <= 48 && code.chars().all(plain)).then(|| code.to_owned())
}

/// What is known of this PC. What is not known stays empty in the form.
#[derive(Debug, Default)]
struct Facts {
    package: Option<&'static str>,
    distro: Option<String>,
    desktop: Option<String>,
    graphics: Option<String>,
}

impl Facts {
    fn here(window: &Window) -> Self {
        let sandbox = Path::new("/.flatpak-info").exists();
        // In the sandbox, its own file tells of the runtime.
        let system = if sandbox { "/run/host/os-release" } else { "/etc/os-release" };
        let system = std::fs::read_to_string(system).unwrap_or_default();
        // After an update, the name of the running program has an end of its own.
        let installed = std::env::current_exe().is_ok_and(|exe| exe.to_string_lossy().starts_with(update::PROGRAM));
        let variable = |name| std::env::var(name).unwrap_or_default();
        Self {
            package: match (sandbox, installed) {
                (true, _) => Some("Flatpak"),
                (_, true) => package(&system),
                _ => Some("Built from source"),
            },
            distro: entry(&system, "PRETTY_NAME").map(str::to_owned),
            desktop: desktop(&variable("XDG_CURRENT_DESKTOP"), &variable("KDE_SESSION_VERSION")),
            graphics: window.gpu_specs().map(|gpu| match gpu.driver_info.is_empty() {
                true => gpu.device_name,
                false => format!("{}, {}", gpu.device_name, gpu.driver_info),
            }),
        }
    }

    fn address(&self, fault: Option<&Fault>) -> String {
        let Ok(mut address) = Url::parse(FORM) else { return FORM.to_owned() };
        {
            let mut fields = address.query_pairs_mut();
            let version = match self.package {
                // GitHub may not take the answer of a list from an address: it is read here then.
                Some(package) => format!("{} ({package})", update::HERE),
                None => update::HERE.to_owned(),
            };
            fields.append_pair("version", &version);
            let known = [
                ("package", self.package),
                ("distro", self.distro.as_deref()),
                ("desktop", self.desktop.as_deref()),
                ("graphics", self.graphics.as_deref()),
            ];
            for (field, value) in known {
                if let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) {
                    fields.append_pair(field, value);
                }
            }
            if let Some(Fault { said, code }) = fault {
                let code = code.as_ref().map(|code| format!("\nCode: {code}")).unwrap_or_default();
                fields.append_pair("logs", &format!("Bunker said: {said}{code}"));
            }
        }
        address.into()
    }
}

/// A value of `/etc/os-release`.
fn entry<'a>(system: &'a str, name: &str) -> Option<&'a str> {
    let value = system.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('='))?;
    Some(value.trim().trim_matches(['"', '\''])).filter(|value| !value.is_empty())
}

/// The package of this distro, by its name in the form.
fn package(system: &str) -> Option<&'static str> {
    let family = [entry(system, "ID"), entry(system, "ID_LIKE")];
    family.into_iter().flatten().flat_map(str::split_whitespace).find_map(|id| match id {
        "arch" => Some("Arch package"),
        "debian" | "ubuntu" => Some("Debian or Ubuntu package (.deb)"),
        "fedora" => Some("Fedora package (.rpm)"),
        _ => None,
    })
}

/// `ubuntu:GNOME` is GNOME. Only Plasma tells its version, and only the first number.
fn desktop(names: &str, plasma: &str) -> Option<String> {
    match names.rsplit(':').find(|name| !name.is_empty())? {
        "KDE" => Some(format!("KDE Plasma {plasma}").trim_end().to_owned()),
        name => Some(name.to_owned()),
    }
}

/// Opens the form in the browser.
pub fn open(fault: Option<&Fault>, window: &Window, cx: &mut App) {
    cx.open_url(&Facts::here(window).address(fault));
}

/// After a message, in the color of the text around it.
pub fn link(id: impl Into<ElementId>, fault: Fault) -> Stateful<Div> {
    let label = tr("Signaler", "Report this");
    press(id, label)
        .medium(14.)
        .text_color(night::ink())
        .underline()
        .whitespace_nowrap()
        .child(label)
        .on_click(move |_, window, cx| open(Some(&fault), window, cx))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::collections::HashMap;

    use super::*;

    const CACHY: &str = "NAME=\"CachyOS Linux\"\nPRETTY_NAME=\"CachyOS\"\nID=cachyos\nID_LIKE=arch\n";
    const UBUNTU: &str = "PRETTY_NAME=\"Ubuntu 26.04 LTS\"\nID=ubuntu\nID_LIKE=debian\n";
    const FEDORA: &str = "ID=fedora\nPRETTY_NAME='Fedora Linux 43'\n";

    fn fields(facts: &Facts, fault: Option<&Fault>) -> HashMap<String, String> {
        Url::parse(&facts.address(fault)).unwrap().query_pairs().into_owned().collect()
    }

    #[test]
    fn the_form_is_filled_in() {
        let facts = Facts {
            package: package(CACHY),
            distro: entry(CACHY, "PRETTY_NAME").map(str::to_owned),
            desktop: desktop("KDE", "6"),
            graphics: Some("AMD Radeon RX 9070 XT (RADV), Mesa 26.2 & more".into()),
        };
        let fault = Fault::coded("Playback does not start.", "load_failed");
        let got = fields(&facts, Some(&fault));
        assert_eq!(got["template"], "bug.yml");
        assert_eq!(got["version"], format!("{} (Arch package)", update::HERE));
        assert_eq!(got["package"], "Arch package");
        assert_eq!((got["distro"].as_str(), got["desktop"].as_str()), ("CachyOS", "KDE Plasma 6"));
        assert_eq!(got["graphics"], "AMD Radeon RX 9070 XT (RADV), Mesa 26.2 & more");
        assert_eq!(got["logs"], "Bunker said: Playback does not start.\nCode: load_failed");
        // What is not known is not there at all.
        assert_eq!(fields(&Facts::default(), None).len(), 2);
    }

    #[test]
    fn the_system_is_read() {
        assert_eq!(package(UBUNTU), Some("Debian or Ubuntu package (.deb)"));
        assert_eq!(package(FEDORA), Some("Fedora package (.rpm)"));
        assert_eq!((package("ID=nixos"), package("")), (None, None));
        assert_eq!(entry(FEDORA, "PRETTY_NAME"), Some("Fedora Linux 43"));
        assert_eq!(desktop("ubuntu:GNOME", "").as_deref(), Some("GNOME"));
        assert_eq!((desktop("", ""), desktop("KDE", "").as_deref()), (None, Some("KDE Plasma")));
    }

    #[test]
    fn nothing_private_is_in_a_report() {
        let secret = "http://tv.example.org/get.php?username=liam&password=secret";
        let refused = |status, kind: &str| silo::Error::Refused {
            status,
            kind: kind.into(),
            detail: secret.into(),
            retry_after: None,
        };
        let said = "It failed.";
        let silo = |error| Fault::of_silo(said, &error).and_then(|f| f.code);
        assert_eq!(silo(refused(500, "database_busy")).as_deref(), Some("Silo 500 database_busy"));
        assert_eq!(silo(refused(500, secret)).as_deref(), Some("Silo 500"));
        assert_eq!(silo(silo::Error::Unexpected(secret.into())).as_deref(), Some("Silo unexpected answer"));
        assert_eq!(Fault::coded(said, secret).code, None);
        let file = std::io::Error::new(std::io::ErrorKind::NotFound, "/home/liam/list.m3u");
        let feed = |error| Fault::of_feed(said, &error).and_then(|f| f.code);
        assert_eq!(feed(feeds::Error::Io(file)).as_deref(), Some("file: NotFound"));
        let channel = |why| Fault::of_channel(said, why).and_then(|f| f.code);
        assert_eq!(channel("Raw(-17)").as_deref(), Some("mpv error 17"));
        assert_eq!((channel("Raw(-13)"), channel("it ended"), channel(secret)), (None, None, None));
        // Not for Bunker to repair.
        assert_eq!((silo(silo::Error::Offline), silo(refused(403, "forbidden"))), (None, None));
        assert_eq!((feed(feeds::Error::Login), feed(feeds::Error::Offline)), (None, None));
    }
}
