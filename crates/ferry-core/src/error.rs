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
    #[error("checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("not enough disk space: need {need} bytes, {available} available")]
    DiskFull { need: u64, available: u64 },
    #[error("invalid option: {0}")]
    Invalid(String),
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("settings: {0}")]
    Settings(String),
    #[error("no such download: {0}")]
    NotFound(i64),
    #[error("server ended a ranged reply early")]
    ShortRead,
    #[error("server sent a different byte range than requested")]
    BadRange,
    #[error("server ignores range requests")]
    RangeIgnored,
    #[error("timed out: {0}")]
    Timeout(&'static str),
    #[error("{0}")]
    External(String),
    #[error("download cancelled")]
    Cancelled,
    #[error("segment failed after {0} retries")]
    RetriesExhausted(u32),
}
pub type Result<T> = std::result::Result<T, Error>;
