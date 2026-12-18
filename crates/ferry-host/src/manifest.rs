//! Native messaging host manifests, one per browser family.
//! macOS and Linux write JSON files; Windows needs registry keys (done by the installer).
use serde_json::json;
use std::path::{Path, PathBuf};

pub const HOST_NAME: &str = "app.ferry.host";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Chromium,
    Firefox,
}

pub struct Target {
    pub browser: &'static str,
    pub family: Family,
    pub dir: PathBuf,
}

/// Manifest JSON. Chromium lists allowed extension origins; Firefox lists extension ids.
pub fn manifest(family: Family, host_path: &Path, extension_ids: &[String]) -> serde_json::Value {
    let mut m = json!({
        "name": HOST_NAME,
        "description": "Ferry Download Manager",
        "path": host_path,
        "type": "stdio",
    });
    match family {
        Family::Chromium => {
            m["allowed_origins"] = extension_ids.iter().map(|id| format!("chrome-extension://{id}/")).collect();
        }
        Family::Firefox => m["allowed_extensions"] = json!(extension_ids),
    }
    m
}

pub fn targets(home: &Path) -> Vec<Target> {
    let t = |browser, family, rel: &str| Target { browser, family, dir: home.join(rel) };
    if cfg!(target_os = "macos") {
        let s = "Library/Application Support";
        vec![
            t("Chrome", Family::Chromium, &format!("{s}/Google/Chrome/NativeMessagingHosts")),
            t("Chromium", Family::Chromium, &format!("{s}/Chromium/NativeMessagingHosts")),
            t("Edge", Family::Chromium, &format!("{s}/Microsoft Edge/NativeMessagingHosts")),
            t("Brave", Family::Chromium, &format!("{s}/BraveSoftware/Brave-Browser/NativeMessagingHosts")),
            t("Opera", Family::Chromium, &format!("{s}/com.operasoftware.Opera/NativeMessagingHosts")),
            t("Firefox", Family::Firefox, &format!("{s}/Mozilla/NativeMessagingHosts")),
        ]
    } else {
        vec![
            t("Chrome", Family::Chromium, ".config/google-chrome/NativeMessagingHosts"),
            t("Chromium", Family::Chromium, ".config/chromium/NativeMessagingHosts"),
            t("Edge", Family::Chromium, ".config/microsoft-edge/NativeMessagingHosts"),
            t("Brave", Family::Chromium, ".config/BraveSoftware/Brave-Browser/NativeMessagingHosts"),
            t("Opera", Family::Chromium, ".config/opera/NativeMessagingHosts"),
            t("Firefox", Family::Firefox, ".mozilla/native-messaging-hosts"),
        ]
    }
}

/// Write the manifest for every browser whose profile folder exists
/// (so we don't create folders for browsers that aren't installed). Returns browsers written.
pub fn install(home: &Path, host_path: &Path, chromium_ids: &[String], firefox_ids: &[String]) -> std::io::Result<Vec<&'static str>> {
    let mut done = vec![];
    for t in targets(home) {
        let Some(parent) = t.dir.parent() else { continue };
        if !parent.exists() {
            continue;
        }
        let ids = if t.family == Family::Chromium { chromium_ids } else { firefox_ids };
        if ids.is_empty() {
            continue;
        }
        std::fs::create_dir_all(&t.dir)?;
        let body = serde_json::to_string_pretty(&manifest(t.family, host_path, ids)).unwrap();
        std::fs::write(t.dir.join(format!("{HOST_NAME}.json")), body)?;
        done.push(t.browser);
    }
    Ok(done)
}

pub fn uninstall(home: &Path) -> std::io::Result<usize> {
    let mut n = 0;
    for t in targets(home) {
        let f = t.dir.join(format!("{HOST_NAME}.json"));
        if f.exists() {
            std::fs::remove_file(f)?;
            n += 1;
        }
    }
    Ok(n)
}
