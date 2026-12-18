//! ferry-video: HLS and DASH stream downloads, merged through an ffmpeg sidecar.
//! DRM-protected streams are detected and refused.
pub mod dash;
pub mod drm;
pub mod error;
pub mod fetch;
pub mod hls;
pub mod mux;
pub mod pipeline;

pub use error::{Error, Result};
pub use fetch::{FetchOptions, VideoProgress};
pub use hls::Quality;
pub use mux::{FfmpegMuxer, MuxJob, Muxer, RecordingMuxer};
pub use pipeline::{download_dash, download_hls, Report};
