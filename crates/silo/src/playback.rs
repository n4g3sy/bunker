//! Playback protocol v3. The client says what it can do, the server decides how the film arrives, and every change of
//! that decision goes through the server again.

use std::sync::Arc;
use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};

use crate::client::Client;
use crate::error::{Error, Result};
use crate::types::{
    AudioPreferenceUpdate, PlaybackCapabilities, PlaybackDecision, PlaybackMutation, PlaybackPlan,
    ProgressSyncBatchResult, ProgressSyncItem, SelectedTracksV3, SubtitleDownloadBody, SubtitlePreferenceUpdate,
    SubtitleSearchResult, TerminalV3, TrackIdentityV3, WatchDetail,
};

/// The file as it is on the server.
pub const ORIGINAL: &str = "original_http";
/// A stream made for this session, that cannot be moved in.
pub const PROGRESSIVE: &str = "server_remux_progressive";

/// What this client understands. Offered when the server knows it too.
///
/// Not `header_authenticated_media_v1`: a film lasts longer than an access token, and mpv would keep sending the one it
/// was given. Without it the address of the stream is signed for a day, and the session never reaches mpv.
const FEATURES: [&str; 8] = [
    "playback_plan_v3",
    "software_video_decode_v1",
    "embedded_subtitles_v1",
    "subrip_sidecar_v1",
    "plan_source_duration_v1",
    "seek_reanchor_v1",
    "direct_stream_resume_v1",
    "paused_timeout_v1",
];

/// What FFmpeg opens. Names of the server.
const CONTAINERS: [&str; 14] =
    ["mkv", "mp4", "m4v", "mov", "webm", "avi", "ts", "m2ts", "mpegts", "mpeg", "wmv", "flv", "ogv", "3gp"];

/// The file as it is, when it can play here. What a film starts with.
pub const AUTO: &str = "auto";

/// Recoveries of one film, as the server counts them.
const ATTEMPTS: u32 = 8;
const KEYS: usize = 16;

/// One codec at one speed.
#[derive(Clone, Debug)]
pub struct Decoder {
    pub codec: String,
    pub hardware: bool,
    pub depths: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub frame_rate: u32,
}

/// What was measured on this machine.
#[derive(Clone, Debug, Default)]
pub struct Machine {
    pub video: Vec<Decoder>,
    pub audio: Vec<String>,
}

impl Machine {
    fn codecs(&self, hardware: bool) -> Vec<&str> {
        let mut codecs: Vec<&str> =
            self.video.iter().filter(|d| !hardware || d.hardware).map(|d| d.codec.as_str()).collect();
        codecs.sort_unstable();
        codecs.dedup();
        codecs
    }

    fn capabilities(&self) -> Value {
        let decode: Vec<Value> = self
            .video
            .iter()
            .map(|d| {
                json!({
                    "codec": d.codec,
                    "hardware": d.hardware,
                    "bit_depths": d.depths,
                    "max_width": d.width,
                    "max_height": d.height,
                    "max_frame_rate": d.frame_rate,
                })
            })
            .collect();
        json!({
            "video_evidence": "platform_attested",
            "audio_evidence": "platform_attested",
            "codecs_video": self.codecs(false),
            "codecs_video_hardware": self.codecs(true),
            "codecs_audio": self.audio,
            "containers": CONTAINERS,
            "hdr": false,
            "video_decode": decode,
        })
    }

    fn context(&self) -> Value {
        // libass draws the subtitles, with the fonts of the file.
        let subtitles = |embedded: bool| {
            json!({
                "embedded_text": embedded,
                "sidecar_text": true,
                "ass_styling": true,
                "embedded_bitmap": embedded,
                "sidecar_bitmap": false,
                "font_attachments": embedded,
            })
        };
        let delivery = |containers: &[&str], embedded: bool, claims: &[&str]| {
            json!({
                "enabled": true,
                "supported_on_device": true,
                "containers": containers,
                "video_codecs": self.codecs(false),
                "audio_decode_codecs": self.audio,
                "audio_passthrough_codecs": [],
                "subtitles": subtitles(embedded),
                "features": [],
                "auth_header_refresh": true,
                "validated_claims": claims,
                "transformations": [],
            })
        };
        // mpv maps every range to the screen by itself, and picks the audio track in the file.
        let original = ["client_managed_dynamic_range_v1", "client_selected_audio_track_v1"];
        json!({
            "protocol_version": 3,
            "form_factor": "desktop",
            "app_version": env!("CARGO_PKG_VERSION"),
            "device": { "platform": "linux" },
            "output": {},
            "deliveries": {
                "original_http": delivery(&CONTAINERS, true, &original),
                "progressive": delivery(&["mp4", "mkv", "mpegts"], false, &[]),
                "hls": delivery(&["hls", "mpegts", "fmp4", "mp4"], false, &[]),
            },
        })
    }
}

