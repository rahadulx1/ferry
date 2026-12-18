//! ferry-core: the Ferry download engine (probe, segment, rebalance, resume).
pub mod download;
pub mod error;
pub mod probe;
pub mod segment;

pub use download::{download, DownloadOptions, Progress};
pub use error::{Error, Result};
pub use probe::{probe, ProbeInfo};
