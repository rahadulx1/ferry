use crate::checksum::Checksum;
use crate::hosts::{host_of, HostLimits};
use crate::limiter::Limiter;
use crate::net::NetOptions;
use crate::probe::{probe, ProbeInfo};
use crate::segment::{plan, steal, Segment, SegmentState};
use crate::{Error, Result};
use futures_util::StreamExt;
use reqwest::{header, Client};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Progress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed_bps: u64,
    pub segments: Vec<SegmentState>,
}

#[derive(Clone)]
pub struct DownloadOptions {
    /// Connections per file (1..=32, default 8).
    pub connections: u32,
    /// Retries per segment before giving up (default 10).
    pub max_retries: u32,
    /// First backoff delay; doubles each retry (default 1s).
    pub backoff_base: Duration,
    /// Smallest remainder worth splitting for dynamic segmentation.
    pub min_split: u64,
    /// How often segment state is persisted (default 2s).
    pub save_interval: Duration,
    pub client: Option<Client>,
    pub net: NetOptions,
    /// Shared (global) speed limiter.
    pub global_limiter: Option<Arc<Limiter>>,
    /// Per-download speed limit in bytes/sec (0 or None = unlimited).
    pub speed_limit: Option<u64>,
    /// Shared per-host connection cap.
    pub hosts: Option<Arc<HostLimits>>,
    /// Verify before the final rename; the file is deleted on mismatch.
    pub checksum: Option<Checksum>,
    /// Set to true to pause: state is saved and `Error::Cancelled` returned.
    pub cancel: Arc<AtomicBool>,
    pub on_progress: Option<Arc<dyn Fn(Progress) + Send + Sync>>,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            connections: 8,
            max_retries: 10,
            backoff_base: Duration::from_secs(1),
            min_split: 256 * 1024,
            save_interval: Duration::from_secs(2),
            client: None,
            net: NetOptions::default(),
            global_limiter: None,
            speed_limit: None,
            hosts: None,
            checksum: None,
            cancel: Arc::new(AtomicBool::new(false)),
            on_progress: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct SavedState {
    url: String,
    size: u64,
    etag: Option<String>,
    last_modified: Option<String>,
    segments: Vec<SegmentState>,
}

struct Shared {
    file: File,
    url: String,
    client: Client,
    opts: DownloadOptions,
    pending: Mutex<Vec<SegmentState>>,
    active: Mutex<Vec<Arc<Segment>>>,
    done_bytes: AtomicU64,
    host: String,
    local_limiter: Option<Limiter>,
}

fn sidecar(dest: &Path, ext: &str) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(ext);
    PathBuf::from(s)
}

#[cfg(unix)]
fn write_at(f: &File, buf: &[u8], off: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(f, buf, off)
}
#[cfg(windows)]
fn write_at(f: &File, mut buf: &[u8], mut off: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = f.seek_write(buf, off)?;
        buf = &buf[n..];
        off += n as u64;
    }
    Ok(())
}

impl Shared {
    /// Take the next unit of work: a pending segment, else steal half of the busiest one.
    fn next_segment(&self) -> Option<Arc<Segment>> {
        let mut active = self.active.lock().unwrap();
        let st = self
            .pending
            .lock()
            .unwrap()
            .pop()
            .or_else(|| steal(&active, self.opts.min_split))?;
        let seg = Segment::new(st);
        active.push(seg.clone());
        Some(seg)
    }

    fn retire(&self, seg: &Arc<Segment>) {
        self.active.lock().unwrap().retain(|s| !Arc::ptr_eq(s, seg));
    }

    fn snapshot(&self) -> Vec<SegmentState> {
        // same lock order as `next_segment` (active, then pending) so a segment moving
        // from pending to active is never seen twice
        let active = self.active.lock().unwrap();
        let mut v: Vec<_> = self.pending.lock().unwrap().clone();
        v.extend(active.iter().map(|s| s.snapshot()));
        v.retain(|s| s.pos < s.end);
        v
    }

