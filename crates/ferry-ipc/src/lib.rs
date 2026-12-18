//! ferry-ipc: message types, framing and local-socket transport shared by the
//! Ferry app, the native messaging host and the CLI.
pub mod frame;
pub mod message;
pub mod transport;

pub use message::{AddParams, DownloadInfo, FailedAdd, GrabFile, GrabParams, YtParams, EventMsg, Request, Response, PROTOCOL_VERSION};
pub use transport::{endpoint_path, serve, Client, Handler, ServerHandle};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("frame of {0} bytes exceeds the {MAX_FRAME} byte limit")]
    TooLarge(usize),
    #[error("connection closed")]
    Closed,
    #[error("ferry is not running (cannot reach {0})")]
    NotRunning(String),
    #[error("another Ferry instance is already running at {0}")]
    AlreadyRunning(String),
    #[error("server error: {0}")]
    Server(String),
}
pub type Result<T> = std::result::Result<T, Error>;

/// Largest accepted frame; protects against a corrupt or hostile length prefix.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;
