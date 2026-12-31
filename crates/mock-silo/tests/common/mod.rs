//! A mock on a free port with small media files, and a signed-in client.

#![allow(dead_code, clippy::unwrap_used, reason = "test support, and not every file uses all of it")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use mock_silo::{Mock, Options, PASSWORD, USERNAME};
use serde_json::{Value, json};

pub const MEDIA_LENGTH: usize = 4096;
pub const INSTALLATION: &str = "7d6c1f0e-mock-4a51-9c3e-000000000001";

/// A directory holding two tiny files under the names the fixtures use.
pub struct MediaDir(pub PathBuf);

impl MediaDir {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("media-{}-{number}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        for name in ["h264-4k24.mkv", "hevc10-4k24.mkv"] {
            std::fs::write(path.join(name), media_bytes()).unwrap();
        }
        Self(path)
    }
}

impl Drop for MediaDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn media_bytes() -> Vec<u8> {
    (0..=250_u8).cycle().take(MEDIA_LENGTH).collect()
}

pub fn start(change: impl FnOnce(&mut Options)) -> (Mock, MediaDir) {
    let media = MediaDir::new();
    let mut options = Options { media_dir: media.0.clone(), ..Options::default() };
    change(&mut options);
    (Mock::start(options).unwrap(), media)
}

pub struct Answer {
    pub status: u16,
    pub headers: ureq::http::HeaderMap,
    pub bytes: Vec<u8>,
}

impl Answer {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.bytes).unwrap_or(Value::Null)
    }

    pub fn header(&self, name: &str) -> &str {
        self.headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default()
    }
}

pub struct Client {
    agent: ureq::Agent,
    pub base: String,
    pub headers: Vec<(&'static str, String)>,
}

impl Client {
    pub fn anonymous(mock: &Mock) -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into();
        Self { agent, base: mock.url(), headers: Vec::new() }
    }

    /// Signed in with the password, acting as the first profile.
    pub fn signed_in(mock: &Mock) -> Self {
        let mut client = Self::anonymous(mock);
        let tokens = client.post("/auth/login", &json!({ "username": USERNAME, "password": PASSWORD })).json();
        client.authorize(tokens["access_token"].as_str().unwrap());
        client.set("x-profile-id", "pr-camille");
        client
    }

    pub fn set(&mut self, name: &'static str, value: &str) {
        self.headers.retain(|(n, _)| *n != name);
        self.headers.push((name, value.to_owned()));
    }

    pub fn authorize(&mut self, access_token: &str) {
        self.set("authorization", &format!("Bearer {access_token}"));
    }

    /// `path` is relative to `/api/v2`, unless it is absolute on the server already.
    fn url(&self, path: &str) -> String {
        if path.starts_with("/api/") || path.starts_with("/mock/") {
            format!("{}{path}", self.base)
        } else {
            format!("{}/api/v2{path}", self.base)
        }
    }

    pub fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Answer, ureq::Error> {
        let mut request = ureq::http::Request::builder().method(method).uri(self.url(path));
        for (name, value) in &self.headers {
            request = request.header(*name, value);
        }
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        let body = body.map(Value::to_string).unwrap_or_default();
        let request = request.body(body).unwrap();
        let request = self.agent.configure_request(request).allow_non_standard_methods(true).build();
        let mut response = self.agent.run(request)?;
        Ok(Answer {
            status: response.status().as_u16(),
            headers: response.headers().clone(),
            bytes: response.body_mut().read_to_vec()?,
        })
    }

    pub fn get(&self, path: &str) -> Answer {
        self.send("GET", path, None).unwrap()
    }

    pub fn post(&self, path: &str, body: &Value) -> Answer {
        self.send("POST", path, Some(body)).unwrap()
    }
}

/// The body of `POST /playback/start`.
pub fn start_body(file_id: &str, attempt: &str) -> Value {
    json!({
        "protocol_version": 3,
        "installation_id": INSTALLATION,
        "profile_id": "pr-camille",
        "playback_attempt_id": attempt,
        "file_id": file_id,
        "client_features": ["subrip_sidecar_v1"],
        "client_capabilities": { "video_evidence": "declared", "audio_evidence": "declared" },
        "client_playback_context": {},
        "quality_preference": "auto",
        "subtitle_fidelity_preference": "allow_simplified_rendering",
    })
}
