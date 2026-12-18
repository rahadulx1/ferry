#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("state: {0}")]
    State(#[from] serde_json::Error),
    #[error("server returned status {0}")]
    Status(u16),
    #[error("remote file changed since the download started")]
    Changed,
    #[error("download cancelled")]
    Cancelled,
    #[error("segment failed after {0} retries")]
    RetriesExhausted(u32),
}
pub type Result<T> = std::result::Result<T, Error>;
