//! The video files of this PC: which ones there are, what each one is, and when that changes.
//!
//! Nothing inside the user's folders is ever renamed, moved, written to or deleted: files there are only opened for
//! reading. The crate writes its index, at the path the caller gives, and the hand matches next to it
//! (`<index>.matches`).
//!
//! - [`Index`] scans folders and describes what it found. It blocks: call it away from the UI thread.
//! - [`tmdb::Tmdb`] is asynchronous. The index says what to ask ([`Index::lookups`]) and keeps the answers
//!   ([`Index::record`]), so nothing is asked twice.
//! - [`watch`] calls back when the folders change.

mod index;
mod names;
mod nfo;
mod text;
pub mod tmdb;
mod walk;
mod watch;

use std::path::PathBuf;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

pub use index::{Index, Report};
pub use tmdb::{Answer, Lookup, Tmdb};
pub use walk::count_videos;
pub use watch::{WatchError, Watcher, watch};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Film,
    Series,
}

/// A film or a series, whatever file holds it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Work {
    pub kind: Kind,
    pub title: String,
    pub year: Option<u16>,
    /// The identifier on TMDB, of the film or of the series.
    pub tmdb: Option<u64>,
    /// `tt0133093`.
    pub imdb: Option<String>,
    pub overview: String,
    /// Director, or creators of a series.
    pub director: String,
    /// Length in minutes, as announced. The measured one is [`Video::minutes`].
    pub runtime: Option<u32>,
    /// Path of the image on TMDB (`/abc.jpg`), to be put after the address of its image server.
    pub poster: Option<String>,
    pub backdrop: Option<String>,
}

impl Work {
    /// What the user types to match a file by hand.
    pub fn typed(kind: Kind, title: &str, year: Option<u16>) -> Self {
        Self { kind, title: title.trim().to_owned(), year, ..Self::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Episode {
    /// 0 for specials.
    pub season: u32,
    pub number: u32,
    /// The last one, when the file holds several.
    pub last: Option<u32>,
    pub title: String,
    pub overview: String,
}

/// What said what a file is, the strongest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    Hand,
    Nfo,
    /// An identifier written in a name.
    Id,
    Name,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Identity {
    pub work: Work,
    /// Absent for a film, and for a file of a series whose number is unknown.
    pub episode: Option<Episode>,
    pub by: Source,
}

/// What the caller reads in a video file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
    pub minutes: f32,
}

/// Local images that go with a video.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Artwork {
    /// Of the film, or of the series.
    pub poster: Option<PathBuf>,
    pub backdrop: Option<PathBuf>,
    /// Of this file alone, such as the image of an episode.
    pub thumb: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Video {
    /// Not always UTF-8.
    pub path: PathBuf,
    pub size: u64,
    pub modified: SystemTime,
    /// When the index first saw it.
    pub added: SystemTime,
    pub minutes: Option<f32>,
    pub subtitles: Vec<PathBuf>,
    pub artwork: Artwork,
    /// `None` when nobody knows what it is: the user can match it by hand.
    pub identity: Option<Identity>,
    /// Its folder is unplugged or unreadable.
    pub absent: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}. Check that the disk is mounted and that you may access it.", path.display())]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{} is not a file", .0.display())]
    NotAFile(PathBuf),
    #[error("A match needs a title")]
    NoTitle,
}
