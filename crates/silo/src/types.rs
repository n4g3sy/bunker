//! The parts of the contract the app reads. `cargo xtask contract` checks each of them against the specification.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize)]
pub struct SystemInfo {
    pub api_major: u32,
    pub server_version: String,
}

#[derive(Debug, Deserialize)]
pub struct TokenPair {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
}

pub type Refreshed = TokenPair;

#[derive(Clone, Debug, Deserialize)]
pub struct DeviceLoginStart {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri_complete: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginStatus {
    Pending,
    Approved,
    Denied,
    Consumed,
    Canceled,
    Expired,
}

#[derive(Debug, Deserialize)]
pub struct DeviceLoginPoll {
    pub status: LoginStatus,
    pub poll_after: u64,
    pub tokens: Option<TokenPair>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub has_pin: bool,
    pub is_primary: bool,
    pub avatar_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ProfileVerification {
    pub valid: bool,
    pub profile_token: Option<String>,
}

/// One page of a list.
#[derive(Debug, Deserialize)]
pub struct List<T> {
    pub items: Vec<T>,
    pub page: Option<PageInfo>,
}

#[derive(Debug, Deserialize)]
pub struct PageInfo {
    pub has_more: bool,
    pub next_cursor: Option<String>,
}

impl<T> List<T> {
    pub fn next(&self) -> Option<&str> {
        self.page.as_ref().filter(|p| p.has_more)?.next_cursor.as_deref()
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct UserState {
    pub in_watchlist: bool,
    pub is_favorite: bool,
    pub played: bool,
}

/// A card: what the walls and the rows are made of.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct CatalogItem {
    pub content_id: String,
    /// `movie`, `series`, `season`, `episode` and others the app does not show.
    pub r#type: String,
    pub title: String,
    pub overview: Option<String>,
    pub year: Option<u32>,
    /// Minutes.
    pub runtime: Option<f32>,
    pub added_at: Option<String>,
    pub tmdb_id: Option<String>,
    pub imdb_id: Option<String>,
    pub tvdb_id: Option<String>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub logo_url: Option<String>,
    pub series_id: Option<String>,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
    pub position_seconds: Option<f64>,
    pub duration_seconds: Option<f64>,
    pub progress_updated_at: Option<String>,
    pub user_state: Option<UserState>,
    pub genres: Vec<String>,
    /// Out of 10.
    pub rating_imdb: Option<f32>,
    pub rating_tmdb: Option<f32>,
    pub content_rating: Option<String>,
}

/// A library of the server that the profile may see.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct UserLibrary {
    pub id: serde_json::Value,
    pub name: String,
    /// `movies`, `series` or `mixed`.
    pub r#type: String,
}

#[derive(Debug, Deserialize)]
pub struct Section {
    pub section_type: String,
    pub items: Vec<CatalogItem>,
}

#[derive(Debug, Deserialize)]
pub struct SectionCollection {
    pub sections: Vec<Section>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ProgressEntry {
    pub media_item_id: String,
    pub position_seconds: f64,
    pub duration_seconds: f64,
    pub completed: bool,
    pub updated_at: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CastCredit {
    pub name: String,
    #[serde(default)]
    pub character: String,
    pub order: i64,
    pub person_id: Option<String>,
    pub tmdb_id: Option<String>,
    pub imdb_id: Option<String>,
    pub photo_url: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct CrewCredit {
    pub name: String,
    pub job: String,
    pub person_id: Option<String>,
    pub photo_url: Option<String>,
}

/// Seconds.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Marker {
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Chapter {
    pub title: String,
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub thumbnail_url: Option<String>,
}

/// One file of a title.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct FileVersion {
    pub file_id: String,
    pub resolution: String,
    pub codec_video: String,
    pub codec_audio: String,
    pub container: String,
    pub hdr: bool,
    pub file_size: u64,
    pub duration: f64,
    pub edition_raw: Option<String>,
    pub audio_tracks: Vec<AudioTrack>,
    pub subtitle_tracks: Vec<SubtitleTrack>,
    pub chapters: Vec<Chapter>,
    pub intro: Option<Marker>,
    pub credits: Option<Marker>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AudioTrack {
    pub language: Option<String>,
    pub title: Option<String>,
    pub codec: Option<String>,
    pub channels: Option<u32>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct SubtitleTrack {
    pub language: Option<String>,
    pub title: Option<String>,
    pub forced: bool,
    pub hearing_impaired: bool,
}

/// What a site says of a title.
#[derive(Clone, Debug, Deserialize)]
pub struct CatalogRating {
    /// `imdb`, `tmdb`, `rt_critic`.
    pub source: String,
    pub name: String,
    /// On the scale of the site.
    pub display: String,
}

/// A trailer, on another site.
#[derive(Clone, Debug, Deserialize)]
pub struct ItemVideoInfo {
    pub kind: String,
    pub site: String,
    pub site_key: String,
    pub language: Option<String>,
    pub is_official: bool,
}

/// Titles, seasons or episodes, by whether they were watched. 100 at most.
#[derive(Clone, Debug, Default, Serialize)]
pub struct PatchWatchedInputBody {
    pub watched: Vec<String>,
    pub unwatched: Vec<String>,
}

/// Which card leaves the row of what to go on with.
#[derive(Clone, Debug, Default, Serialize)]
pub struct HomeDismissal {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress_updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_id: Option<String>,
}

/// What the profile thinks of a title, from 1 to 10.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct RatingSet {
    pub rating: u8,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ItemDetail {
    #[serde(flatten)]
    pub card: CatalogItem,
    /// Those the administrator shows, in their order.
    #[serde(default)]
    pub ratings: Vec<CatalogRating>,
    /// Of the profile, from 1 to 10.
    pub user_rating: Option<u8>,
    pub tagline: Option<String>,
    #[serde(default)]
    pub studios: Vec<String>,
    #[serde(default)]
    pub networks: Vec<String>,
    #[serde(default)]
    pub videos: Vec<ItemVideoInfo>,
    #[serde(default)]
    pub cast: Vec<CastCredit>,
    #[serde(default)]
    pub crew: Vec<CrewCredit>,
    #[serde(default)]
    pub versions: Vec<FileVersion>,
    #[serde(default)]
    pub countries: Vec<String>,
    pub original_language: Option<String>,
    pub original_title: Option<String>,
    pub release_date: Option<String>,
    pub first_air_date: Option<String>,
    #[serde(default)]
    pub backdrop_urls: Vec<String>,
}

/// One play. Of an episode, though the card around it is the one of its series.
#[derive(Clone, Debug, Deserialize)]
pub struct HistoryWatch {
    pub media_item_id: String,
    pub watched_at: String,
    pub duration_seconds: f64,
    pub completed: bool,
}

/// A film or a series, with the last time it was watched.
#[derive(Clone, Debug, Deserialize)]
pub struct HistoryCard {
    #[serde(flatten)]
    pub card: CatalogItem,
    pub watch: HistoryWatch,
}

#[derive(Clone, Debug, Deserialize)]
pub struct WatchRollup {
    pub played: bool,
    pub position_seconds: Option<f64>,
    pub duration_seconds: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Season {
    pub content_id: String,
    pub season_number: u32,
    pub title: String,
    pub episode_count: u32,
    pub poster_url: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Episode {
    pub content_id: String,
    pub season_number: u32,
    pub episode_number: u32,
    pub title: String,
    pub overview: Option<String>,
    /// Minutes.
    #[serde(default)]
    pub runtime: f32,
    pub still_url: Option<String>,
    pub air_date: Option<String>,
    pub user_data: Option<WatchRollup>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RequestDownload {
    pub percent: Option<u32>,
    /// queued, downloading, paused, stalled, importing, import_blocked. Another one is a download.
    pub phase: String,
    pub estimated_completion_at: Option<String>,
    pub bytes_total: Option<u64>,
    pub bytes_left: Option<u64>,
    /// When the server last heard of it. Older than ten minutes, the figures say nothing.
    pub updated_at: Option<String>,
}

/// The episodes of a season that was asked for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RequestSeasonProgress {
    pub episodes_aired: u32,
    pub episodes_available: u32,
}

/// Where a request was sent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RequestTarget {
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaRequest {
    pub id: String,
    pub title: String,
    pub media_type: String,
    pub tmdb_id: i64,
    #[serde(default)]
    pub seasons: Vec<u32>,
    /// pending, approved, processing, partially_available, available, declined, cancelled or failed.
    pub state: String,
    /// pending, approved, queued, downloading or completed: how far it went, whatever became of it.
    #[serde(default)]
    pub status: String,
    pub poster_url: Option<String>,
    pub poster_path: Option<String>,
    pub year: Option<u32>,
    pub library_content_id: Option<String>,
    /// Who asked. In the database, None for the profile itself: the server lists what the whole account asked for.
    pub requested_by_profile_id: Option<String>,
    pub download: Option<RequestDownload>,
    #[serde(default)]
    pub targets: Vec<RequestTarget>,
    #[serde(default)]
    pub season_progress: Vec<RequestSeasonProgress>,
    /// Why it was declined, when a reason was given.
    pub outcome_reason: Option<String>,
    /// Why it failed. Only administrators are told.
    pub last_error: Option<String>,
    #[serde(default)]
    pub created_at: String,
    pub approved_at: Option<String>,
    pub completed_at: Option<String>,
    pub updated_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CalendarEvent {
    pub title: String,
    pub local_air_date: String,
    pub content_id: String,
    pub series_id: Option<String>,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
    pub poster_url: Option<String>,
    /// `movie`, `episode`, or `season_premiere` for a season of which no episode is dated yet.
    pub r#type: String,
    pub episode_title: Option<String>,
    /// The instant, when the server knows where it airs.
    pub air_at: Option<String>,
    /// `20:45`, where it airs, or for whoever asked when nobody said where.
    pub air_time: Option<String>,
    /// Of a film, `digital` or `physical`.
    #[serde(default)]
    pub badges: Vec<String>,
    #[serde(default)]
    pub watched: bool,
}

#[derive(Debug, Deserialize)]
pub struct CalendarDay {
    pub items: Vec<CalendarEvent>,
}

#[derive(Debug, Deserialize)]
pub struct Calendar {
    pub events: Vec<CalendarDay>,
}

/// How to cut the images made for seeking.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WatchTrickplay {
    pub interval_ms: u32,
    pub sheets: Vec<WatchTrickplaySheet>,
    pub thumbnail_count: u32,
    pub thumbnail_height: u32,
    pub thumbnail_width: u32,
    pub tile_columns: u32,
    pub tile_rows: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WatchTrickplaySheet {
    pub index: u32,
    pub url: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RequestMediaState {
    pub requestable: bool,
    pub requested_by_viewer: bool,
    pub state: Option<String>,
    pub reason: Option<String>,
}

/// A title found by a search or proposed by the server, in the library or not.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RequestMediaResult {
    pub tmdb_id: i64,
    /// `movie` or `series`.
    pub media_type: String,
    pub title: String,
    pub year: Option<u32>,
    pub overview: Option<String>,
    /// Path of an image of TMDB.
    pub poster_path: Option<String>,
    /// missing or available. A series that misses seasons is available.
    pub availability: String,
    pub library_content_id: Option<String>,
    pub request: RequestMediaState,
}

#[derive(Debug, Deserialize)]
pub struct RequestMediaPage {
    pub results: Vec<RequestMediaResult>,
}

#[derive(Debug, Deserialize)]
pub struct DiscoverSection {
    /// `trending_movies` and five others that every server knows, or the identifier of one that an administrator made.
    pub key: String,
    pub title: String,
    pub results: Vec<RequestMediaResult>,
}

#[derive(Debug, Deserialize)]
pub struct DiscoverSectionCollection {
    pub items: Vec<DiscoverSection>,
}

/// A collection the profile made or was given.
#[derive(Debug, Deserialize)]
pub struct PersonalCollection {
    pub id: String,
    pub name: String,
    pub item_count: u32,
}

/// The collections the server shows to everyone, library by library.
#[derive(Debug, Deserialize)]
pub struct ServerCollectionsOutputBody {
    pub libraries: Vec<ServerCollectionLibrary>,
}

#[derive(Debug, Deserialize)]
pub struct ServerCollectionLibrary {
    pub collections: Vec<LibraryCollectionCard>,
}

#[derive(Debug, Deserialize)]
pub struct LibraryCollectionCard {
    /// Set on one that a profile made and shares.
    pub creator_profile_id: Option<String>,
    pub id: String,
    pub title: String,
    pub item_count: u32,
}

#[derive(Debug, Deserialize)]
pub struct EffectiveSettingValue {
    pub key: String,
    #[serde(default)]
    pub value: serde_json::Value,
}

/// A title as the requests know it, in the library or not.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RequestMediaDetail {
    pub tmdb_id: i64,
    pub media_type: String,
    pub title: String,
    pub year: Option<u32>,
    pub overview: Option<String>,
    pub director: Option<String>,
    pub creators: Vec<String>,
    pub poster_path: Option<String>,
    pub availability: String,
    pub library_content_id: Option<String>,
    pub request: RequestMediaState,
    pub seasons: Vec<RequestMediaSeason>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RequestMediaSeason {
    pub season_number: u32,
    pub episode_count: u32,
    /// missing, partial or available.
    pub availability: String,
    pub requested: bool,
    /// `2025-01-17`. None when nobody announced one.
    pub air_date: Option<String>,
}

/// What is asked for. Without seasons for a film.
#[derive(Clone, Debug, Serialize)]
pub struct MediaRequestCreate {
    pub media_type: String,
    pub tmdb_id: i64,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poster_path: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub seasons: Vec<u32>,
}

#[derive(Debug, Deserialize)]
pub struct EventsSocketTicket {
    pub ticket: String,
    pub protocol: String,
}

// ---- watching together -------------------------------------------------------------------

/// Absent from a server that does not know rooms, false when the session may not.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct WatchTogetherCapabilities {
    pub allowed: bool,
    pub state: String,
    pub socket_protocol: String,
    /// False for a session that may join a room and not open one.
    pub staged_selection: bool,
}

#[derive(Deserialize)]
pub struct WatchTogetherRoomReadOutputBody {
    pub room: WatchTogetherRoomSnapshot,
    pub room_access_token: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomPhase {
    /// A title may be chosen, nothing plays.
    #[default]
    Lobby,
    Playing,
    Ended,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoomPlayback {
    #[default]
    Idle,
    /// For everyone to be ready.
    Waiting,
    Paused,
    Playing,
}

/// Opens a door: never in a log, even by mistake.
#[derive(Clone, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("…")
    }
}

/// The room as one member sees it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct WatchTogetherRoomSnapshot {
    pub room_id: String,
    pub code: String,
    /// Only for who may invite.
    pub invite_path: Option<Secret>,
    pub phase: RoomPhase,
    pub playback_state: RoomPlayback,
    /// Grows with every change.
    pub generation: i64,
    /// Grows with every title: what plays has to start again.
    pub selection_revision: i64,
    pub selected_content_id: Option<String>,
    #[serde(deserialize_with = "text_or_number")]
    pub selected_file_id: Option<String>,
    /// Where this party had left the title that is chosen.
    pub resume_position_seconds: Option<f64>,
    pub anchor_position_seconds: f64,
    pub anchor_updated_at: String,
    pub host_connected: bool,
    pub guest_control_policy: String,
    pub guests_can_seek: bool,
    pub self_can_control_transport: bool,
    pub self_can_seek: bool,
    pub self_can_manage_room: bool,
    pub self_ignore_wait: bool,
    pub members: Vec<WatchTogetherRoomMember>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct WatchTogetherRoomMember {
    pub profile_id: String,
    pub display_name: String,
    pub is_host: bool,
    pub is_self: bool,
    pub connected: bool,
    pub is_ready: bool,
    pub is_buffering: bool,
    pub is_syncing: bool,
}

/// Identifiers are text in an answer, and numbers on the socket.
fn text_or_number<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Id {
        Text(String),
        Number(i64),
    }
    Ok(Option::<Id>::deserialize(from)?.map(|id| match id {
        Id::Text(text) => text,
        Id::Number(number) => number.to_string(),
    }))
}

#[derive(Serialize)]
pub struct WatchTogetherCreateInputBody<'a> {
    pub room_id: &'a str,
    pub selection_mode: &'a str,
}

#[derive(Serialize)]
pub struct WatchTogetherJoinInputBody<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub join_token: Option<&'a str>,
}

#[derive(Serialize)]
pub struct WatchTogetherStageInputBody<'a> {
    pub content_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_id: Option<&'a str>,
}

#[derive(Serialize)]
pub struct WatchTogetherPolicyInputBody<'a> {
    pub guest_control_policy: &'a str,
    pub guests_can_seek: bool,
}

#[derive(Serialize)]
pub struct WatchTogetherSourceFallbackInputBody<'a> {
    pub selection_revision: i64,
    pub failed_file_id: &'a str,
    pub reason: &'a str,
}

// ---- playback ----------------------------------------------------------------------------

#[derive(Clone, Debug, Deserialize)]
pub struct PlaybackCapabilities {
    pub installation_id: Option<String>,
    pub allowed: bool,
    pub state: String,
    pub features: Vec<String>,
}

/// The answer to a start or to a replan. A refusal to play is an answer too, not an error.
#[derive(Clone, Debug, Deserialize)]
pub struct PlaybackDecision {
    pub outcome: String,
    pub session_id: Option<String>,
    pub playback_plan: Option<PlaybackPlan>,
    pub terminal: Option<TerminalV3>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct TerminalV3 {
    /// Stable. `message` is in English, for a log.
    pub reason: String,
    pub message: String,
    pub retryable: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PlaybackPlan {
    pub plan_id: String,
    /// Sent back as it came, never read.
    pub plan_attempt_key: String,
    pub session_id: Option<String>,
    /// original_http, server_remux_progressive, server_remux_hls or server_transcode_hls.
    pub delivery: String,
    pub stream: StreamV3,
    pub timeline: TimelineV3,
    pub selected_tracks: SelectedTracksV3,
    pub effective_recipe: EffectiveRecipeV3,
    pub subtitle: SubtitleDecisionV3,
    pub source: PlaybackSource,
    /// What the server can make of this file, best first.
    #[serde(default)]
    pub available_qualities: Vec<AvailableQualityV3>,
    /// The label of the one that plays. Absent for the source, and from older servers.
    pub active_quality: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct AvailableQualityV3 {
    /// Sent back to choose it.
    pub label: String,
    pub display_name: Option<String>,
    pub height: Option<u32>,
    pub bitrate_kbps: Option<u32>,
    /// The file itself, and not a conversion.
    pub preserves_source: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct StreamV3 {
    pub url: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct TimelineV3 {
    pub player_start_seconds: f64,
    /// Added to what the player says to know where the film is.
    pub timeline_offset_seconds: f64,
    pub can_seek_anywhere: bool,
    pub seek_window_start_seconds: Option<f64>,
    pub seek_window_end_seconds: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SelectedTracksV3 {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<TrackIdentityV3>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<TrackIdentityV3>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackIdentityV3 {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct EffectiveRecipeV3 {
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bitrate_kbps: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SubtitleDecisionV3 {
    /// off, render, convert or burn_in.
    pub mode: String,
    pub track_id: Option<String>,
    pub artifact: Option<SubtitleArtifactV3>,
    #[serde(default)]
    pub inventory: Vec<SubtitleInventoryItemV3>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SubtitleArtifactV3 {
    pub url: String,
    pub format: String,
    pub timing_origin_seconds: f64,
}

/// One subtitle track of the file, next to it or downloaded.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SubtitleInventoryItemV3 {
    pub track_id: String,
    pub combined_index: i64,
    /// external, embedded or downloaded.
    pub source: String,
    /// sidecar, or burn_in_only for the ones made of images.
    pub delivery: String,
    pub codec: Option<String>,
    /// Number of the stream in the file, for an embedded one.
    pub stream_index: Option<i64>,
    pub label: Option<String>,
    pub language: Option<String>,
    pub forced: bool,
    pub default: bool,
    pub hearing_impaired: bool,
    #[serde(default)]
    pub unplayable: bool,
    pub url: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct PlaybackSource {
    pub media_file_id: String,
    /// The length of the film. What the player says is only the length of what it was sent.
    pub duration_seconds: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub audio_layout: Option<String>,
    pub bitrate_kbps: Option<u32>,
    pub dynamic_range: Option<String>,
}

/// applied, stale_sample, replayed or stopped.
#[derive(Clone, Debug, Deserialize)]
pub struct PlaybackMutation {
    pub outcome: String,
    /// The request that ended the session: another one may have been first.
    pub stop_id: Option<String>,
}

/// What is needed to play a title, read just before.
#[derive(Clone, Debug, Deserialize)]
pub struct WatchDetail {
    pub content_id: String,
    pub title: Option<String>,
    pub series_id: Option<String>,
    pub series_title: Option<String>,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    pub versions: Vec<WatchFileVersion>,
    /// BCP 47, empty for none.
    pub effective_subtitle_language: Option<String>,
    pub effective_subtitle_mode: Option<String>,
    pub effective_subtitle_track_signature: Option<WatchSubtitleSignature>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WatchSubtitleSignature {
    pub language: Option<String>,
    pub label: Option<String>,
    pub forced: bool,
    pub hearing_impaired: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct WatchFileVersion {
    pub file_id: String,
    pub resolution: String,
    #[serde(default)]
    pub codec_video: String,
    #[serde(default)]
    pub hdr: bool,
    /// Bits per second.
    #[serde(default)]
    pub bitrate: u64,
    /// `Director's Cut`, as the file says it.
    pub edition_raw: Option<String>,
    /// A film in several files: this one is that part, from 1.
    pub presentation_part_index: Option<i64>,
    #[serde(default)]
    pub chapters: Vec<WatchChapter>,
    pub duration_seconds: f64,
    #[serde(default)]
    pub audio_tracks: Vec<WatchAudioTrack>,
    pub effective_audio_track_index: Option<i64>,
    pub intro: Option<WatchMarker>,
    pub credits: Option<WatchMarker>,
    pub recap: Option<WatchMarker>,
    /// Whether the server has images for seeking in this file.
    #[serde(default)]
    pub trickplay_available: bool,
}

/// Named by its place in the list.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct WatchAudioTrack {
    pub language: Option<String>,
    pub title: Option<String>,
    pub embedded_title: Option<String>,
    pub codec: Option<String>,
    pub channels: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct WatchChapter {
    pub title: String,
    pub start_seconds: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct WatchMarker {
    pub start_seconds: f64,
    pub end_seconds: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct AudioPreferenceUpdate {
    pub audio_track_index: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_language: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct SubtitlePreferenceUpdate {
    /// -1 for no subtitles.
    pub subtitle_track_index: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle_language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle_mode: Option<String>,
    /// Which track it was. The server forgets what is left out, and the next episode could start with another one in
    /// the same language.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_signature: Option<SubtitleSignatureUpdate>,
}

/// What tells a track from the others, in any file.
#[derive(Clone, Debug, Default, Serialize)]
pub struct SubtitleSignatureUpdate {
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub forced: bool,
    pub hearing_impaired: bool,
}

impl From<&SubtitleInventoryItemV3> for SubtitleSignatureUpdate {
    fn from(track: &SubtitleInventoryItemV3) -> Self {
        Self {
            source: track.source.clone(),
            language: track.language.clone(),
            codec: track.codec.clone(),
            label: track.label.clone(),
            forced: track.forced,
            hearing_impaired: track.hearing_impaired,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct SubtitleSearchResult {
    pub id: String,
    pub provider: String,
    pub language: String,
    pub release_name: String,
    pub score: f64,
    pub hearing_impaired: bool,
}

/// One of the results, asked for as the search gave it.
#[derive(Clone, Debug, Serialize)]
pub struct SubtitleDownloadBody {
    pub media_file_id: String,
    pub provider: String,
    pub subtitle_id: String,
    pub language: String,
    pub release_name: String,
    pub score: f64,
    pub hearing_impaired: bool,
}

#[derive(Debug, Deserialize)]
pub struct ProgressSyncBatchResult {
    pub items: Vec<ProgressSyncResult>,
}

#[derive(Debug, Deserialize)]
pub struct ProgressSyncResult {
    pub index: usize,
    /// success or failure.
    pub status: String,
    pub failure: Option<BulkItemFailure>,
}

#[derive(Debug, Deserialize)]
pub struct BulkItemFailure {
    pub status: u16,
}

/// Where a title was left while the server did not listen.
#[derive(Clone, Debug, Serialize)]
pub struct ProgressSyncItem {
    pub media_item_id: String,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub updated_at: String,
}

// ---- copies kept on this PC ---------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct DownloadCapability {
    pub enabled: bool,
    pub allowed: bool,
    pub file_delivery: bool,
    pub quality_presets: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct DownloadCreated {
    pub items: Vec<DownloadEntry>,
}

/// What the server knows of one copy on one device.
#[derive(Clone, Debug, Deserialize)]
pub struct DownloadEntry {
    pub id: String,
    /// The film, or the series.
    pub content_id: String,
    pub episode_id: Option<String>,
    pub file_size: u64,
    /// preparing, ready, downloading, completed, failed, cancelled or revoked.
    pub status: String,
    /// Changes when the file is replaced by another.
    pub revision: u64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct DownloadManifest {
    pub container: String,
    pub file_size: u64,
    #[serde(default)]
    pub subtitles: Vec<OfflineSubtitle>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct OfflineSubtitle {
    pub language: String,
    pub format: String,
    pub forced: bool,
    pub hearing_impaired: bool,
    pub fetch_url: String,
}