    /// Resolves when pause is requested; lets sleeps and waits be abandoned promptly.
    async fn cancelled(&self) {
        while !self.opts.cancel.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn run_segment(&self, seg: &Arc<Segment>) -> Result<()> {
        let mut attempt = 0u32;
        loop {
            let pos = seg.pos.load(Ordering::SeqCst);
            let end = seg.end.load(Ordering::SeqCst);
            if pos >= end {
                return Ok(());
            }
            let attempted = tokio::select! {
                r = self.stream_range(seg, pos, end) => r,
                _ = self.cancelled() => Err(Error::Cancelled),
            };
            match attempted {
                Ok(()) => return Ok(()),
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(e @ (Error::Status(403) | Error::Status(410) | Error::RangeIgnored)) => return Err(e),
                Err(e) => {
                    if seg.pos.load(Ordering::SeqCst) > pos {
                        attempt = 0; // made progress: reset the retry budget
                        if matches!(e, Error::ShortRead) {
                            continue; // capped reply: just ask for the rest, no backoff
                        }
                    }
                    if attempt >= self.opts.max_retries {
                        return Err(match e {
                            Error::Status(_) | Error::Http(_) | Error::ShortRead | Error::BadRange => {
                                Error::RetriesExhausted(attempt)
                            }
                            other => other,
                        });
                    }
                    let delay = self.opts.backoff_base * 2u32.saturating_pow(attempt.min(10));
                    tokio::select! {
                        _ = tokio::time::sleep(delay.min(Duration::from_secs(60))) => {}
                        _ = self.cancelled() => return Err(Error::Cancelled),
                    }
                    attempt += 1;
                }
            }
        }
    }

    async fn stream_range(&self, seg: &Arc<Segment>, pos: u64, end: u64) -> Result<()> {
        let _permit = match &self.opts.hosts {
            Some(h) => Some(h.acquire(&self.host).await),
            None => None,
        };
        let resp = self
            .opts
            .net
            .send(self.client.get(&self.url).header(header::RANGE, format!("bytes={}-{}", pos, end - 1)))
            .await?;
        if resp.status().as_u16() == 200 {
            return Err(Error::RangeIgnored);
        }
        if resp.status().as_u16() != 206 {
            let code = resp.status().as_u16();
            if matches!(code, 429 | 503) {
                if let Some(h) = &self.opts.hosts {
                    h.reduce(&self.host); // back off: fewer connections to this server
                }
            }
            return Err(Error::Status(code));
        }
        // the reply must start where we asked, or the bytes would land at the wrong offset
        let first = resp
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("bytes "))
            .and_then(|v| v.split('-').next())
            .and_then(|v| v.parse::<u64>().ok());
        if first.is_some_and(|f| f != pos) {
            return Err(Error::BadRange);
        }
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            if self.opts.cancel.load(Ordering::SeqCst) {
                return Err(Error::Cancelled);
            }
            let chunk = chunk?;
            let p = seg.pos.load(Ordering::SeqCst);
            let e = seg.end.load(Ordering::SeqCst); // may shrink if stolen from
            if p >= e {
                return Ok(());
            }
            let n = (chunk.len() as u64).min(e - p) as usize;
            if let Some(l) = &self.opts.global_limiter {
                l.acquire(n as u64).await;
            }
            if let Some(l) = &self.local_limiter {
                l.acquire(n as u64).await;
            }
            write_at(&self.file, &chunk[..n], p)?;
            seg.pos.store(p + n as u64, Ordering::SeqCst);
            self.done_bytes.fetch_add(n as u64, Ordering::SeqCst);
        }
        // the body ended: did we get everything we asked for (or everything left after a steal)?
        if seg.pos.load(Ordering::SeqCst) < seg.end.load(Ordering::SeqCst) {
            return Err(Error::ShortRead);
        }
        Ok(())
    }

    async fn worker(&self) -> Result<()> {
        while let Some(seg) = self.next_segment() {
            let r = self.run_segment(&seg).await;
            if r.is_err() {
                // keep the unfinished segment in the snapshot for resume
                return r;
            }
            self.retire(&seg);
        }
        Ok(())
    }
}

