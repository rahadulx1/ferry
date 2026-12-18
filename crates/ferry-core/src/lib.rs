//! ferry-core: the Ferry download engine (probe, segment, rebalance, resume).
pub mod checksum;
pub mod download;
pub mod error;
pub mod hosts;
pub mod limiter;
pub mod net;
pub mod probe;
pub mod segment;

pub use download::{download, DownloadOptions, Progress};
pub use error::{Error, Result};
pub use probe::{probe, ProbeInfo};
pub use checksum::{Algo, Checksum};
pub use hosts::HostLimits;
pub use limiter::Limiter;
pub use net::NetOptions;
