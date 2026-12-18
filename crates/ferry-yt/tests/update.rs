use ferry_yt::update::{asset_name, is_newer, Http, UpdateOutcome, Updater, CHECK_INTERVAL_SECS};
use futures_util::future::BoxFuture;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct FakeHttp {
    files: Mutex<HashMap<String, Vec<u8>>>,
    gets: AtomicUsize,
}

impl FakeHttp {
    fn put(&self, url: &str, body: impl Into<Vec<u8>>) {
        self.files.lock().unwrap().insert(url.into(), body.into());
    }
}

impl Http for FakeHttp {
    fn get(&self, url: &str) -> BoxFuture<'static, ferry_yt::Result<Vec<u8>>> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        let r = self.files.lock().unwrap().get(url).cloned().ok_or_else(|| ferry_yt::Error::Network(format!("404 {url}")));
        Box::pin(async move { r })
    }
}

fn tmp(tag: &str) -> PathBuf {
    use std::sync::atomic::AtomicU64;
    static N: AtomicU64 = AtomicU64::new(0);
    let d = std::env::temp_dir().join(format!("fyu-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

fn setup(new_bin: &[u8], sums_hash: Option<String>, tag: &str) -> (Arc<FakeHttp>, Updater, PathBuf) {
    let h = Arc::new(FakeHttp::default());
    h.put(
        ferry_yt::update::LATEST_URL,
        format!(
            r#"{{"tag_name":"{tag}","assets":[
              {{"name":"yt-dlp_macos","browser_download_url":"http://dl/yt-dlp_macos"}},
              {{"name":"yt-dlp.exe","browser_download_url":"http://dl/other"}},
              {{"name":"SHA2-256SUMS","browser_download_url":"http://dl/sums"}}]}}"#
        ),
    );
    h.put("http://dl/yt-dlp_macos", new_bin);
    let hash = sums_hash.unwrap_or_else(|| sha(new_bin));
    h.put("http://dl/sums", format!("{hash}  yt-dlp_macos\n{}  yt-dlp.exe\n", "0".repeat(64)));
    let dir = tmp(tag);
    let sidecar = dir.join("yt-dlp");
    std::fs::write(&sidecar, b"old binary").unwrap();
    let u = Updater { http: h.clone(), sidecar: sidecar.clone(), state_file: dir.join("yt-dlp.update.json"), asset: "yt-dlp_macos".into() };
    (h, u, sidecar)
}

#[test]
fn version_comparison_and_asset_names() {
    assert!(is_newer("2025.11.12", "2025.10.22"));
    assert!(is_newer("2026.01.05", "2025.12.31"));
    assert!(!is_newer("2025.11.12", "2025.11.12"));
    assert!(!is_newer("2025.11.12", "2025.11.30"));
    assert!(is_newer("2025.11.12.1", "2025.11.12"));
    assert_eq!(asset_name("macos", "aarch64"), "yt-dlp_macos");
    assert_eq!(asset_name("macos", "x86_64"), "yt-dlp_macos");
    assert_eq!(asset_name("linux", "x86_64"), "yt-dlp_linux");
    assert_eq!(asset_name("linux", "aarch64"), "yt-dlp_linux_aarch64");
    assert_eq!(asset_name("windows", "x86_64"), "yt-dlp.exe");
    assert_eq!(asset_name("windows", "aarch64"), "yt-dlp_arm64.exe");
}

#[tokio::test]
async fn newer_release_replaces_the_sidecar_after_checksum_verification() {
    let (h, u, sidecar) = setup(b"NEW BINARY", None, "2026.01.05");
    let out = u.run(Some("2025.11.12"), 1_000_000, false).await.unwrap();
    assert_eq!(out, UpdateOutcome::Updated { from: Some("2025.11.12".into()), to: "2026.01.05".into() });
    assert_eq!(std::fs::read(&sidecar).unwrap(), b"NEW BINARY");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(std::fs::metadata(&sidecar).unwrap().permissions().mode() & 0o111, 0, "must stay executable");
    }
    assert!(h.gets.load(Ordering::SeqCst) >= 3);
    // a second check within a day does not touch the network
    let before = h.gets.load(Ordering::SeqCst);
    assert_eq!(u.run(Some("2026.01.05"), 1_000_000 + CHECK_INTERVAL_SECS - 1, false).await.unwrap(), UpdateOutcome::Skipped);
    assert_eq!(h.gets.load(Ordering::SeqCst), before);
    // after a day it checks again and finds nothing new
    assert_eq!(
        u.run(Some("2026.01.05"), 1_000_000 + CHECK_INTERVAL_SECS, false).await.unwrap(),
        UpdateOutcome::UpToDate { version: "2026.01.05".into() }
    );
    // force ignores the daily gate
    let before = h.gets.load(Ordering::SeqCst);
    u.run(Some("2026.01.05"), 1_000_001 + CHECK_INTERVAL_SECS, true).await.unwrap();
    assert!(h.gets.load(Ordering::SeqCst) > before);
}

#[tokio::test]
async fn checksum_mismatch_leaves_the_old_binary_alone() {
    let (_h, u, sidecar) = setup(b"TAMPERED", Some("ab".repeat(32)), "2026.01.05");
    let e = u.run(Some("2025.11.12"), 5, false).await.unwrap_err();
    assert!(e.to_string().contains("checksum"), "{e}");
    assert_eq!(std::fs::read(&sidecar).unwrap(), b"old binary");
    assert!(!sidecar.with_extension("new").exists());
}

#[tokio::test]
async fn missing_sums_or_network_failure_do_not_update_or_burn_the_daily_check() {
    let (h, u, sidecar) = setup(b"NEW", None, "2026.01.05");
    h.files.lock().unwrap().remove("http://dl/sums");
    assert!(u.run(Some("2025.11.12"), 5, false).await.is_err());
    assert_eq!(std::fs::read(&sidecar).unwrap(), b"old binary");
    // the failed check was not recorded, so the next attempt is not skipped
    h.put("http://dl/sums", format!("{}  yt-dlp_macos\n", sha(b"NEW")));
    assert!(matches!(u.run(Some("2025.11.12"), 6, false).await.unwrap(), UpdateOutcome::Updated { .. }));
}

#[tokio::test]
async fn unknown_current_version_installs_the_release() {
    let (_h, u, sidecar) = setup(b"FIRST", None, "2026.01.05");
    std::fs::remove_file(&sidecar).unwrap();
    let out = u.run(None, 1, false).await.unwrap();
    assert_eq!(out, UpdateOutcome::Updated { from: None, to: "2026.01.05".into() });
    assert_eq!(std::fs::read(&sidecar).unwrap(), b"FIRST");
}