/// What to play.
#[derive(Clone, Debug)]
pub struct Wanted {
    /// Names this start, from [`uuid`]. Sent again with the same name after a lost answer, the server gives the session
    /// it had opened instead of another one.
    pub id: String,
    pub file: String,
    pub position: f64,
    /// Place of the audio track in the file. None leaves the choice to the server, which knows the habits of the profile.
    pub audio: Option<i64>,
    pub subtitle: Option<TrackIdentityV3>,
    /// [`AUTO`], a height such as `1080p`, or the label of one of the qualities of a plan.
    pub quality: String,
    /// Exactly this file: everyone in a room has the same.
    pub fixed: bool,
}

/// Why the server is asked again.
#[derive(Clone, Debug, PartialEq)]
pub enum Again {
    /// This way of playing does not work here. The word is stable, for the server's statistics.
    Failed(&'static str),
    /// To a position that this stream does not have.
    Moved,
    /// Nothing changed: the connection was lost.
    Lost,
    Tracks(SelectedTracksV3),
    /// Another quality, by its label, with the tracks as they are now.
    Quality(String, SelectedTracksV3),
}

pub enum Opened {
    Ready(Box<Attempt>),
    /// The server decided that this film cannot play here.
    Refused(TerminalV3),
}

/// One film being played, as the server sees it.
pub struct Attempt {
    client: Client,
    machine: Arc<Machine>,
    installation: String,
    features: Vec<String>,
    id: String,
    session: String,
    stop: String,
    pub plan: PlaybackPlan,
    /// What was chosen. Every request says it again: the server takes the last one it heard.
    quality: String,
    /// What was chosen here since the plan came, with nothing asked: mpv changes the tracks of a file by itself.
    tracks: SelectedTracksV3,
    /// Ways of playing that were tried, so that the server does not come back to them.
    tried: Vec<String>,
    failures: u32,
    sequence: i64,
    /// What was asked and got no answer. The server may have done it: the same words again are harmless, others are
    /// refused.
    unanswered: Option<(Again, f64, serde_json::Value)>,
}

/// A random UUID, version 4.
pub fn uuid() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|error| Error::Unexpected(error.to_string()))?;
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok([&hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]].join("-"))
}

impl Attempt {
    pub async fn start(client: &Client, machine: Arc<Machine>, wanted: &Wanted) -> Result<Opened> {
        Self::open(client, machine, wanted, true).await
    }

    /// For what is shown without being watched: the server saves no resume point and no history line for this session.
    /// Not sending progress is not enough, a session stopped without any still keeps its start position. End it with
    /// `discard`.
    pub async fn preview(client: &Client, machine: Arc<Machine>, wanted: &Wanted) -> Result<Opened> {
        Self::open(client, machine, wanted, false).await
    }

