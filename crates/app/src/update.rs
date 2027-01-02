//! Whether a newer Bunker is out, and its installation when the user asks for it.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use feeds::fetch::{Client, Version, fetch, small};
use gpui::{App, Global};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tv::playlist::Address;

pub const HERE: &str = env!("CARGO_PKG_VERSION");
/// The last releases, without the drafts.
pub const RELEASES: &str = "https://api.github.com/repos/n4g3sy/bunker/releases?per_page=20";
const FILES: &str = "https://github.com/n4g3sy/bunker/releases/download";
/// The first one was made for x86_64 alone, and kept its name.
const FLATPAK: &str = if cfg!(target_arch = "aarch64") { "bunker-aarch64.flatpak" } else { "bunker.flatpak" };
/// Where the packages put the app, and what updates it: see `packaging/update`.
pub const PROGRAM: &str = "/usr/bin/bunker";
const HELPER: &str = "/usr/lib/bunker/update";
/// Who signs the releases, in the Flatpak. The helper has its own.
const SIGNERS: &str = "/app/lib/bunker/signers";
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
    #[serde(default)]
    prerelease: bool,
}

/// What the user opens: what changed in a version, and its packages.
pub fn page(version: &str) -> String {
    format!("https://github.com/n4g3sy/bunker/releases/tag/v{version}")
}

/// The newest release. The ones still being tried only count while there are no others.
fn newest(releases: &[Release]) -> Option<[u32; 3]> {
    let of = |trial| releases.iter().filter(|r| r.prerelease == trial).filter_map(|r| numbers(&r.tag_name)).max();
    of(false).or_else(|| of(true))
}

