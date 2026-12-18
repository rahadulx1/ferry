//! Locating the sidecar binaries (yt-dlp, ffmpeg, Deno).
use crate::{Error, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sidecars {
    pub yt_dlp: Option<PathBuf>,
    pub ffmpeg: Option<PathBuf>,
    pub deno: Option<PathBuf>,
}

fn exe_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    }
}

/// First `name` found in `dirs`, then in the `PATH` value.
pub fn find_binary(name: &str, dirs: &[&Path], path_env: Option<&OsString>) -> Option<PathBuf> {
    let file = exe_name(name);
    let from_path: Vec<PathBuf> = path_env.map(|p| std::env::split_paths(p).collect()).unwrap_or_default();
    dirs.iter().map(|d| d.to_path_buf()).chain(from_path).map(|d| d.join(&file)).find(|c| c.is_file())
}

impl Sidecars {
    /// Ferry's own `bin` folder wins over `PATH`; `FERRY_YT_DLP`, `FERRY_FFMPEG` and
    /// `FERRY_DENO` override both. `env` is injectable for tests.
    pub fn locate(bin_dir: &Path, env: &dyn Fn(&str) -> Option<OsString>) -> Sidecars {
        let path = env("PATH");
        let one = |name: &str, var: &str| -> Option<PathBuf> {
            if let Some(p) = env(var).map(PathBuf::from).filter(|p| p.is_file()) {
                return Some(p);
            }
            find_binary(name, &[bin_dir], path.as_ref())
        };
        Sidecars { yt_dlp: one("yt-dlp", "FERRY_YT_DLP"), ffmpeg: one("ffmpeg", "FERRY_FFMPEG"), deno: one("deno", "FERRY_DENO") }
    }

    pub fn from_env(bin_dir: &Path) -> Sidecars {
        Self::locate(bin_dir, &|k| std::env::var_os(k))
    }

    pub fn require_yt_dlp(&self) -> Result<&Path> {
        self.yt_dlp.as_deref().ok_or_else(|| {
            Error::Tool("yt-dlp is not installed. Use \"Download YouTube components\" (or `ferry yt update`) to install it.".into())
        })
    }
}

pub const DENO_HELP: &str = "YouTube downloads need the Deno JavaScript runtime (yt-dlp cannot solve YouTube's challenges without it). Use \"Download YouTube components\" to install it.";

/// Is a working Deno available? Returns its version.
pub async fn check_deno(s: &Sidecars) -> Result<String> {
    let bin = s.deno.as_deref().ok_or_else(|| Error::Tool(format!("Deno was not found. {DENO_HELP}")))?;
    let out = tokio::process::Command::new(bin)
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| Error::Tool(format!("Deno could not be started ({e}). {DENO_HELP}")))?;
    if !out.status.success() {
        return Err(Error::Tool(format!("Deno failed its version check. {DENO_HELP}")));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.split_whitespace().nth(1).unwrap_or("unknown").to_owned())
}
