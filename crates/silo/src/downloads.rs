//! Copies kept on this PC. The server keeps a registry of what each device has: this is that registry, and the bytes.

use std::time::Duration;

use reqwest::header::{CONTENT_RANGE, ETAG, IF_RANGE, LAST_MODIFIED, RANGE};
use reqwest::{Method, Response, StatusCode};
use serde_json::json;

use crate::client::Client;
use crate::error::{Error, Result};
use crate::types::{DownloadCapability, DownloadCreated, DownloadEntry, DownloadManifest, List};

pub(crate) const DEVICE: &str = "X-Silo-Device-Id";

/// This installation, as the registry knows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// Letters, digits, `.`, `_`, `:` and `-`. The same for as long as the app is installed.
    pub id: String,
    pub name: String,
}

/// A file on its way.
pub struct Transfer {
    answer: Response,
    /// Where the bytes start: not where they were asked from when the file changed on the server.
    pub from: u64,
    /// Of the whole file, when the server says it.
    pub size: Option<u64>,
    /// Names this version of the file: to ask for the rest of it later.
    pub version: Option<String>,
}

impl Transfer {
    /// The next bytes, None at the end.
    pub async fn next(&mut self) -> Result<Option<impl AsRef<[u8]> + use<>>> {
        Ok(self.answer.chunk().await?)
    }
}

impl Client {
    /// Whether this profile may keep copies.
    pub async fn may_download(&self) -> Result<bool> {
        let can: DownloadCapability = self.get("/capabilities/downloads", &[]).await?;
        Ok(can.enabled && can.allowed && can.file_delivery && can.quality_presets.iter().any(|q| q == "original"))
    }

    /// Everything the server thinks this device has.
    pub async fn downloads(&self, device: &Device) -> Result<Vec<DownloadEntry>> {
        let mut found = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut query = vec![("limit", "100")];
            query.extend(cursor.as_deref().map(|c| ("cursor", c)));
            let page: List<DownloadEntry> = self.device_get("/downloads", &query, device).await?.json().await?;
            cursor = page.next().map(str::to_owned);
            found.extend(page.items);
            if cursor.is_none() {
                return Ok(found);
            }
        }
    }

    /// Registers a film, or an episode of `title`. Without an answer, look at the registry before asking again.
    pub async fn download(&self, device: &Device, title: &str, episode: Option<&str>) -> Result<DownloadEntry> {
        let mut body = json!({ "content_id": title, "quality": "original", "expected_revision": 0 });
        if let Some(episode) = episode {
            body["episode_id"] = episode.into();
        }
        // No capabilities: mpv plays everything, and the file has to come as it is.
        let name: String = device.name.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(100).collect();
        let headers =
            [(DEVICE, device.id.as_str()), ("X-Silo-Device-Name", &name), ("X-Silo-Device-Platform", "linux")];
        let made: DownloadCreated =
            self.with_headers(Method::POST, "/downloads", &[], &headers, Some(&body)).await?.json().await?;
        made.items.into_iter().next().ok_or_else(|| Error::Unexpected("no entry for a download".into()))
    }

    /// What playing the copy without the server needs.
    pub async fn download_manifest(&self, device: &Device, entry: &str) -> Result<DownloadManifest> {
        Ok(self.device_get(&format!("/downloads/{entry}/manifest"), &[], device).await?.json().await?)
    }

    /// A small file the manifest names.
    pub async fn download_asset(&self, device: &Device, address: &str) -> Result<Vec<u8>> {
        // Its path only: the session must not follow an address to another server.
        let url = self.absolute(address)?;
        let path = url.path().split_once("/api/v2").map(|(_, path)| path.to_owned());
        let path = path.filter(|p| p.strip_prefix("/downloads").is_some_and(|p| p.starts_with('/')));
        let path = path.ok_or_else(|| Error::Unexpected("an asset that is not one of a download".into()))?;
        Ok(self.device_get(&path, &[], device).await?.bytes().await?.to_vec())
    }

    /// The file from byte `from` on, if it is still `version`, from the start otherwise.
    pub async fn download_file(
        &self,
        device: &Device,
        entry: &str,
        from: u64,
        version: Option<&str>,
    ) -> Result<Transfer> {
        let range = format!("bytes={from}-");
        let mut headers = vec![(DEVICE, device.id.as_str())];
        if let Some(version) = version.filter(|_| from > 0) {
            headers.extend([(RANGE.as_str(), range.as_str()), (IF_RANGE.as_str(), version)]);
        }
        let path = format!("/downloads/{entry}/file");
        let answer = self.with_headers(Method::GET, &path, &[], &headers, None).await?;
        let text = |name| Some(answer.headers().get(name)?.to_str().ok()?.to_owned());
        // `bytes 100-199/200`
        let range = text(CONTENT_RANGE).filter(|_| answer.status() == StatusCode::PARTIAL_CONTENT);
        let (start, size) = match &range {
            Some(range) => {
                let (start, size) = range.trim_start_matches("bytes ").split_once('/').unwrap_or_default();
                let start = start.split('-').next().and_then(|s| s.parse().ok());
                (start.ok_or_else(|| Error::Unexpected("a range without a start".into()))?, size.parse().ok())
            }
            None => (0, answer.content_length()),
        };
        // A weak one cannot say that the rest belongs to the same bytes.
        let version = text(ETAG).filter(|v| !v.starts_with("W/")).or_else(|| text(LAST_MODIFIED));
        Ok(Transfer { from: start, size, version, answer })
    }

    /// The whole file is on this device since `at`.
    pub async fn downloaded(&self, device: &Device, entry: &str, revision: u64, at: &str) -> Result<()> {
        let body = json!({ "status": "completed", "updated_at": at, "revision": revision });
        self.device(Method::PATCH, &format!("/downloads/{entry}"), device, Some(&body)).await
    }

    /// Prepares again a file the server had cleaned up.
    pub async fn prepare_download(&self, device: &Device, entry: &str) -> Result<()> {
        self.device(Method::POST, &format!("/downloads/{entry}/prepare"), device, None).await
    }

    /// This device no longer has the copy. One that the server does not know is as good.
    pub async fn drop_download(&self, device: &Device, entry: &str) -> Result<()> {
        match self.device(Method::DELETE, &format!("/downloads/{entry}"), device, None).await {
            Err(Error::Refused { status: 404, .. }) => Ok(()),
            done => done,
        }
    }

    pub(crate) async fn device_get(&self, path: &str, query: &[(&str, &str)], device: &Device) -> Result<Response> {
        self.with_headers(Method::GET, path, query, &[(DEVICE, &device.id)], None).await
    }

    async fn device(&self, how: Method, path: &str, who: &Device, body: Option<&serde_json::Value>) -> Result<()> {
        self.with_headers(how, path, &[], &[(DEVICE, &who.id)], body).await.map(drop)
    }
}

