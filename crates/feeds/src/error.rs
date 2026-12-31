pub type Result<T> = std::result::Result<T, Error>;

/// Every message is safe to show and to log: none holds an address or a login.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("this is not an address")]
    BadAddress,
    #[error("the server cannot be reached")]
    Offline,
    /// It answered, but not with the file.
    #[error("the server refused ({0})")]
    Refused(u16),
    #[error("the login is wrong, or it has expired")]
    Login,
    #[error("the file is too big")]
    TooBig,
    #[error("there is no channel in this playlist")]
    NoChannels,
    #[error("there is no programme for these days in this guide")]
    NoProgrammes,
    #[error("the server sent something unexpected")]
    Unexpected,
    #[error(transparent)]
    Guide(#[from] tv::guide::GuideError),
    #[error("the file could not be read or written: {0}")]
    Io(#[from] std::io::Error),
    #[error("database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("this database comes from a newer version")]
    TooNew,
    #[error("this source is no longer there")]
    Gone,
}

impl From<reqwest::Error> for Error {
    fn from(error: reqwest::Error) -> Self {
        // The address holds the login: never in a message.
        log::debug!("request failed: {}", error.without_url());
        Self::Offline
    }
}
