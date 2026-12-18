//! Daily yt-dlp self-update from GitHub releases. HTTP is injectable so tests never touch the network.
use crate::{Error, Result};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;

pub const LATEST_URL: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";
pub const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

pub trait Http: Send + Sync {
    fn get(&self, url: &str) -> BoxFuture<'static, Result<Vec<u8>>>;
}

/// The real thing, over reqwest.
pub struct ReqwestHttp(pub reqwest::Client);

impl Default for ReqwestHttp {
    fn default() -> Self {
        Self(reqwest::Client::builder().user_agent("ferry-download-manager").build().expect("http client"))
    }
}

impl Http for ReqwestHttp {
    fn get(&self, url: &str) -> BoxFuture<'static, Result<Vec<u8>>> {
        let (c, url) = (self.0.clone(), url.to_owned());
        Box::pin(async move {
            let r = c.get(&url).send().await.map_err(|e| Error::Network(e.to_string()))?;
            if !r.status().is_success() {
                return Err(Error::Network(format!("{} from {url}", r.status())));
            }
            Ok(r.bytes().await.map_err(|e| Error::Network(e.to_string()))?.to_vec())
        })
    }
}

/// Release asset to download for this OS and CPU (`std::env::consts` names).
pub fn asset_name(os: &str, arch: &str) -> &'static str {
    match (os, arch) {
        ("macos", _) => "yt-dlp_macos",
        ("windows", "aarch64") => "yt-dlp_arm64.exe",
        ("windows", _) => "yt-dlp.exe",
        (_, "aarch64") => "yt-dlp_linux_aarch64",
        _ => "yt-dlp_linux",
    }
}

pub fn current_asset() -> &'static str {
    asset_name(std::env::consts::OS, std::env::consts::ARCH)
}

/// yt-dlp versions are dates (`2025.11.12`, sometimes with a `.N` suffix): compare numerically.
pub fn is_newer(latest: &str, current: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> { v.trim().trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (a, b) = (parts(latest), parts(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

#[derive(Debug, Clone, PartialEq)]
pub enum UpdateOutcome {
    /// Checked less than a day ago.
    Skipped,
    UpToDate { version: String },
    Updated { from: Option<String>, to: String },
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}
#[derive(Serialize, Deserialize, Default)]
struct State {
    last_check: u64,
}

pub struct Updater {
    pub http: Arc<dyn Http>,
    /// Where the yt-dlp binary lives (replaced in place).
    pub sidecar: PathBuf,
    pub state_file: PathBuf,
    pub asset: String,
}

fn sha_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

impl Updater {
    pub fn new(http: Arc<dyn Http>, sidecar: PathBuf) -> Self {
        let state_file = sidecar.with_file_name("yt-dlp.update.json");
        Self { http, sidecar, state_file, asset: current_asset().to_owned() }
    }

    /// Check GitHub (at most once a day unless `force`) and replace the sidecar if a newer
    /// release exists. The download is verified against the release's `SHA2-256SUMS`;
    /// without a matching checksum nothing is installed. `now` is unix seconds.
    pub async fn run(&self, current: Option<&str>, now: u64, force: bool) -> Result<UpdateOutcome> {
        let state: State = std::fs::read_to_string(&self.state_file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        if !force && state.last_check != 0 && now < state.last_check + CHECK_INTERVAL_SECS {
            return Ok(UpdateOutcome::Skipped);
        }
        let rel: Release = serde_json::from_slice(&self.http.get(LATEST_URL).await?).map_err(|e| Error::Parse(format!("release info: {e}")))?;
        let outcome = if current.is_some_and(|c| !is_newer(&rel.tag_name, c)) {
            UpdateOutcome::UpToDate { version: rel.tag_name.clone() }
        } else {
            let find = |n: &str| rel.assets.iter().find(|a| a.name == n).map(|a| a.browser_download_url.clone());
            let bin_url = find(&self.asset).ok_or_else(|| Error::Network(format!("release {} has no {}", rel.tag_name, self.asset)))?;
            let sums_url = find("SHA2-256SUMS").ok_or_else(|| Error::Network("release has no SHA2-256SUMS; refusing to install".into()))?;
            let sums = String::from_utf8_lossy(&self.http.get(&sums_url).await?).into_owned();
            let want = sums
                .lines()
                .filter_map(|l| l.split_once(char::is_whitespace))
                .find(|(_, n)| n.trim().trim_start_matches('*') == self.asset)
                .map(|(h, _)| h.to_ascii_lowercase())
                .ok_or_else(|| Error::Checksum(format!("{} (not listed in SHA2-256SUMS)", self.asset)))?;
            let bin = self.http.get(&bin_url).await?;
            if sha_hex(&bin) != want {
                return Err(Error::Checksum(self.asset.clone()));
            }
            let tmp = self.sidecar.with_extension("new");
            if let Some(dir) = self.sidecar.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&tmp, &bin)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
            }
            std::fs::rename(&tmp, &self.sidecar).inspect_err(|_| {
                let _ = std::fs::remove_file(&tmp);
            })?;
            UpdateOutcome::Updated { from: current.map(str::to_owned), to: rel.tag_name.clone() }
        };
        // only a completed check counts: failures retry on the next start
        if let Some(dir) = self.state_file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.state_file, serde_json::to_string(&State { last_check: now }).unwrap())?;
        Ok(outcome)
    }
}