    async fn open(client: &Client, machine: Arc<Machine>, wanted: &Wanted, remembered: bool) -> Result<Opened> {
        let can = client.playback_capabilities().await?;
        let refused = |reason: &str| {
            Ok(Opened::Refused(TerminalV3 { reason: reason.into(), message: String::new(), retryable: false }))
        };
        let Some(installation) = can.installation_id.filter(|_| can.allowed && can.state == "available") else {
            return refused("policy_denied");
        };
        let features: Vec<String> = FEATURES
            .into_iter()
            .filter(|f| *f == FEATURES[0] || can.features.iter().any(|known| known == f))
            .map(str::to_owned)
            .collect();
        let id = wanted.id.clone();
        let mut body = json!({
            "installation_id": installation,
            "protocol_version": 3,
            "client_features": features,
            "file_id": wanted.file,
            "profile_id": client.profile().map(|p| p.id.as_str()).unwrap_or_default(),
            "playback_attempt_id": id,
            "quality_preference": wanted.quality,
            "subtitle_fidelity_preference": "compatible",
            "start_position": wanted.position,
            "client_capabilities": machine.capabilities(),
            "client_playback_context": machine.context(),
        });
        if let Some(audio) = wanted.audio {
            body["audio_track_index"] = audio.into();
        }
        if let Some(subtitle) = &wanted.subtitle {
            body["subtitle_track_id"] = subtitle.id.clone().into();
        }
        if wanted.fixed {
            body["allow_alternate_versions"] = false.into();
        }
        if !remembered {
            body["progress_persistence"] = "client".into();
        }
        let decision: PlaybackDecision = client.post_patiently("/playback/start", &body).await?;
        let (session, plan) = match taken(decision)? {
            Ok(taken) => taken,
            Err(terminal) => return Ok(Opened::Refused(terminal)),
        };
        Ok(Opened::Ready(Box::new(Self {
            client: client.clone(),
            machine,
            installation,
            features,
            id,
            session: session.ok_or_else(|| Error::Unexpected("a plan without a session".into()))?,
            stop: uuid()?,
            tried: vec![plan.plan_attempt_key.clone()],
            quality: wanted.quality.clone(),
            tracks: plan.selected_tracks.clone(),
            plan,
            failures: 0,
            sequence: 0,
            unanswered: None,
        })))
    }

    /// Names it to a room.
    pub fn session(&self) -> &str {
        &self.session
    }

    pub fn quality(&self) -> &str {
        &self.quality
    }

    pub fn tracks(&self) -> &SelectedTracksV3 {
        &self.tracks
    }

    /// The tracks were changed without the server.
    pub fn chose(&mut self, tracks: SelectedTracksV3) {
        self.tracks = tracks;
    }

    /// Asks for another plan from `position`. On success, `self.plan` has to be loaded. When the server refuses, the
    /// plan there was is still good.
    pub async fn again(&mut self, why: &Again, position: f64) -> Result<Option<TerminalV3>> {
        let failed = matches!(why, Again::Failed(_));
        if failed && self.failures >= ATTEMPTS {
            let reason = "adaptation_exhausted".into();
            return Ok(Some(TerminalV3 { reason, message: String::new(), retryable: false }));
        }
        let operation = match why {
            Again::Failed(_) => "failure_recovery",
            Again::Moved => "seek_reanchor",
            // The same stream, opened again where it was cut.
            Again::Lost if self.plan.delivery == PROGRESSIVE => "seek_reanchor",
            Again::Lost | Again::Tracks(_) => "track_change",
            Again::Quality(..) => "quality_change",
        };
        let (quality, tracks) = match why {
            Again::Tracks(tracks) => (&self.quality, tracks),
            Again::Quality(quality, tracks) => (quality, tracks),
            _ => (&self.quality, &self.tracks),
        };
        let (quality, tracks) = (quality.clone(), tracks.clone());
        let mut body = json!({
            "installation_id": self.installation,
            "protocol_version": 3,
            "client_features": self.features,
            "operation": operation,
            "playback_attempt_id": self.id,
            "replan_request_id": uuid()?,
            "failed_plan_id": self.plan.plan_id,
            "plan_attempt_id": uuid()?,
            "plan_attempt_key": self.plan.plan_attempt_key,
            "attempted_plan_keys": self.tried,
            "attempt_count": (self.failures + 1).min(ATTEMPTS),
            "quality_preference": quality,
            "position_seconds": position.max(0.),
            "selected_tracks": tracks,
            "client_capabilities": self.machine.capabilities(),
            "client_playback_context": self.machine.context(),
        });
        if let Again::Failed(classification) = why {
            body["failure"] = json!({ "classification": classification });
        }
        let body = match self.unanswered.take() {
            Some((same, from, body)) if same == *why && from == position => body,
            _ => body,
        };
        let decision = match self.client.post_patiently(&format!("/playback/{}/replan", self.session), &body).await {
            Err(Error::Offline) => {
                self.unanswered = Some((why.clone(), position, body));
                return Err(Error::Offline);
            }
            answered => answered?,
        };
        match taken(decision)? {
            Ok((_, plan)) => {
                self.failures += failed as u32;
                if !self.tried.contains(&plan.plan_attempt_key) {
                    self.tried.push(plan.plan_attempt_key.clone());
                    // The oldest goes: the last ones are those that just failed.
                    if self.tried.len() > KEYS {
                        self.tried.remove(0);
                    }
                }
                (self.quality, self.tracks) = (quality, plan.selected_tracks.clone());
                self.plan = plan;
                Ok(None)
            }
            Err(terminal) => Ok(Some(terminal)),
        }
    }

