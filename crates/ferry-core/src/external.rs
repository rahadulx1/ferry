//! Downloads done by an external tool (yt-dlp, ...) instead of the segment engine.
//! The Manager treats them like any other download: same queue, status and progress events.
//! The tool itself plugs in through `ExternalRunner`, so ferry-core knows nothing about it.
use crate::Result;
use futures_util::future::BoxFuture;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExternalProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed_bps: u64,
}

pub struct ExternalJob {
    pub id: i64,
    pub url: String,
    /// Folder to write into (the category folder chosen when the download was added).
    pub dir: PathBuf,
    /// Opaque, runner-specific options saved with the download (JSON by convention).
    pub opts: Option<String>,
    /// Set to true to stop; return `Error::Cancelled`.
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<dyn Fn(ExternalProgress) + Send + Sync>,
}

pub trait ExternalRunner: Send + Sync {
    /// Run the job and return the path of the finished file.
    fn run(&self, job: ExternalJob) -> BoxFuture<'static, Result<PathBuf>>;
}

#[derive(Debug, Clone, Default)]
pub struct AddExternal {
    /// Runner name, e.g. `youtube`.
    pub kind: String,
    pub url: String,
    /// Expected file name; picks the category folder and a unique placeholder path.
    /// The runner's real file replaces it when the download completes.
    pub file_name: String,
    pub opts: Option<String>,
    pub dir: Option<PathBuf>,
    pub queue_id: Option<i64>,
    pub start: bool,
}
