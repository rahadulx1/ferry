use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const CURRENT_SCHEMA: u32 = 1;

/// `settings.toml`, versioned by `schema` so later releases can migrate it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub schema: u32,
    pub download_dir: PathBuf,
    pub connections: u32,
    pub per_host_cap: usize,
    /// Global speed limit in bytes/sec; 0 = unlimited.
    pub speed_limit: u64,
    pub max_parallel: u32,
    pub proxy: Option<String>,
    pub user_agent: Option<String>,
    /// On add, look for `<url>.sha256` next to the file and verify against it.
    pub auto_checksum: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema: CURRENT_SCHEMA,
            download_dir: std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(|h| PathBuf::from(h).join("Downloads"))
                .unwrap_or_else(|| PathBuf::from("Downloads")),
            connections: 8,
            per_host_cap: 8,
            speed_limit: 0,
            max_parallel: 4,
            proxy: None,
            user_agent: None,
            auto_checksum: true,
        }
    }
}

impl Settings {
    /// Load, migrating older schemas; a missing file yields defaults.
    pub fn load(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        let mut s: Settings = toml::from_str(&text).map_err(|e| Error::Settings(e.to_string()))?;
        if s.schema > CURRENT_SCHEMA {
            return Err(Error::Settings(format!(
                "settings schema {} is newer than this version supports ({CURRENT_SCHEMA})",
                s.schema
            )));
        }
        s.migrate();
        Ok(s)
    }

    fn migrate(&mut self) {
        // schema 0 (hand-written files without a version) -> 1: nothing to rewrite yet.
        self.schema = CURRENT_SCHEMA;
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self).map_err(|e| Error::Settings(e.to_string()))?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }
}

/// Per-user app-data directory (`FERRY_DATA_DIR` overrides it).
pub fn default_data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("FERRY_DATA_DIR") {
        return PathBuf::from(d);
    }
    let home = || std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    if cfg!(target_os = "macos") {
        home().join("Library/Application Support/Ferry")
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home()).join("Ferry")
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share")).join("ferry")
    }
}
