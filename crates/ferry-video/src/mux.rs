//! Merging and remuxing through an ffmpeg sidecar. The pipeline only talks to `Muxer`, so
//! tests use `RecordingMuxer` and check the exact argument vectors.
use crate::{Error, Result};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq)]
pub enum MuxJob {
    /// Copy one stream into another container (no re-encoding).
    Remux { input: PathBuf, output: PathBuf },
    /// Combine a video-only and an audio-only file.
    Merge { video: PathBuf, audio: PathBuf, output: PathBuf },
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

impl MuxJob {
    /// ffmpeg arguments for this job.
    pub fn args(&self) -> Vec<String> {
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y"].map(String::from).to_vec();
        match self {
            MuxJob::Remux { input, output } => {
                a.extend(["-i".into(), s(input), "-c".into(), "copy".into()]);
                // AAC in MPEG-TS is ADTS-framed; MP4 wants raw AAC
                if ext(input) == "ts" && matches!(ext(output).as_str(), "mp4" | "m4a" | "mov") {
                    a.extend(["-bsf:a".into(), "aac_adtstoasc".into()]);
                }
                a.push(s(output));
            }
            MuxJob::Merge { video, audio, output } => {
                a.extend(["-i".into(), s(video), "-i".into(), s(audio)]);
                a.extend(["-map", "0:v:0", "-map", "1:a:0", "-c", "copy"].map(String::from));
                a.push(s(output));
            }
        }
        a
    }
    pub fn output(&self) -> &Path {
        match self {
            MuxJob::Remux { output, .. } | MuxJob::Merge { output, .. } => output,
        }
    }
}

pub trait Muxer: Send + Sync {
    fn run(&self, job: &MuxJob) -> Result<()>;
}

/// Shells out to `ffmpeg`.
pub struct FfmpegMuxer {
    pub bin: PathBuf,
}

impl FfmpegMuxer {
    pub fn new(bin: impl Into<PathBuf>) -> Self {
        Self { bin: bin.into() }
    }
    /// `ffmpeg` from PATH, if there is one.
    pub fn locate() -> Option<Self> {
        let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
        std::env::var_os("PATH")?
            .to_str()
            .map(|p| std::env::split_paths(p).map(|d| d.join(name)).find(|c| c.is_file()))
            .flatten()
            .map(Self::new)
    }
}

impl Muxer for FfmpegMuxer {
    fn run(&self, job: &MuxJob) -> Result<()> {
        let out = std::process::Command::new(&self.bin)
            .args(job.args())
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| Error::Mux(format!("cannot run {}: {e}", self.bin.display())))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(Error::Mux(String::from_utf8_lossy(&out.stderr).trim().to_owned()))
        }
    }
}

/// Test double: records jobs and "muxes" by concatenating the inputs into the output.
#[derive(Default)]
pub struct RecordingMuxer {
    pub jobs: Mutex<Vec<MuxJob>>,
    pub fail: bool,
}

impl Muxer for RecordingMuxer {
    fn run(&self, job: &MuxJob) -> Result<()> {
        self.jobs.lock().unwrap().push(job.clone());
        if self.fail {
            return Err(Error::Mux("fake failure".into()));
        }
        let mut data = Vec::new();
        match job {
            MuxJob::Remux { input, .. } => data = std::fs::read(input)?,
            MuxJob::Merge { video, audio, .. } => {
                data.extend(std::fs::read(video)?);
                data.extend(std::fs::read(audio)?);
            }
        }
        std::fs::write(job.output(), data)?;
        Ok(())
    }
}
