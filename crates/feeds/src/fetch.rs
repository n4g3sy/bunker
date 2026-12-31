//! Downloads to a file, never to memory: guides weigh tens of megabytes, compressed.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::time::Duration;

use flate2::bufread::MultiGzDecoder;
pub use reqwest::Client;
use reqwest::StatusCode;
use reqwest::header::{ETAG, HeaderMap, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED};
use tv::playlist::Address;
use url::Url;

use crate::{Error, Result};

/// Of a download, as it travels.
const MOST: u64 = 1 << 30;
/// Of a file, once decompressed. A small file can hide an endless one.
const MOST_INSIDE: u64 = 8 << 30;

/// What the server said about the copy we have, to ask only for a newer one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Version {
    pub etag: Option<String>,
    pub modified: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Fetched {
    New(Version),
    Same,
}

pub fn client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("Bunker/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        // Some servers write the whole playlist before they send its first byte.
        .read_timeout(Duration::from_secs(90))
        // Otherwise a redirection tells the next server the address, and the login in it.
        .referer(false)
        .build()?)
}

/// Of a file that is kept in memory.
const MOST_SMALL: usize = 8 << 20;

/// The bytes of a small file, such as the logo of a channel. It can be on any server: it is asked for without a login.
pub async fn small(client: &Client, address: &str) -> Result<Vec<u8>> {
    let mut answer = client.get(web(&Address::new(address))?).timeout(Duration::from_secs(20)).send().await?;
    if !answer.status().is_success() {
        return Err(Error::Refused(answer.status().as_u16()));
    }
    let mut bytes = Vec::new();
    while let Some(piece) = answer.chunk().await? {
        if bytes.len() + piece.len() > MOST_SMALL {
            return Err(Error::TooBig);
        }
        bytes.extend_from_slice(&piece);
    }
    Ok(bytes)
}

/// The address, if it is one a file can be downloaded from.
pub(crate) fn web(address: &Address) -> Result<Url> {
    let url = Url::parse(address.reveal().trim()).map_err(|_| Error::BadAddress)?;
    if matches!(url.scheme(), "http" | "https") { Ok(url) } else { Err(Error::BadAddress) }
}

/// Downloads into `file`, unless the server says that `have` is still the latest.
pub async fn fetch(client: &Client, address: &Address, have: &Version, file: &mut File) -> Result<Fetched> {
    let mut request = client.get(web(address)?);
    if let Some(etag) = &have.etag {
        request = request.header(IF_NONE_MATCH, etag);
    }
    if let Some(modified) = &have.modified {
        request = request.header(IF_MODIFIED_SINCE, modified);
    }
    let mut answer = request.send().await?;
    match answer.status() {
        StatusCode::NOT_MODIFIED => return Ok(Fetched::Same),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(Error::Login),
        status if !status.is_success() => return Err(Error::Refused(status.as_u16())),
        _ => {}
    }
    let version = version(answer.headers());
    let mut size = 0;
    while let Some(piece) = answer.chunk().await? {
        size += piece.len() as u64;
        if size > MOST {
            return Err(Error::TooBig);
        }
        file.write_all(&piece)?;
    }
    Ok(Fetched::New(version))
}

fn version(headers: &HeaderMap) -> Version {
    let get = |name| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    Version { etag: get(ETAG), modified: get(LAST_MODIFIED) }
}

/// Opens a file that may be gzipped. Its first bytes say so: names and headers often lie.
pub fn open(path: &Path) -> Result<Box<dyn BufRead + Send>> {
    reader(File::open(path)?)
}

pub(crate) fn reader(file: File) -> Result<Box<dyn BufRead + Send>> {
    let mut file = BufReader::with_capacity(1 << 16, file);
    Ok(if file.fill_buf()?.starts_with(&[0x1f, 0x8b]) {
        Box::new(BufReader::with_capacity(1 << 16, MultiGzDecoder::new(file).take(MOST_INSIDE)))
    } else {
        Box::new(file.take(MOST_INSIDE))
    })
}