/// How long to wait before asking again, when the server said that a limit is reached.
pub fn limited(error: &Error) -> Option<Duration> {
    match error {
        Error::Refused { status: 429, retry_after, .. } => Some(retry_after.unwrap_or(Duration::from_secs(60))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use mock_silo::{Mock, Options};
    use url::Url;

    use super::*;

    async fn all(transfer: &mut Transfer) -> Vec<u8> {
        let mut bytes = Vec::new();
        while let Some(more) = transfer.next().await.unwrap() {
            bytes.extend_from_slice(more.as_ref());
        }
        bytes
    }

    #[tokio::test]
    async fn a_copy_comes_in_two_parts_and_goes() {
        let media = std::env::temp_dir().join(format!("rushes-copy-{}", std::process::id()));
        std::fs::create_dir_all(&media).unwrap();
        let film: Vec<u8> = (0..100_000u32).flat_map(u32::to_le_bytes).collect();
        for name in ["h264-4k24.mkv", "hevc10-4k24.mkv"] {
            std::fs::write(media.join(name), &film).unwrap();
        }
        let mock = Mock::start(Options { media_dir: media.clone(), ..Default::default() }).unwrap();
        let client = Client::new(Url::parse(&mock.url()).unwrap(), None, None, || {}).unwrap();
        client.sign_in(mock_silo::USERNAME, mock_silo::PASSWORD).await.unwrap();
        let client = client.acting_as(Some(crate::Proof { id: "pr-camille".into(), token: None }));
        let device = Device { id: "test-1".into(), name: "Salon é".into() };

        assert!(client.may_download().await.unwrap());
        let before = client.downloads(&device).await.unwrap().len();
        let entry = client.download(&device, "aiguilles", None).await.unwrap();
        assert_eq!((entry.content_id.as_str(), entry.status.as_str()), ("aiguilles", "ready"));
        // Asked for twice, it is refused and not kept twice.
        let twice = client.download(&device, "aiguilles", None).await.unwrap_err();
        assert!(matches!(twice, Error::Refused { status: 409, .. }), "{twice}");
        assert_eq!(client.downloads(&device).await.unwrap().len(), before + 1);
        let manifest = client.download_manifest(&device, &entry.id).await.unwrap();
        for subtitle in &manifest.subtitles {
            assert!(!client.download_asset(&device, &subtitle.fetch_url).await.unwrap().is_empty());
        }

        let mut whole = client.download_file(&device, &entry.id, 0, None).await.unwrap();
        assert_eq!((whole.from, whole.size), (0, Some(film.len() as u64)));
        assert_eq!(all(&mut whole).await, film);
        let version = whole.version.clone().unwrap();
        let mut rest = client.download_file(&device, &entry.id, 1000, Some(&version)).await.unwrap();
        assert_eq!((rest.from, rest.size), (1000, Some(film.len() as u64)));
        assert_eq!(all(&mut rest).await, film[1000..]);
        // Another version: from the start.
        assert_eq!(client.download_file(&device, &entry.id, 1000, Some("\"old\"")).await.unwrap().from, 0);

        client.downloaded(&device, &entry.id, entry.revision, "2026-01-02T03:04:05.000Z").await.unwrap();
        let all = client.downloads(&device).await.unwrap();
        assert_eq!(all.iter().find(|e| e.id == entry.id).unwrap().status, "completed");
        client.drop_download(&device, &entry.id).await.unwrap();
        client.drop_download(&device, &entry.id).await.unwrap();
        assert_eq!(client.downloads(&device).await.unwrap().len(), before);
        std::fs::remove_dir_all(media).unwrap();
    }
}
