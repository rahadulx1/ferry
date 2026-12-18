#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Tool(String),
    #[error("could not read yt-dlp output: {0}")]
    Parse(String),
    #[error("{0}")]
    Invalid(String),
    #[error("network: {0}")]
    Network(String),
    #[error("checksum mismatch for {0}")]
    Checksum(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Core(#[from] ferry_core::Error),
}
pub type Result<T> = std::result::Result<T, Error>;