    /// Tells where the film is. This is also what keeps the session alive. Returns whether the server took it.
    pub async fn report(&mut self, position: f64, paused: bool) -> Result<bool> {
        self.sequence += 1;
        let body = json!({
            "installation_id": self.installation,
            "sequence": self.sequence,
            "position": position.max(0.),
            "is_paused": paused,
        });
        let path = format!("/playback/{}/progress", self.session);
        let answer: PlaybackMutation = self.client.post(&path, &body).await?;
        Ok(answer.outcome != "stale_sample")
    }

    /// Ends the session, tried a few times: until then it counts as a film being played. Returns whether the server
    /// took the position: it drops it when it had ended the session by itself.
    pub async fn stop(mut self, position: f64) -> Result<bool> {
        self.sequence += 1;
        let body = json!({
            "installation_id": self.installation,
            "stop_id": self.stop,
            "sequence": self.sequence,
            "position": position.max(0.),
            "is_paused": true,
        });
        self.end(body).await
    }

    /// Ends a `preview`, without saying where it got.
    pub async fn discard(self) -> Result<()> {
        let body = json!({ "installation_id": self.installation, "stop_id": self.stop });
        self.end(body).await.map(drop)
    }

    async fn end(&self, body: Value) -> Result<bool> {
        let path = format!("/playback/{}", self.session);
        let mut wait = Duration::from_secs(1);
        loop {
            match self.client.answer_with::<PlaybackMutation>(Method::DELETE, &path, &body).await {
                Err(Error::Offline) if wait < Duration::from_secs(20) => {
                    tokio::time::sleep(wait).await;
                    wait *= 2;
                }
                // Already ended by the server: that is what was wanted.
                Err(Error::Refused { status: 404 | 410, .. }) => return Ok(false),
                Err(error) => return Err(error),
                // Ours, even when a first answer was lost.
                Ok(end) => return Ok(end.outcome == "stopped" || end.stop_id.as_ref() == Some(&self.stop)),
            }
        }
    }

    /// Address of the stream. It is signed: not for a log.
    pub fn stream(&self) -> Result<String> {
        Ok(self.client.absolute(&self.plan.stream.url)?.into())
    }

    /// The text of a subtitle track that is a file of its own.
    pub async fn subtitle(&self, address: &str) -> Result<Vec<u8>> {
        self.client.media(address).await
    }

    /// Whether `position` is in what this stream has.
    pub fn reaches(&self, position: f64) -> bool {
        let line = &self.plan.timeline;
        if line.can_seek_anywhere {
            return true;
        }
        // Without an end, what lies ahead does not exist yet.
        let (Some(start), Some(end)) = (line.seek_window_start_seconds, line.seek_window_end_seconds) else {
            return false;
        };
        (start..end).contains(&position)
    }

    pub fn is_original(&self) -> bool {
        self.plan.delivery == ORIGINAL
    }
}

/// The plan of a decision, or the reason why there is none.
fn taken(decision: PlaybackDecision) -> Result<std::result::Result<(Option<String>, PlaybackPlan), TerminalV3>> {
    match (decision.playback_plan, decision.terminal) {
        (Some(plan), _) if decision.outcome == "playable" => {
            Ok(Ok((decision.session_id.or_else(|| plan.session_id.clone()), plan)))
        }
        (_, Some(terminal)) => Ok(Err(terminal)),
        _ => Err(Error::Unexpected(format!("a decision without a plan: {}", decision.outcome))),
    }
}

impl Client {
    pub async fn playback_capabilities(&self) -> Result<PlaybackCapabilities> {
        self.get("/playback/capabilities", &[]).await
    }

    /// The files of a film or of an episode, with what the profile chose last.
    pub async fn watch(&self, id: &str) -> Result<WatchDetail> {
        self.get(&format!("/watch/{id}"), &[]).await
    }

