//! Whether a newer Bunker is out. It is only said: the packages install themselves nowhere, the user does.

use std::time::Duration;

use feeds::fetch::{Client, small};
use gpui::{App, Global};
use serde::Deserialize;

pub const HERE: &str = env!("CARGO_PKG_VERSION");
/// The last release that is not a draft nor a trial.
pub const LATEST: &str = "https://api.github.com/repos/n4g3sy/bunker/releases/latest";
/// What the user opens: what changed, and the packages.
pub const PAGE: &str = "https://github.com/n4g3sy/bunker/releases/latest";
/// After the app opens, which has more urgent things to ask the network.
pub const FIRST: Duration = Duration::from_secs(10);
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
    Failed,
}

impl Global for Update {}

impl Update {
    pub fn get(cx: &App) -> Self {
        cx.try_global::<Self>().cloned().unwrap_or_default()
    }

    pub fn is_out(cx: &App) -> bool {
        matches!(cx.try_global::<Self>(), Some(Self::Out(_)))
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
    match release.and_then(|r| Some((numbers(&r.tag_name)?, r.tag_name))) {
        Some((out, tag)) if Some(out) > numbers(HERE) => Update::Out(tag.trim_start_matches('v').to_owned()),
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
    fn versions_are_numbers() {
        assert!(numbers("v0.10.0") > numbers("0.9.12"));
        assert_eq!(numbers("1.0"), None);
        assert_eq!(numbers("1.0.0-beta"), None);
        assert!(numbers(HERE).is_some(), "this version could never be compared");
    }
}
