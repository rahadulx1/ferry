//! ferry-core: the Ferry download engine (probe, segment, rebalance, resume).
pub mod batch;
pub mod category;
pub mod checksum;
pub mod digest;
pub mod download;
pub mod error;
pub mod external;
pub mod ftp;
pub mod hosts;
pub mod limiter;
pub mod manager;
pub mod net;
pub mod settings;
pub mod store;
pub mod probe;
pub mod scheduler;
pub mod segment;

pub use download::{download, DownloadOptions, Progress};
pub use error::{Error, Result};
pub use probe::{probe, ProbeInfo};
pub use checksum::{Algo, Checksum};
pub use hosts::HostLimits;
pub use limiter::Limiter;
pub use net::NetOptions;
pub use manager::{AddRequest, BatchOutcome, Event, Manager};
pub use settings::Settings;
pub use store::{DownloadRow, Queue, Status, Store};