/// Asks for the last release.
pub async fn look(client: &Client, address: &str) -> Update {
    let answer = match small(client, address).await {
        Ok(answer) => answer,
        Err(error) => {
            log::warn!("no answer about updates: {error}");
            return Update::Failed;
        }
    };
    let releases = serde_json::from_slice::<Vec<Release>>(&answer).unwrap_or_default();
    match newest(&releases) {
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
    download_from(client, &format!("{FILES}/v{version}"), version, dir, Path::new(SIGNERS)).await
}

async fn download_from(
    client: &Client,
    from: &str,
    version: &str,
    dir: &Path,
    signers: &Path,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let sums = small(client, &format!("{from}/SHA256SUMS")).await.map_err(|e| e.to_string())?;
    let signature = small(client, &format!("{from}/SHA256SUMS.sig")).await.map_err(|e| format!("no signature: {e}"))?;
    let kept = dir.join("SHA256SUMS.sig");
    std::fs::write(&kept, signature).map_err(|e| e.to_string())?;
    signed(&sums, &kept, signers)?;
    let sums = String::from_utf8_lossy(&sums);
    // An older release is signed too: it must not pass for this one.
    if sums.lines().next() != Some(&format!("# Bunker {version}")) {
        return Err("the signature is that of another version".to_owned());
    }
    let wanted = sums.lines().find_map(|line| line.strip_suffix(&format!("  {FLATPAK}"))).ok_or("no checksum")?;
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

/// Whether the key of the releases signed this. Its other half was never on GitHub: see `docs/releasing.md`.
fn signed(text: &[u8], signature: &Path, signers: &Path) -> Result<(), String> {
    let mut asked = Command::new("ssh-keygen")
        .args(["-Y", "verify", "-I", "bunker", "-n", "bunker-release", "-f"])
        .arg(signers)
        .arg("-s")
        .arg(signature)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("the signature cannot be checked: {e}"))?;
    if let Some(mut input) = asked.stdin.take() {
        // It closes early when it refuses, which its answer tells.
        _ = input.write_all(text);
    }
    match asked.wait() {
        Ok(status) if status.success() => Ok(()),
        _ => Err("the signature is not that of Bunker".to_owned()),
    }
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

    use std::io::Read;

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
        let tag = |tag: &str| told("200 OK", &format!(r#"[{{"tag_name":"{tag}","draft":false}}]"#));
        assert_eq!(tag("v999.0.1"), Update::Out("999.0.1".into()));
        assert_eq!(tag(HERE), Update::None);
        assert_eq!(tag("v0.0.9"), Update::None);
        assert_eq!(tag("nightly"), Update::Failed);
        let both = r#"[{"tag_name":"v999.1.0","prerelease":true},{"tag_name":"v999.0.1","prerelease":false}]"#;
        assert_eq!(told("200 OK", both), Update::Out("999.0.1".into()));
        let trials = r#"[{"tag_name":"v999.0.9","prerelease":true},{"tag_name":"v999.0.10","prerelease":true}]"#;
        assert_eq!(told("200 OK", trials), Update::Out("999.0.10".into()), "there is nothing else yet");
        assert_eq!(told("403 Forbidden", "{}"), Update::Failed);
        assert_eq!(told("200 OK", "<html>"), Update::Failed);
    }

    /// What is kept of a release whose files are these, when version 2.0.0 is asked for.
    fn brought(dir: &Path, sums: &str, signature: Option<&[u8]>) -> Option<Vec<u8>> {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let from = format!("http://{}", server.local_addr().unwrap());
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let (sums, signature) = (sums.to_owned(), signature.map(<[u8]>::to_vec));
        std::thread::spawn(move || {
            while let Ok((mut stream, _)) = server.accept() {
                let mut asked = [0; 4096];
                let n = stream.read(&mut asked).unwrap();
                let asked = String::from_utf8_lossy(&asked[..n]);
                let body = match asked.split(' ').nth(1).unwrap() {
                    "/SHA256SUMS" => Some(sums.clone().into_bytes()),
                    "/SHA256SUMS.sig" => signature.clone(),
                    _ => Some(b"abc".to_vec()),
                };
                let status = if body.is_some() { "200 OK" } else { "404 Not Found" };
                let body = body.unwrap_or_default();
                let head = format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close", body.len());
                _ = stream.write_all(&[format!("{head}\r\n\r\n").as_bytes(), &body].concat());
            }
        });
        let (into, signers) = (dir.join("got"), dir.join("signers"));
        let client = feeds::fetch::client().unwrap();
        let got = runtime.block_on(download_from(&client, &from, "2.0.0", &into, &signers));
        let kept = std::fs::read(into.join(FLATPAK)).ok();
        _ = std::fs::remove_dir_all(&into);
        assert_eq!(got.is_ok(), kept.is_some(), "{got:?}");
        kept
    }

    #[test]
    fn only_what_bunker_signed_is_kept() {
        let dir = std::env::temp_dir().join(format!("bunker-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| {
            let ran = Command::new("ssh-keygen").current_dir(&dir).args(args).stdin(Stdio::null()).output().unwrap();
            assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
        };
        for key in ["ours", "theirs"] {
            run(&["-q", "-t", "ed25519", "-N", "", "-f", key]);
        }
        let public = std::fs::read_to_string(dir.join("ours.pub")).unwrap();
        std::fs::write(dir.join("signers"), format!("bunker namespaces=\"bunker-release\" {public}")).unwrap();
        let sign = |key: &str, purpose: &str, text: &str| {
            std::fs::write(dir.join("text"), text).unwrap();
            _ = std::fs::remove_file(dir.join("text.sig"));
            run(&["-q", "-Y", "sign", "-f", key, "-n", purpose, "text"]);
            std::fs::read(dir.join("text.sig")).unwrap()
        };
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let sums = |version: &str, sum: &str| format!("# Bunker {version}\n00  bunker-amd64.deb\n{sum}  {FLATPAK}\n");
        let good = sums("2.0.0", abc);
        let signature = sign("ours", "bunker-release", &good);
        assert_eq!(brought(&dir, &good, Some(&signature)), Some(b"abc".to_vec()));
        assert_eq!(brought(&dir, &good, None), None, "not signed");
        assert_eq!(brought(&dir, &good, Some(b"")), None, "an empty signature");
        assert_eq!(brought(&dir, &format!("{good}\n"), Some(&signature)), None, "changed since");
        assert_eq!(brought(&dir, &good, Some(&sign("theirs", "bunker-release", &good))), None, "another key");
        assert_eq!(brought(&dir, &good, Some(&sign("ours", "file", &good))), None, "signed for something else");
        let old = sums("1.9.0", abc);
        assert_eq!(brought(&dir, &old, Some(&sign("ours", "bunker-release", &old))), None, "an older release");
        let other = sums("2.0.0", &abc.replace('b', "c"));
        assert_eq!(brought(&dir, &other, Some(&sign("ours", "bunker-release", &other))), None, "another file");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn versions_are_numbers() {
        assert!(numbers("v0.10.0") > numbers("0.9.12"));
        assert_eq!(numbers("1.0"), None);
        assert_eq!(numbers("1.0.0-beta"), None);
        assert!(numbers(HERE).is_some(), "this version could never be compared");
    }
}
