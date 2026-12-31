//! What there is to watch. No GPUI, no mpv.

pub mod db;
pub mod diary;
pub mod local;
pub mod model;
pub mod offline;
pub mod sample;
pub mod sheet;
pub mod sync;
pub mod text;

pub use db::Db;
pub use model::{Art, Kind, Library, Next, Remote, Scene, Title};
pub use sheet::Sheet;
