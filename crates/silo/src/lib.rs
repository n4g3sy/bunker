//! Client of a Silo server, API v2. Types are written by hand for the operations in use: unknown fields are ignored and
//! what the contract calls optional stays optional.

mod auth;
mod catalog;
mod client;
pub mod downloads;
mod error;
pub mod events;
pub mod marks;
pub mod playback;
pub mod requests;
pub mod settings;
pub mod together;
pub mod types;

pub use auth::{Poll, Waiting};
pub use catalog::Shelf;
pub use client::{Client, Proof, Tokens, origin};
pub use error::{Error, Result};
pub use events::{Change, Mark, listen};
pub use reqwest::Url;
