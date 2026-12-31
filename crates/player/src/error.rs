//! Error type of the crate.

/// Everything that can go wrong when driving mpv.
#[derive(Debug, thiserror::Error)]
pub enum PlayerError {
    /// libmpv reported an error.
    #[error("mpv: {0}")]
    Mpv(#[from] libmpv2::Error),
    /// A caller-supplied value is out of range or malformed.
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    /// mpv returned data we could not parse.
    #[error("cannot parse mpv data: {0}")]
    Parse(#[from] serde_json::Error),
    /// The operation needs another backend (e.g. GL renderer on a native player).
    #[error("operation not supported by the {0:?} backend")]
    WrongBackend(crate::Backend),
    /// The dma-buf frame producer could not be set up or failed (GBM, EGL, GL).
    #[error("render: {0}")]
    Render(String),
    /// The event thread could not be started.
    #[error("cannot start event thread: {0}")]
    Thread(#[from] std::io::Error),
}

/// Crate result alias.
pub type Result<T> = std::result::Result<T, PlayerError>;