    /// Remembers the audio track for the whole series.
    pub async fn prefer_audio(&self, series: &str, wanted: &AudioPreferenceUpdate) -> Result<()> {
        self.tell_with(Method::PUT, &format!("/audio-prefs/{series}"), wanted).await
    }

    pub async fn prefer_subtitle(&self, series: &str, wanted: &SubtitlePreferenceUpdate) -> Result<()> {
        self.tell_with(Method::PUT, &format!("/subtitle-prefs/{series}"), wanted).await
    }

    /// Looks for subtitles at the providers of the server.
    pub async fn search_subtitles(&self, file: &str, language: &str) -> Result<Vec<SubtitleSearchResult>> {
        let body = json!({ "media_file_id": file, "languages": [language] });
        #[derive(serde::Deserialize)]
        struct Found {
            results: Vec<SubtitleSearchResult>,
        }
        Ok(self.post::<Found>("/subtitles/search", &body).await?.results)
    }

    /// Has the server keep one of them. It is then in the list of the next plan.
    pub async fn keep_subtitle(&self, file: &str, found: SubtitleSearchResult) -> Result<()> {
        let body = SubtitleDownloadBody {
            media_file_id: file.to_owned(),
            provider: found.provider,
            subtitle_id: found.id,
            language: found.language,
            release_name: found.release_name,
            score: found.score,
            hearing_impaired: found.hearing_impaired,
        };
        self.tell_with(Method::POST, "/subtitles/download", &body).await
    }

