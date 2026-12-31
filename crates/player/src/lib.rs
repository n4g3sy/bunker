//! Safe wrapper over libmpv: typed commands and events, and frames as dma-bufs from
//! [`dmabuf::FrameProducer`]. No knowledge of Silo or of any UI toolkit.
//!
//! Ported from Osmose (`crates/player`, same author).

#![deny(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used))]

mod config;
mod decoders;
pub mod dmabuf;
mod engine;
mod error;
mod hdr;
mod header;
pub mod options;
mod parse;
mod player;
mod types;

pub use config::{Backend, Hwdec, PlayerConfig};
pub use decoders::{Decoder, Decoders, decoders};
pub use error::{PlayerError, Result};
pub use hdr::HdrKind;
pub use header::encode_header_fields;
pub use parse::{parse_chapters, parse_tracks};
pub use player::{Outputs, Player};
pub use types::{
    AudioDevice, Beside, Chapter, EndReason, LoadRequest, PlayerEvent, PlayerStats, SeekTo, Track, TrackKind,
    VideoParams,
};
