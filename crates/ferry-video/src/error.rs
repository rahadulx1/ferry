#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("this stream is protected by DRM ({0}); Ferry does not download DRM-protected video")]
    Drm(String),
    #[error("could not parse playlist: {0}")]
    Parse(String),
    #[error("unsupported stream: {0}")]
    Unsupported(String),
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    #[error("server returned status {0} for {1}")]
    Status(u16, String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("ffmpeg failed: {0}")]
    Mux(String),
    #[error("decryption failed: {0}")]
    Decrypt(String),
    #[error("download cancelled")]
    Cancelled,
    #[error(transparent)]
    Core(#[from] ferry_core::Error),
}
pub type Result<T> = std::result::Result<T, Error>;
