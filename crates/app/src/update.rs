//! Whether a newer Bunker is out, and its installation when the user asks for it.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use feeds::fetch::{Client, Version, fetch, small};
use gpui::{App, Global};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tv::playlist::Address;

pub const HERE: &str = env!("CARGO_PKG_VERSION");
/// The last release that is not a draft nor a trial.
pub const LATEST: &str = "https://api.github.com/repos/n4g3sy/bunker/releases/latest";
/// What the user opens: what changed, and the packages.
pub const PAGE: &str = "https://github.com/n4g3sy/bunker/releases/latest";
const FILES: &str = "https://github.com/n4g3sy/bunker/releases/download";
const FLATPAK: &str = "bunker.flatpak";
/// Where the packages put the app, and what updates it: see `packaging/update`.
pub const PROGRAM: &str = "/usr/bin/bunker";
const HELPER: &str = "/usr/lib/bunker/update";
/// As the app opens, once its window is there.
pub const FIRST: Duration = Duration::from_secs(1);
/// While the app stays open.
pub const AGAIN: Duration = Duration::from_secs(24 * 3600);

/// What is known of it, for the settings and for the menu.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Update {
    #[default]
    Unknown,
    Asking,
    /// Nothing newer.
    None,
    /// The version that is out.
    Out(String),
    /// It is being downloaded and installed.
    Coming(String),
    /// It is installed: the next start has it.
    Ready(String),
    /// The software app of the desktop has it, and installs it.
    Handed(String),
    /// It could not be installed.
    Stuck(String),
    Failed,
}

/// How this Bunker can be updated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The package manager does it, after asking for the password.
    Package,
    /// The sandbox cannot: the software app of the desktop does it.
    Flatpak,
    /// Built by hand, for one: the user sees to it.
    Page,
}

/// To know before an update, which takes the program of the running app away.
pub fn way() -> Way {
    if Path::new("/.flatpak-info").exists() {
        return Way::Flatpak;
    }
    let ours = std::env::current_exe().is_ok_and(|exe| exe == Path::new(PROGRAM));
    if ours && Path::new(HELPER).exists() { Way::Package } else { Way::Page }
}

impl Global for Update {}

impl Update {
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_default()
    }

    /// The newer version, wherever it is.
    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Out(v) | Self::Coming(v) | Self::Ready(v) | Self::Handed(v) | Self::Stuck(v) => Some(v),
            Self::Unknown | Self::Asking | Self::None | Self::Failed => None,
        }
    }

    pub fn is_out(cx: &App) -> bool {
        cx.try_global::<Self>().is_some_and(|update| update.version().is_some())
    }

    /// Nothing to ask for meanwhile.
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Asking | Self::Coming(_) | Self::Ready(_) | Self::Handed(_))
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
}

/// Asks for the last release.
pub async fn look(client: &Client, address: &str) -> Update {
    let answer = match small(client, address).await {
        Ok(answer) => answer,
        // Nothing is released yet.
        Err(feeds::Error::Refused(404)) => return Update::None,
        Err(error) => {
            log::warn!("no answer about updates: {error}");
            return Update::Failed;
        }
    };
    let release = serde_json::from_slice::<Release>(&answer).ok();
    match release.and_then(|r| numbers(&r.tag_name)) {
        Some(out) if Some(out) > numbers(HERE) => Update::Out(out.map(|n| n.to_string()).join(".")),
        Some(_) => Update::None,
        None => {
            log::warn!("the last release has no version");
            Update::Failed
        }
    }
}

/// `v1.2.3` as numbers. Nothing for any other name.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let version = version.strip_prefix('v').unwrap_or(version);
    let all: Vec<u32> = version.split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    all.try_into().ok()
}

/// Has the package manager install it. The desktop asks for the password.
pub fn install(version: String) -> Update {
    let ran = Command::new("pkexec").args([HELPER, &version]).stdin(Stdio::null()).output();
    match ran {
        Ok(ran) if ran.status.success() => Update::Ready(version),
        // The user closed the question.
        Ok(ran) if ran.status.code() == Some(126) => Update::Out(version),
        Ok(ran) => {
            log::error!("the update was not installed, {}: {}", ran.status, String::from_utf8_lossy(&ran.stderr));
            Update::Stuck(version)
        }
        Err(error) => {
            log::error!("the update was not installed: {error}");
            Update::Stuck(version)
        }
    }
}