    /// Tells where titles were left while the server did not listen. It keeps the latest of what it knows and of this.
    /// Returns which ones are settled: taken, or about a title the server no longer has.
    pub async fn catch_up(&self, items: &[ProgressSyncItem]) -> Result<Vec<bool>> {
        let done: ProgressSyncBatchResult = self.post("/sync/progress", &json!({ "items": items })).await?;
        let mut settled = vec![false; items.len()];
        for one in done.items {
            if let Some(settled) = settled.get_mut(one.index) {
                *settled = one.status == "success" || one.failure.is_some_and(|f| f.status == 404);
            }
        }
        Ok(settled)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use mock_silo::{Mock, Options, PlaybackMode};

    use super::*;
    use crate::{Proof, Url};

    async fn ready() -> (Mock, Client, String) {
        ready_with(Options::default()).await
    }

    async fn ready_with(options: Options) -> (Mock, Client, String) {
        let mock = Mock::start(options).unwrap();
        let client = Client::new(Url::parse(&mock.url()).unwrap(), None, None, || {}).unwrap();
        client.sign_in(mock_silo::USERNAME, mock_silo::PASSWORD).await.unwrap();
        let client = client.acting_as(Some(Proof { id: "pr-camille".into(), token: None }));
        let file = client.watch("aiguilles").await.unwrap().versions[0].file_id.clone();
        (mock, client, file)
    }

    fn wanted(file: &str, position: f64) -> Wanted {
        let (id, quality) = (uuid().unwrap(), AUTO.to_owned());
        Wanted { id, file: file.into(), position, audio: None, subtitle: None, quality, fixed: false }
    }

    async fn start(client: &Client, file: &str, position: f64) -> Opened {
        let wanted = wanted(file, position);
        Attempt::start(client, Arc::default(), &wanted).await.unwrap()
    }

    fn playing(opened: Opened) -> Attempt {
        let Opened::Ready(attempt) = opened else { panic!("refused") };
        *attempt
    }

    async fn left_at(client: &Client) -> Option<f64> {
        let all = client.progress().await.unwrap();
        all.iter().find(|p| p.media_item_id == "aiguilles").map(|p| p.position_seconds)
    }

    #[tokio::test]
    async fn a_film_is_played_and_its_place_is_kept() {
        // The films are not on every machine that runs this.
        let films = std::env::temp_dir().join(format!("bunker-films-{}", uuid().unwrap()));
        std::fs::create_dir_all(&films).unwrap();
        for name in ["h264-4k24.mkv", "hevc10-4k24.mkv"] {
            std::fs::write(films.join(name), [7; 4096]).unwrap();
        }
        let (_mock, client, file) = ready_with(Options { media_dir: films.clone(), ..Options::default() }).await;
        let mut attempt = playing(start(&client, &file, 42.).await);
        assert!(attempt.is_original() && attempt.reaches(3.));
        assert_eq!(attempt.plan.timeline.player_start_seconds, 42.);
        let url = attempt.stream().unwrap();
        assert!(url.starts_with(client.base().as_str()));
        // No session with it: the address is enough.
        assert!(reqwest::get(&url).await.unwrap().status().is_success());
        std::fs::remove_dir_all(&films).unwrap();
        attempt.report(50., false).await.unwrap();
        attempt.report(61.5, false).await.unwrap();
        assert_eq!(left_at(&client).await, Some(61.5));
        assert!(attempt.stop(64.).await.unwrap());
        assert_eq!(left_at(&client).await, Some(64.));
    }

    #[tokio::test]
    async fn a_place_the_server_dropped_is_not_called_known() {
        let (_mock, client, file) = ready().await;
        let mut attempt = playing(start(&client, &file, 42.).await);
        attempt.report(50., false).await.unwrap();
        // What the server does by itself after a silence.
        let end = json!({ "installation_id": attempt.installation, "stop_id": uuid().unwrap() });
        client.tell_with(Method::DELETE, &format!("/playback/{}", attempt.session), &end).await.unwrap();
        assert!(!attempt.stop(900.).await.unwrap());
        assert_eq!(left_at(&client).await, Some(50.));
    }

    #[tokio::test]
    async fn only_a_preview_leaves_no_place_behind() {
        let (_mock, client, file) = ready().await;
        let before = left_at(&client).await;
        // The fake film is as long as whatever this machine has for it.
        let half = client.watch("aiguilles").await.unwrap().versions[0].duration_seconds / 2.;
        let wanted = wanted(&file, half);
        playing(Attempt::preview(&client, Arc::default(), &wanted).await.unwrap()).discard().await.unwrap();
        assert_eq!(left_at(&client).await, before);
        playing(start(&client, &file, half).await).discard().await.unwrap();
        assert_eq!(left_at(&client).await, Some(half));
    }

    #[tokio::test]
    async fn only_what_the_server_took_is_settled() {
        let (_mock, client, _) = ready().await;
        let item = |id: &str| ProgressSyncItem {
            media_item_id: id.into(),
            position_ms: 60_000,
            duration_ms: 600_000,
            updated_at: "2026-12-01T10:00:00Z".into(),
        };
        // Gone from the server: asking again would not help.
        assert_eq!(client.catch_up(&[item("aiguilles"), item("gone")]).await.unwrap(), [true, true]);
    }

    #[tokio::test]
    async fn a_refusal_is_an_answer() {
        let (mock, client, file) = ready().await;
        mock.set_playback(PlaybackMode::Refuse);
        let Opened::Refused(terminal) = start(&client, &file, 0.).await else { panic!("played") };
        assert_eq!(terminal.reason, "transcoding_disabled");
    }

    #[tokio::test]
    async fn another_way_is_found_after_a_failure_and_after_a_cut() {
        let (mock, client, file) = ready().await;
        mock.set_playback(PlaybackMode::FailThenRepair);
        let mut attempt = playing(start(&client, &file, 0.).await);
        let first = attempt.plan.plan_id.clone();
        assert!(attempt.again(&Again::Failed("network_error"), 12.).await.unwrap().is_none());
        assert_ne!(attempt.plan.plan_id, first);
        assert_eq!((attempt.failures, attempt.tried.len()), (1, 2));

        mock.set_offline(true);
        assert!(attempt.again(&Again::Lost, 20.).await.unwrap_err().is_offline());
        mock.set_offline(false);
        assert!(attempt.again(&Again::Lost, 20.).await.unwrap().is_none());
        assert_eq!((attempt.failures, attempt.plan.timeline.player_start_seconds), (1, 20.));
    }

    #[tokio::test]
    async fn a_quality_is_kept_by_what_follows() {
        let (mock, client, file) = ready().await;
        let mut attempt = playing(start(&client, &file, 0.).await);
        assert!(attempt.plan.active_quality.is_none() && !attempt.plan.available_qualities.is_empty());
        // Changed in mpv only: the server hears of it with the next question.
        let french = play_track(&attempt, 1);
        attempt.chose(french.clone());
        let label = "720p-medium".to_owned();
        let change = Again::Quality(label.clone(), attempt.tracks().clone());
        assert!(attempt.again(&change, 33.).await.unwrap().is_none());
        let seen =
            |a: &Attempt| (a.quality().to_owned(), a.plan.active_quality.clone(), a.plan.effective_recipe.height);
        let small = (label.clone(), Some(label), Some(720));
        assert_eq!(seen(&attempt), small);
        assert_eq!(attempt.plan.timeline.player_start_seconds, 33.);
        assert_eq!(attempt.plan.selected_tracks.subtitle, french.subtitle);

        for why in [Again::Moved, Again::Failed("network_error"), Again::Lost, Again::Tracks(french.clone())] {
            assert!(attempt.again(&why, 60.).await.unwrap().is_none());
            assert_eq!(seen(&attempt), small, "{why:?}");
            assert_eq!(attempt.plan.selected_tracks.subtitle, french.subtitle, "{why:?}");
        }

        // Refused, the film goes on as it was.
        mock.set_playback(PlaybackMode::RefuseQuality);
        let plan = attempt.plan.plan_id.clone();
        let change = Again::Quality("1080p-high".into(), french.clone());
        assert_eq!(attempt.again(&change, 61.).await.unwrap().unwrap().reason, "transcoding_disabled");
        assert_eq!((seen(&attempt), &attempt.plan.plan_id), (small, &plan));
        mock.set_playback(PlaybackMode::Direct);
        assert!(attempt.report(62., false).await.unwrap());
        assert!(attempt.again(&Again::Quality(AUTO.into(), french), 62.).await.unwrap().is_none());
        assert!(attempt.is_original() && attempt.plan.active_quality.is_none());
    }

    fn play_track(attempt: &Attempt, k: usize) -> SelectedTracksV3 {
        let track = &attempt.plan.subtitle.inventory[k];
        let identity = TrackIdentityV3 { id: track.track_id.clone(), index: Some(track.combined_index) };
        SelectedTracksV3 { audio: None, subtitle: Some(identity) }
    }

    #[tokio::test]
    async fn a_film_may_start_smaller_and_in_another_file() {
        let (_mock, client, _) = ready().await;
        let versions = client.watch("orbite-basse").await.unwrap().versions;
        assert_eq!(versions.len(), 2);
        assert!(versions[1].bitrate <= versions[0].bitrate && !versions[0].codec_video.is_empty());
        let wanted = Wanted { quality: "480p".into(), ..wanted(&versions[1].file_id, 5.) };
        let attempt = playing(Attempt::start(&client, Arc::default(), &wanted).await.unwrap());
        assert_eq!(attempt.plan.source.media_file_id, versions[1].file_id);
        assert_eq!((attempt.plan.source.height, attempt.plan.effective_recipe.height), (Some(1080), Some(480)));
    }

    #[tokio::test]
    async fn chapters_come_with_the_film() {
        let (_mock, client, _) = ready().await;
        let chapters = &client.watch("les-cartographes").await.unwrap().versions[0].chapters;
        assert!(chapters.len() > 1 && chapters.windows(2).all(|w| w[0].start_seconds < w[1].start_seconds));
    }

    #[tokio::test]
    async fn subtitles_come_as_a_file() {
        let (_mock, client, file) = ready().await;
        let attempt = playing(start(&client, &file, 0.).await);
        let track = &attempt.plan.subtitle.inventory[0];
        let text = attempt.subtitle(track.url.as_deref().unwrap()).await.unwrap();
        assert!(String::from_utf8(text).unwrap().contains("-->"));
        let count = attempt.plan.subtitle.inventory.len();
        let found = client.search_subtitles(&file, "fr").await.unwrap();
        client.keep_subtitle(&file, found.into_iter().next().unwrap()).await.unwrap();
        let mut attempt = attempt;
        attempt.again(&Again::Tracks(SelectedTracksV3::default()), 0.).await.unwrap();
        assert_eq!(attempt.plan.subtitle.inventory.len(), count + 1);
    }

    #[test]
    fn identifiers_are_version_4() {
        let id = uuid().unwrap();
        assert_eq!((id.len(), &id[14..15]), (36, "4"));
        assert_ne!(id, uuid().unwrap());
    }
}
