//! A fake Silo server: the operations of `/api/v2` that Bunker uses, shaped like the real
//! contract, over invented titles. It runs on its own thread so that a test, or the app, can
//! start it next to whatever executor it has.

mod api;
mod art;
mod auth;
mod card;
mod data;
mod media;
mod page;
mod problem;
mod room;
mod server;
mod state;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub use state::{DOUBLE, LogEntry, PlaybackMode, RoomsMode};

/// Credentials of the only account.
pub const USERNAME: &str = "demo";
pub const PASSWORD: &str = "demo-password";

/// How the server is set up. Everything has a working default.
#[derive(Debug, Clone)]
pub struct Options {
    /// Port on 127.0.0.1; 0 picks a free one.
    pub port: u16,
    /// Where the files named in the fixtures are looked up.
    pub media_dir: PathBuf,
    /// Extra generated films, to test large libraries.
    pub extra_titles: usize,
    /// Approve a device sign-in by itself once it has waited this long.
    pub auto_approve_after: Option<Duration>,
    /// Lifetime of an access token.
    pub access_ttl: Duration,
    /// The `interval` of the device flow. The contract counts it in whole seconds.
    pub poll_interval: Duration,
    /// How long a requested title takes to download.
    pub download_time: Duration,
}

impl Default for Options {
    fn default() -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        Self {
            port: 0,
            media_dir: home.join(".cache/bunker-media"),
            extra_titles: 0,
            auto_approve_after: None,
            access_ttl: Duration::from_secs(3600),
            poll_interval: Duration::from_secs(2),
            download_time: Duration::from_secs(180),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot listen on 127.0.0.1:{port}: {source}. Choose another port")]
    Bind { port: u16, source: std::io::Error },
    #[error("cannot start the server thread: {0}")]
    Thread(#[source] std::io::Error),
    #[error("the built-in fixtures are invalid: {0}")]
    Fixtures(#[from] serde_json::Error),
}

/// A running fake server. Dropping it frees the port.
pub struct Mock {
    app: Arc<state::App>,
    addr: SocketAddr,
    server: Option<server::Server>,
}

impl Mock {
    pub fn start(options: Options) -> Result<Self, Error> {
        let port = options.port;
        let app = Arc::new(state::App::new(options)?);
        let (server, addr) = server::start(Arc::clone(&app), port)?;
        Ok(Self { app, addr, server: Some(server) })
    }

    /// Base address, without `/api/v2`.
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Stops listening and closes every connection. What the server knows is kept.
    pub fn stop(&mut self) {
        self.server = None;
    }

    /// Listens again on the same port after [`Mock::stop`].
    pub fn resume(&mut self) -> Result<(), Error> {
        if self.server.is_none() {
            let (server, _) = server::start(Arc::clone(&self.app), self.addr.port())?;
            self.server = Some(server);
        }
        Ok(())
    }

    /// While offline, connections are accepted and dropped without an answer, except `/mock/*`.
    pub fn set_offline(&self, offline: bool) {
        self.app.set_offline(offline);
    }

    /// Delays every API answer.
    pub fn set_slow(&self, delay: Option<Duration>) {
        self.app.switches().slow = delay;
    }

    /// Answers `status` to the next `times` requests of `path`, written without `/api/v2`.
    /// A trailing `*` matches a prefix.
    pub fn fail(&self, path: &str, status: u16, times: u32) {
        self.app.add_failure(path, status, times);
    }

    /// Approves the pending device sign-ins. False when none was waiting.
    pub fn approve(&self) -> bool {
        self.app.approve_pending()
    }

    /// Makes every access token issued so far expired. Refresh tokens stay valid.
    pub fn expire_tokens(&self) {
        self.app.expire_tokens();
    }

    /// What `POST /playback/start` answers from now on.
    pub fn set_playback(&self, mode: PlaybackMode) {
        self.app.switches().playback = mode;
    }

    /// Ends every events socket with a close code: 4001 access changed, 4002 credential
    /// invalid, 4003 lifetime ended, 4004 authority unavailable.
    pub fn close_events(&self, code: u16) {
        self.app.close_events(code);
    }

    /// Tells the events sockets that a title of the library changed. False for an unknown id.
    pub fn item_changed(&self, content_id: &str) -> bool {
        self.app.item_changed(content_id)
    }

    /// What the server says of watching together.
    pub fn set_rooms(&self, mode: RoomsMode) {
        self.app.switches().rooms = mode;
    }

    /// Makes a request end badly: `failed` or `declined`. Returns whether there was one of this title.
    pub fn settle(&self, title: &str, outcome: &'static str) -> bool {
        self.app.settle(title, outcome)
    }

    /// Puts the clock of the rooms ahead of this one, by so many seconds.
    pub fn set_ahead(&self, seconds: f64) {
        self.app.switches().ahead = seconds;
    }

    /// What somebody else does in the only room, or what happens to it: `join`, `leave`, `play`, `pause`, `seek`,
    /// `stall`, `recover`, `guests` (they may do everything), `stop`, `cut` (the sockets, as a network does), `renew`,
    /// `close`, or `state`. Returns the room afterwards: where each member says it is.
    pub fn room(&self, act: &str, at: Option<f64>) -> Option<serde_json::Value> {
        self.app.act_in_room(act, at)
    }

    /// Opens a room held by somebody else, for a film or an episode. Returns its code.
    pub fn foreign_room(&self, content_id: &str) -> Option<String> {
        self.app.foreign_room(content_id)
    }

    /// The requests received so far: method, path and status, never a token.
    pub fn log(&self) -> Vec<LogEntry> {
        self.app.store().log.iter().cloned().collect()
    }

    /// Progress, watchlist, requests and open playback sessions, as `GET /mock/state` gives them.
    pub fn state(&self) -> serde_json::Value {
        self.app.snapshot()
    }
}