fn save_state(path: &Path, s: &SavedState) -> Result<()> {
    let tmp = sidecar(path, ".tmp");
    std::fs::write(&tmp, serde_json::to_vec(s)?)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// Download `url` to `dest`. Uses `<dest>.ferry` (data) and `<dest>.ferry.json`
/// (segment state) while in progress; both are removed on success.
pub async fn download(url: &str, dest: &Path, opts: DownloadOptions) -> Result<PathBuf> {
    if crate::ftp::is_ftp(url) {
        return crate::ftp::download(url, dest, &opts).await;
    }
    if crate::ftp::is_ftps(url) {
        return Err(crate::ftp::unsupported_ftps());
    }
    let client = match &opts.client {
        Some(c) => c.clone(),
        None => opts.net.build_client()?,
    };
    let info = probe(&client, url, &opts.net).await?;
    let part = sidecar(dest, ".ferry");
    let state_path = sidecar(dest, ".ferry.json");

    match (info.size, info.accepts_ranges) {
        (Some(size), true) => {
            ranged(url, dest, &part, &state_path, size, &info, client, opts).await
        }
        _ => single(url, dest, &part, client, &opts).await,
    }
}

#[allow(clippy::too_many_arguments)]
async fn ranged(
    url: &str,
    dest: &Path,
    part: &Path,
    state_path: &Path,
    size: u64,
    info: &ProbeInfo,
    client: Client,
    opts: DownloadOptions,
) -> Result<PathBuf> {
    let saved: Option<SavedState> = std::fs::read(state_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(|_| part.exists());
    let segments = match saved {
        Some(s) => {
            // resume safety: the remote file must be unchanged
            if s.size != size || s.etag != info.etag || s.last_modified != info.last_modified {
                return Err(Error::Changed);
            }
            if crate::segment::valid(&s.segments, size) {
                s.segments
            } else {
                tracing::warn!("segment state is inconsistent; restarting download");
                let _ = std::fs::remove_file(part);
                plan(size, opts.connections)
            }
        }
        None => plan(size, opts.connections),
    };
    if !part.exists() {
        ensure_space(dest, size)?;
    }
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(part)?;
    file.set_len(size)?;

    let remaining: u64 = segments.iter().map(|s| s.end.saturating_sub(s.pos)).sum();
    let fallback_client = client.clone();
    let shared = Arc::new(Shared {
        file,
        url: url.to_owned(),
        client,
        pending: Mutex::new(segments.into_iter().filter(|s| s.pos < s.end).collect()),
        active: Mutex::new(vec![]),
        done_bytes: AtomicU64::new(size.saturating_sub(remaining)),
        host: host_of(url),
        local_limiter: opts.speed_limit.filter(|r| *r > 0).map(Limiter::new),
        opts: opts.clone(),
    });
    let persist = |sh: &Shared| {
        // data must be on disk before the state claiming it is
        sh.file.sync_data()?;
        save_state(
            state_path,
            &SavedState {
                url: sh.url.clone(),
                size,
                etag: info.etag.clone(),
                last_modified: info.last_modified.clone(),
                segments: sh.snapshot(),
            },
        )
    };
    persist(&shared)?;

    let n = opts.connections.clamp(1, 32) as usize;
    let workers = futures_util::future::try_join_all((0..n).map(|_| {
        let sh = shared.clone();
        async move { sh.worker().await }
    }));
    tokio::pin!(workers);

    let mut ticker = tokio::time::interval(Duration::from_millis(250));
    let (mut last_save, mut last_bytes, mut last_t) =
        (Instant::now(), shared.done_bytes.load(Ordering::SeqCst), Instant::now());
    let result = loop {
        tokio::select! {
            r = &mut workers => break r.map(|_| ()),
            _ = ticker.tick() => {
                let now = Instant::now();
                let bytes = shared.done_bytes.load(Ordering::SeqCst);
                if let Some(cb) = &opts.on_progress {
                    let dt = now.duration_since(last_t).as_secs_f64().max(0.001);
                    cb(Progress {
                        downloaded: bytes,
                        total: Some(size),
                        speed_bps: (bytes.saturating_sub(last_bytes) as f64 / dt) as u64,
                        segments: shared.snapshot(),
                    });
                }
                last_bytes = bytes;
                last_t = now;
                if now.duration_since(last_save) >= opts.save_interval {
                    persist(&shared)?;
                    last_save = now;
                }
            }
        }
    };
    // After an error the failed workers' segments are still in `active`, so the
    // snapshot is resumable. Other workers are dropped with the join future.
    drop(workers);
    if let Err(Error::RangeIgnored) = result {
        // HEAD promised ranges but GET ignored them: start over as one plain stream
        drop(shared);
        let _ = std::fs::remove_file(part);
        let _ = std::fs::remove_file(state_path);
        return single(url, dest, part, fallback_client, &opts).await;
    }
    if let Err(e) = result {
        persist(&shared)?;
        return Err(e);
    }
    if !shared.snapshot().is_empty() {
        persist(&shared)?;
        return Err(Error::ShortRead); // never report success with bytes missing
    }
    shared.file.sync_all()?;
    finish_file(part, dest, &opts)?;
    let _ = std::fs::remove_file(state_path);
    Ok(dest.to_owned())
}

async fn single(
    url: &str,
    dest: &Path,
    part: &Path,
    client: Client,
    opts: &DownloadOptions,
) -> Result<PathBuf> {
    let resp = opts.net.send(client.get(url)).await?;
    if !resp.status().is_success() {
        return Err(Error::Status(resp.status().as_u16()));
    }
    let total = resp.content_length();
    let file = File::create(part)?;
    let mut stream = resp.bytes_stream();
    let mut off = 0u64;
    let mut local: Option<Limiter> = None;
    while let Some(chunk) = stream.next().await {
        if opts.cancel.load(Ordering::SeqCst) {
            let _ = std::fs::remove_file(part); // no resume without range support
            return Err(Error::Cancelled);
        }
        let chunk = chunk?;
        if let Some(l) = &opts.global_limiter {
            l.acquire(chunk.len() as u64).await;
        }
        if let Some(r) = opts.speed_limit.filter(|r| *r > 0) {
            local.get_or_insert_with(|| Limiter::new(r)).acquire(chunk.len() as u64).await;
        }
        write_at(&file, &chunk, off)?;
        off += chunk.len() as u64;
        if let Some(cb) = &opts.on_progress {
            cb(Progress { downloaded: off, total, speed_bps: 0, segments: vec![] });
        }
    }
    file.sync_all()?;
    finish_file(part, dest, opts)?;
    Ok(dest.to_owned())
}

fn finish_file(part: &Path, dest: &Path, opts: &DownloadOptions) -> Result<()> {
    if let Some(c) = &opts.checksum {
        if let Err(e) = c.verify(part) {
            let _ = std::fs::remove_file(part);
            return Err(e);
        }
    }
    std::fs::rename(part, dest)?;
    Ok(())
}

/// Fail early if the destination volume cannot hold `need` more bytes.
pub fn ensure_space(dest: &Path, need: u64) -> Result<()> {
    let dir = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if let Ok(available) = fs4::available_space(dir) {
        if available < need {
            return Err(Error::DiskFull { need, available });
        }
    }
    Ok(())
}
