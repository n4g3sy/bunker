//! The video files behind the invented titles, and the way they are sent.

use std::collections::HashMap;
use std::io::{Read, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::problem::Problem;

const CHUNK: u64 = 128 * 1024;

pub(crate) struct Media {
    dir: PathBuf,
    durations: Mutex<HashMap<String, Option<f64>>>,
    sounds: Mutex<HashMap<String, usize>>,
}

impl Media {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, durations: Mutex::default(), sounds: Mutex::default() }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// What stands for a conversion to `height` lines: `film.480p.mkv` next to `film.mkv` when there is one, for a
    /// quality that can be seen, the file itself otherwise.
    pub fn at_height(&self, name: &str, height: u32) -> PathBuf {
        let smaller = self.path(&name.replace(".mkv", &format!(".{height}p.mkv")));
        if smaller.exists() { smaller } else { self.path(name) }
    }

    pub fn size(&self, name: &str) -> u64 {
        std::fs::metadata(self.path(name)).map_or(0, |m| m.len())
    }

    /// Seconds, read from the file header; `None` when the file is absent or not Matroska.
    pub fn duration(&self, name: &str) -> Option<f64> {
        let mut known = self.durations.lock().unwrap_or_else(PoisonError::into_inner);
        *known.entry(name.to_owned()).or_insert_with(|| matroska_duration(&self.path(name)))
    }

    /// How many sound tracks the file holds, read from its header.
    pub fn sounds(&self, name: &str) -> usize {
        let mut known = self.sounds.lock().unwrap_or_else(PoisonError::into_inner);
        *known.entry(name.to_owned()).or_insert_with(|| matroska_sounds(&self.path(name)).unwrap_or_default())
    }
}

/// AAC is the only sound of the test files.
fn matroska_sounds(path: &Path) -> Option<usize> {
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(64 * 1024).read_to_end(&mut head).ok()?;
    Some(head.windows(5).filter(|w| w == b"A_AAC").count())
}

/// Finds `Segment/Info/Duration` without a demuxer: the element sits in the first kilobytes.
fn matroska_duration(path: &Path) -> Option<f64> {
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(64 * 1024).read_to_end(&mut head).ok()?;
    // The seek index names the Info element too, so try every occurrence.
    (0..head.len()).filter(|&i| head[i..].starts_with(&[0x15, 0x49, 0xA9, 0x66])).find_map(|i| {
        let info = &head[i..head.len().min(i + 256)];
        let scale =
            element(info, &[0x2A, 0xD7, 0xB1]).map(|v| v.iter().fold(0_u64, |acc, &b| acc << 8 | u64::from(b)))?;
        let duration = element(info, &[0x44, 0x89])?;
        let ticks = match duration.len() {
            4 => f64::from(f32::from_be_bytes(duration.try_into().ok()?)),
            8 => f64::from_be_bytes(duration.try_into().ok()?),
            _ => return None,
        };
        Some(ticks * scale as f64 / 1e9)
    })
}

/// The payload of the first short element with this id.
fn element<'a>(within: &'a [u8], id: &[u8]) -> Option<&'a [u8]> {
    let start = within.windows(id.len()).position(|w| w == id)? + id.len();
    let size = *within.get(start)?;
    // Only one byte sizes: both elements read here are at most eight bytes long.
    let size = usize::from(size.checked_sub(0x80)?);
    within.get(start + 1..start + 1 + size)
}

/// The bytes a `Range` header asks for, `None` when it cannot be satisfied.
fn parse_range(value: &str, len: u64) -> Option<(u64, u64)> {
    let (from, to) = value.strip_prefix("bytes=")?.split_once('-')?;
    let last = len.checked_sub(1)?;
    if from.is_empty() {
        let suffix: u64 = to.parse().ok()?;
        return (suffix > 0).then_some((len.saturating_sub(suffix), last));
    }
    let from: u64 = from.parse().ok()?;
    let to = if to.is_empty() { last } else { to.parse::<u64>().ok()?.min(last) };
    (from <= to).then_some((from, to))
}

/// Sends a file, honouring a single byte range.
pub(crate) async fn serve_file(
    path: &Path,
    content_type: &'static str,
    headers: &HeaderMap,
) -> Result<Response, Problem> {
    let missing = || Problem::not_found("The media file is not on this server. Start it with --media.");
    let mut file = tokio::fs::File::open(path).await.map_err(|_| missing())?;
    let about = file.metadata().await.map_err(|_| missing())?;
    let len = about.len();
    let made = about.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
    let version = format!("\"{len:x}-{:x}\"", made.as_nanos());
    // The rest of another file is of no use: the whole of this one is sent.
    let same = headers.get(header::IF_RANGE).is_none_or(|v| v.as_bytes() == version.as_bytes());
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).filter(|_| same);
    let (status, from, to) = match range {
        None => (StatusCode::OK, 0, len.saturating_sub(1)),
        Some(value) => match parse_range(value, len) {
            Some((from, to)) => (StatusCode::PARTIAL_CONTENT, from, to),
            None => {
                return Ok((StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{len}"))])
                    .into_response());
            }
        },
    };
    let wanted = if len == 0 { 0 } else { to - from + 1 };
    file.seek(SeekFrom::Start(from)).await.map_err(|_| missing())?;
    let chunks = futures_util::stream::unfold((file, wanted), |(mut file, left)| async move {
        if left == 0 {
            return None;
        }
        let mut buffer = vec![0; usize::try_from(left.min(CHUNK)).unwrap_or_default()];
        match file.read(&mut buffer).await {
            Ok(0) => None,
            Ok(n) => {
                buffer.truncate(n);
                Some((Ok(Bytes::from(buffer)), (file, left - n as u64)))
            }
            Err(error) => Some((Err(error), (file, 0))),
        }
    });
    let mut response = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, version)
        .header(header::CONTENT_LENGTH, wanted);
    if status == StatusCode::PARTIAL_CONTENT {
        response = response.header(header::CONTENT_RANGE, format!("bytes {from}-{to}/{len}"));
    }
    response.body(Body::from_stream(chunks)).map_err(|_| Problem::internal())
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-9", 100), Some((0, 9)));
        assert_eq!(parse_range("bytes=90-", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_range("bytes=50-500", 100), Some((50, 99)));
        assert_eq!(parse_range("bytes=100-", 100), None);
        assert_eq!(parse_range("bytes=9-0", 100), None);
    }
}
