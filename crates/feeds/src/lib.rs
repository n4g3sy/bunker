//! Playlists and guides: where they come from, how they are fetched, and the local copy that the
//! screens read. No window.
//!
//! Addresses and logins of providers are secrets. They are [`tv::playlist::Address`]es, which do
//! not print themselves, and no error of this crate repeats one.

pub mod backup;
mod error;
pub mod espn;
pub mod fetch;
pub mod matches;
pub mod refresh;
pub mod store;
pub mod xtream;

pub use error::{Error, Result};
pub use refresh::{Refreshed, change, refresh};
pub use store::Store;

use std::path::PathBuf;

use tv::playlist::Address;

/// Where a file is.
#[derive(Debug, Clone, PartialEq)]
pub enum Place {
    Web(Address),
    File(PathBuf),
}

/// What the user adds.
#[derive(Debug, Clone, PartialEq)]
pub enum Origin {
    /// An M3U playlist.
    Playlist(Place),
    /// An account on a server that speaks the Xtream API.
    Xtream(xtream::Login),
    /// An XMLTV guide, plain or gzipped.
    Guide(Place),
}

impl Origin {
    /// It came from a backup without its link or its login, and waits for it.
    pub fn is_blank(&self) -> bool {
        match self {
            Self::Playlist(Place::Web(link)) | Self::Guide(Place::Web(link)) => link.reveal().is_empty(),
            Self::Xtream(login) => login.server.reveal().is_empty(),
            Self::Playlist(Place::File(_)) | Self::Guide(Place::File(_)) => false,
        }
    }
}