/// Downloads the Flatpak of a version into `dir`.
pub async fn download(client: &Client, version: &str, dir: &Path) -> Result<PathBuf, String> {
    download_from(client, &format!("{FILES}/v{version}"), dir).await
}

async fn download_from(client: &Client, from: &str, dir: &Path) -> Result<PathBuf, String> {
    let sums = small(client, &format!("{from}/SHA256SUMS")).await.map_err(|e| e.to_string())?;
    let sums = String::from_utf8_lossy(&sums);
    let wanted = sums.lines().find_map(|line| line.strip_suffix(FLATPAK)).ok_or("no checksum")?.trim().to_owned();
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(FLATPAK);
    let mut file = File::create(&path).map_err(|e| e.to_string())?;
    let address = Address::new(format!("{from}/{FLATPAK}"));
    fetch(client, &address, &Version::default(), &mut file).await.map_err(|e| e.to_string())?;
    let sum = {
        let path = path.clone();
        tokio::task::spawn_blocking(move || sum_of(&path)).await.map_err(|e| e.to_string())?
    };
    if sum.map_err(|e| e.to_string())? != wanted {
        _ = std::fs::remove_file(&path);
        return Err("the file is not the one of the release".to_owned());
    }
    Ok(path)
}

fn sum_of(path: &Path) -> std::io::Result<String> {
    let (mut file, mut sum) = (File::open(path)?, Sha256::new());
    let mut piece = vec![0; 1 << 16];
    loop {
        match std::io::Read::read(&mut file, &mut piece)? {
            0 => break,
            n => sum.update(&piece[..n]),
        }
    }
    Ok(sum.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::io::{Read, Write};

    use super::*;

    /// What is understood of a server that answers this.
    fn told(status: &str, body: &str) -> Update {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/latest", server.local_addr().unwrap());
        let answer = format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
        let served = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            _ = stream.read(&mut [0; 4096]).unwrap();
            stream.write_all(answer.as_bytes()).unwrap();
        });
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let update = runtime.block_on(look(&feeds::fetch::client().unwrap(), &address));
        served.join().unwrap();
        update
    }

    #[test]
    fn only_a_newer_release_is_an_update() {
        let tag = |tag: &str| told("200 OK", &format!(r#"{{"tag_name":"{tag}","draft":false}}"#));
        assert_eq!(tag("v999.0.1"), Update::Out("999.0.1".into()));
        assert_eq!(tag(HERE), Update::None);
        assert_eq!(tag("v0.0.9"), Update::None);
        assert_eq!(tag("nightly"), Update::Failed);
        assert_eq!(told("404 Not Found", "{}"), Update::None, "nothing is released yet");
        assert_eq!(told("403 Forbidden", "{}"), Update::Failed);
        assert_eq!(told("200 OK", "<html>"), Update::Failed);
    }

    #[test]
    fn only_the_file_of_the_release_is_kept() {
        let brought = |sum: &str| {
            let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let from = format!("http://{}", server.local_addr().unwrap());
            let sums = format!("00  bunker-amd64.deb\n{sum}  bunker.flatpak\n");
            let served = std::thread::spawn(move || {
                for body in [sums.as_str(), "abc"] {
                    let (mut stream, _) = server.accept().unwrap();
                    _ = stream.read(&mut [0; 4096]).unwrap();
                    let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close", body.len());
                    stream.write_all(format!("{head}\r\n\r\n{body}").as_bytes()).unwrap();
                }
            });
            let dir = std::env::temp_dir().join(format!("bunker-update-{}", std::process::id()));
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let got = runtime.block_on(download_from(&feeds::fetch::client().unwrap(), &from, &dir));
            served.join().unwrap();
            let kept = std::fs::read(dir.join(FLATPAK)).ok();
            std::fs::remove_dir_all(&dir).unwrap();
            (got.is_ok(), kept)
        };
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(brought(abc), (true, Some(b"abc".to_vec())));
        assert_eq!(brought(&abc.replace('b', "c")), (false, None));
    }

    #[test]
    fn versions_are_numbers() {
        assert!(numbers("v0.10.0") > numbers("0.9.12"));
        assert_eq!(numbers("1.0"), None);
        assert_eq!(numbers("1.0.0-beta"), None);
        assert!(numbers(HERE).is_some(), "this version could never be compared");
    }
}
