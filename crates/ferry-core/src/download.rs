use crate::checksum::Checksum;
use crate::hosts::{host_of, HostLimits, HostPermit, HostUser};
use crate::limiter::Limiter;
use crate::net::NetOptions;
use crate::probe::probe;
use crate::segment::{plan, steal, Segment, SegmentState};
use crate::{Error, Result};
use futures_util::StreamExt;
use reqwest::{header, Client, Response};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;

/// Bytes a connection buffers before handing them to a blocking write.
const WRITE_BUF: usize = 1 << 20;

#[derive(Debug, Clone)]
pub struct Progress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed_bps: u64,
    pub segments: Vec<SegmentState>,
    /// Open connections; 0 while waiting for a slot on a busy server.
    pub connections: u32,
}

#[derive(Clone)]
pub struct DownloadOptions {
    /// Connections per file (1..=32, default 8).
    pub connections: u32,
    /// Retries per segment before giving up (default 10).
    pub max_retries: u32,
    /// First backoff delay; doubles each retry (default 1s).
    pub backoff_base: Duration,
    /// Smallest remainder worth splitting for dynamic segmentation, and the smallest
    /// initial segment (files below this use one connection).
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
            min_split: 1 << 20,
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
    file: Arc<File>,
    url: String,
    client: Client,
    opts: DownloadOptions,
    pending: Mutex<Vec<SegmentState>>,
    active: Mutex<Vec<Arc<Segment>>>,
    /// Bytes received (including those still in write buffers); drives progress and speed.
    done_bytes: AtomicU64,
    host: String,
    local_limiter: Option<Limiter>,
    /// Set when one worker fails so the others wind down.
    stop: AtomicBool,
    /// The response that started the download (GET `bytes=0-`), handed to the first worker
    /// together with the connection slot it was opened under.
    first: Mutex<Option<(Arc<Segment>, Response, Slot)>>,
    /// Membership of the host's shared connection cap (None = no cap).
    user: Option<HostUser>,
    /// Connection slots this download holds, and how many of them are being given back.
    held: Arc<AtomicUsize>,
    yielding: AtomicUsize,
    state_path: PathBuf,
    size: u64,
    etag: Option<String>,
    last_modified: Option<String>,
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

/// Flush file data to the device. On Apple platforms std uses F_FULLFSYNC, which also
/// drains the drive's cache and stalls every writer for a long time; a plain fsync
/// gives the crash safety resume needs at a fraction of the cost.
fn sync_file(f: &File) -> std::io::Result<()> {
    #[cfg(target_vendor = "apple")]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: fsync on a valid, owned descriptor.
        if unsafe { libc::fsync(f.as_raw_fd()) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        f.sync_data()
    }
}

fn join_err(e: tokio::task::JoinError) -> Error {
    Error::Io(std::io::Error::other(e))
}

/// How a segment run ended without error.
#[derive(Debug, PartialEq, Eq)]
enum Flow {
    Done,
    /// Gave its connection back so another download on the same host gets its share.
    Yield,
}

/// A held connection slot. Counts toward this download's share until dropped.
struct Slot {
    _permit: Option<HostPermit>,
    held: Arc<AtomicUsize>,
}

impl Slot {
    fn new(permit: Option<HostPermit>, held: &Arc<AtomicUsize>) -> Self {
        held.fetch_add(1, Ordering::SeqCst);
        Self { _permit: permit, held: held.clone() }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.held.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Wait for a connection slot. Below its fair share of the host's cap a download queues
/// for one (and others over their share give one back); above it, it may still take a
/// slot nobody is waiting for, so a cap that doesn't divide evenly is used in full.
/// Without a cap every request gets a slot at once.
async fn take_slot(user: Option<&HostUser>, held: &Arc<AtomicUsize>, stop: impl Fn() -> bool) -> Result<Slot> {
    let Some(u) = user else {
        return Ok(Slot::new(None, held));
    };
    loop {
        if stop() {
            return Err(Error::Cancelled);
        }
        if held.load(Ordering::SeqCst) < u.share() {
            let acquire = u.acquire();
            tokio::pin!(acquire);
            loop {
                tokio::select! {
                    p = &mut acquire => return Ok(Slot::new(Some(p), held)),
                    _ = tokio::time::sleep(Duration::from_millis(50)) => {
                        if stop() {
                            return Err(Error::Cancelled);
                        }
                    }
                }
            }
        }
        if let Some(p) = u.try_acquire() {
            return Ok(Slot::new(Some(p), held));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Collects a contiguous run of bytes and writes it on the blocking pool, so the
/// async threads only ever touch the network.
struct Writer {
    file: Arc<File>,
    buf: Vec<u8>,
    /// File offset of `buf[0]`.
    off: u64,
}

impl Writer {
    fn new(file: Arc<File>, off: u64) -> Self {
        Self { file, buf: Vec::with_capacity(WRITE_BUF), off }
    }
    /// Append; returns the new flushed offset if this triggered a write.
    async fn push(&mut self, data: &[u8]) -> Result<Option<u64>> {
        self.buf.extend_from_slice(data);
        if self.buf.len() >= WRITE_BUF {
            return self.flush().await.map(Some);
        }
        Ok(None)
    }
    /// Write everything buffered; returns the offset up to which the file is written.
    async fn flush(&mut self) -> Result<u64> {
        if self.buf.is_empty() {
            return Ok(self.off);
        }
        let data = std::mem::take(&mut self.buf);
        let (file, off) = (self.file.clone(), self.off);
        let mut data = tokio::task::spawn_blocking(move || write_at(&file, &data, off).map(|_| data))
            .await
            .map_err(join_err)??;
        self.off += data.len() as u64;
        data.clear();
        self.buf = data; // keep the allocation
        Ok(self.off)
    }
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

    /// Hand a yielded segment's unfetched bytes back to the pending list.
    fn requeue(&self, seg: &Arc<Segment>) {
        let mut active = self.active.lock().unwrap();
        active.retain(|s| !Arc::ptr_eq(s, seg));
        seg.rewind();
        let st = seg.live();
        if st.pos < st.end {
            self.pending.lock().unwrap().push(st);
        }
    }

    /// Over our share of a contended host: give one connection back (claimed atomically
    /// so several workers don't all yield at once).
    fn should_yield(&self) -> bool {
        let Some(u) = &self.user else { return false };
        if !u.contended() {
            return false;
        }
        let (held, share) = (self.held.load(Ordering::SeqCst), u.share());
        #[allow(deprecated)] // `try_update` only exists on very new toolchains
        self.yielding
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |y| (held.saturating_sub(y) > share).then_some(y + 1))
            .is_ok()
    }

    /// Active connections (for "waiting for a connection" display).
    fn connections(&self) -> u32 {
        self.held.load(Ordering::SeqCst) as u32
    }

    /// Durable state: only bytes that reached the file count.
    fn snapshot(&self) -> Vec<SegmentState> {
        // same lock order as `next_segment` (active, then pending) so a segment moving
        // from pending to active is never seen twice
        let active = self.active.lock().unwrap();
        let mut v: Vec<_> = self.pending.lock().unwrap().clone();
        v.extend(active.iter().map(|s| s.snapshot()));
        v.retain(|s| s.pos < s.end);
        v
    }

    fn live(&self) -> Vec<SegmentState> {
        let active = self.active.lock().unwrap();
        let mut v: Vec<_> = self.pending.lock().unwrap().clone();
        v.extend(active.iter().map(|s| s.live()));
        v.retain(|s| s.pos < s.end);
        v
    }

    /// Snapshot first, then sync: every byte the snapshot claims was written before
    /// the sync started, so it is on disk before the state file says so.
    fn persist(&self) -> Result<()> {
        let segments = self.snapshot();
        sync_file(&self.file)?;
        save_state(
            &self.state_path,
            &SavedState {
                url: self.url.clone(),
                size: self.size,
                etag: self.etag.clone(),
                last_modified: self.last_modified.clone(),
                segments,
            },
        )
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst) || self.opts.cancel.load(Ordering::SeqCst)
    }

    /// Resolves when pause is requested; lets sleeps and waits be abandoned promptly.
    async fn cancelled(&self) {
        while !self.stopping() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn run_segment(&self, seg: &Arc<Segment>, mut first: Option<Response>) -> Result<Flow> {
        let mut attempt = 0u32;
        loop {
            let pos = seg.rewind(); // resume from what is actually on disk
            if pos >= seg.end() {
                return Ok(Flow::Done);
            }
            let attempted = tokio::select! {
                r = self.fetch(seg, pos, first.take()) => r,
                _ = self.cancelled() => Err(Error::Cancelled),
            };
            match attempted {
                Ok(flow) => return Ok(flow),
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(e @ (Error::Status(403) | Error::Status(410) | Error::RangeIgnored)) => return Err(e),
                Err(e) => {
                    if seg.snapshot().pos > pos {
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

    async fn fetch(&self, seg: &Arc<Segment>, pos: u64, first: Option<Response>) -> Result<Flow> {
        let resp = match first {
            Some(r) => r,
            None => {
                // ask for everything to the current end; a steal may shorten it later
                let end = seg.end();
                self.opts
                    .net
                    .send(self.client.get(&self.url).header(header::RANGE, format!("bytes={}-{}", pos, end - 1)))
                    .await?
            }
        };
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
        if range_start(&resp).is_some_and(|f| f != pos) {
            return Err(Error::BadRange);
        }
        let mut w = Writer::new(self.file.clone(), pos);
        let body = self.stream_body(seg, resp, &mut w).await;
        // whatever happened, keep the bytes we already have
        let flushed = w.flush().await;
        if let Ok(to) = flushed {
            seg.mark_flushed(to);
        }
        match (body, flushed) {
            (Ok(_), Err(e)) => Err(e),
            (r, _) => r,
        }
    }

    async fn stream_body(&self, seg: &Arc<Segment>, resp: Response, w: &mut Writer) -> Result<Flow> {
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            if self.stopping() {
                return Err(Error::Cancelled);
            }
            if self.should_yield() {
                return Ok(Flow::Yield); // `fetch` flushes what we have
            }
            let chunk = chunk?;
            if let Some(l) = &self.opts.global_limiter {
                l.acquire(chunk.len() as u64).await;
            }
            if let Some(l) = &self.local_limiter {
                l.acquire(chunk.len() as u64).await;
            }
            // claim under the segment lock: a concurrent steal can only take bytes after these
            let Some((_, n)) = seg.claim(chunk.len() as u64) else {
                return Ok(Flow::Done); // everything left was stolen
            };
            let n = n as usize;
            self.done_bytes.fetch_add(n as u64, Ordering::Relaxed);
            if let Some(to) = w.push(&chunk[..n]).await? {
                seg.mark_flushed(to);
            }
            if n < chunk.len() {
                return Ok(Flow::Done); // reached the (possibly shortened) end
            }
        }
        // the body ended: did we get everything we asked for (or everything left after a steal)?
        if seg.pos() < seg.end() {
            return Err(Error::ShortRead);
        }
        Ok(Flow::Done)
    }

    async fn worker(self: Arc<Self>) -> Result<()> {
        let first = self.first.lock().unwrap().take();
        if let Some((seg, resp, slot)) = first {
            let flow = self.run_segment(&seg, Some(resp)).await?; // on error the segment stays for resume
            self.finish_run(&seg, flow, slot);
        }
        loop {
            let slot = take_slot(self.user.as_ref(), &self.held, || self.stopping()).await?;
            let Some(seg) = self.next_segment() else { break };
            let flow = self.run_segment(&seg, None).await?;
            self.finish_run(&seg, flow, slot);
        }
        Ok(())
    }

    fn finish_run(&self, seg: &Arc<Segment>, flow: Flow, slot: Slot) {
        match flow {
            Flow::Done => self.retire(seg),
            Flow::Yield => {
                self.requeue(seg);
                drop(slot);
                self.yielding.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }
}

fn range_start(resp: &Response) -> Option<u64> {
    resp.headers()
        .get(header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes "))
        .and_then(|v| v.split('-').next())
        .and_then(|v| v.parse::<u64>().ok())
}

fn range_total(resp: &Response) -> Option<u64> {
    resp.headers()
        .get(header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit('/').next())
        .and_then(|v| v.parse::<u64>().ok())
}

fn hdr(resp: &Response, name: header::HeaderName) -> Option<String> {
    resp.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned)
}

fn save_state(path: &Path, s: &SavedState) -> Result<()> {
    let tmp = sidecar(path, ".tmp");
    std::fs::write(&tmp, serde_json::to_vec(s)?)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// Download `url` to `dest`. Uses `<dest>.ferry` (data) and `<dest>.ferry.json`
/// (segment state) while in progress; both are removed on success.
///
/// A fresh download starts with one `GET Range: bytes=0-` instead of a HEAD probe:
/// its headers say whether ranges work and how big the file is, and its body becomes
/// the first segment, so the first byte arrives one round trip sooner.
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
    let part = sidecar(dest, ".ferry");
    let state_path = sidecar(dest, ".ferry.json");
    let saved: Option<SavedState> = std::fs::read(&state_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(|_| part.exists());

    if let Some(saved) = saved {
        let info = probe(&client, url, &opts.net).await?;
        return match (info.size, info.accepts_ranges) {
            (Some(size), true) => {
                // resume safety: the remote file must be unchanged
                if saved.size != size || saved.etag != info.etag || saved.last_modified != info.last_modified {
                    return Err(Error::Changed);
                }
                let segs = if crate::segment::valid(&saved.segments, size) {
                    saved.segments
                } else {
                    tracing::warn!("segment state is inconsistent; restarting download");
                    let _ = std::fs::remove_file(&part);
                    plan(size, initial_pieces(size, &opts))
                };
                let meta = Meta { size, etag: info.etag, last_modified: info.last_modified };
                let conn = Conn { user: register(&opts, url), held: Default::default(), first: None };
                ranged(url, dest, &part, &state_path, meta, segs, conn, client, opts).await
            }
            _ => single(url, dest, &part, client, &opts, None).await,
        };
    }

    // the opening request already counts against the host's connection cap
    let user = register(&opts, url);
    let held: Arc<AtomicUsize> = Default::default();
    let slot = take_slot(user.as_ref(), &held, || opts.cancel.load(Ordering::SeqCst)).await?;
    let resp = open(&client, url, &opts).await?;
    match resp.status().as_u16() {
        206 if range_start(&resp) == Some(0) && range_total(&resp).is_some() => {
            let size = range_total(&resp).unwrap_or(0);
            let meta = Meta {
                size,
                etag: hdr(&resp, header::ETAG),
                last_modified: hdr(&resp, header::LAST_MODIFIED),
            };
            let segs = plan(size, initial_pieces(size, &opts));
            let conn = Conn { user, held, first: Some((resp, slot)) };
            ranged(url, dest, &part, &state_path, meta, segs, conn, client, opts).await
        }
        // no range support (or an odd 206): this one stream is the whole file
        200 | 206 => single(url, dest, &part, client, &opts, Some(resp)).await,
        // 416 on an empty file, or a server that rejects ranges outright
        416 => single(url, dest, &part, client, &opts, None).await,
        code => Err(Error::Status(code)),
    }
}

/// The opening `GET bytes=0-`, retried with backoff on network errors, 5xx and 429
/// (an expired link's 403/410 and other 4xx answers are returned at once).
async fn open(client: &Client, url: &str, opts: &DownloadOptions) -> Result<Response> {
    let mut attempt = 0u32;
    loop {
        if opts.cancel.load(Ordering::SeqCst) {
            return Err(Error::Cancelled);
        }
        let r = opts.net.send(client.get(url).header(header::RANGE, "bytes=0-")).await;
        let retry = match &r {
            Ok(resp) => {
                let c = resp.status().as_u16();
                if matches!(c, 429 | 503) {
                    if let Some(h) = &opts.hosts {
                        h.reduce(&host_of(url));
                    }
                }
                c >= 500 || c == 429
            }
            Err(_) => true,
        };
        if !retry || attempt >= opts.max_retries {
            return match r {
                Ok(resp) if retry => Err(if attempt > 0 { Error::RetriesExhausted(attempt) } else { Error::Status(resp.status().as_u16()) }),
                Ok(resp) => Ok(resp),
                Err(e) if attempt > 0 => {
                    tracing::debug!("opening request failed: {e}");
                    Err(Error::RetriesExhausted(attempt))
                }
                Err(e) => Err(e.into()),
            };
        }
        let delay = (opts.backoff_base * 2u32.saturating_pow(attempt.min(10))).min(Duration::from_secs(60));
        let t = Instant::now();
        while t.elapsed() < delay {
            if opts.cancel.load(Ordering::SeqCst) {
                return Err(Error::Cancelled);
            }
            tokio::time::sleep((delay - t.elapsed()).min(Duration::from_millis(50))).await;
        }
        attempt += 1;
    }
}

/// Connections to open up front: one per `min_split` bytes, up to `connections`.
/// Small files then cost one request instead of several half-empty ones.
fn initial_pieces(size: u64, opts: &DownloadOptions) -> u32 {
    let n = opts.connections.clamp(1, 32) as u64;
    (size / opts.min_split.max(1)).clamp(1, n) as u32
}

/// The host-cap membership a download runs under, and its opening response if any.
struct Conn {
    user: Option<HostUser>,
    held: Arc<AtomicUsize>,
    first: Option<(Response, Slot)>,
}

fn register(opts: &DownloadOptions, url: &str) -> Option<HostUser> {
    opts.hosts.as_ref().map(|h| h.register(&host_of(url)))
}

struct Meta {
    size: u64,
    etag: Option<String>,
    last_modified: Option<String>,
}

#[allow(clippy::too_many_arguments)]
async fn ranged(
    url: &str,
    dest: &Path,
    part: &Path,
    state_path: &Path,
    meta: Meta,
    segments: Vec<SegmentState>,
    conn: Conn,
    client: Client,
    opts: DownloadOptions,
) -> Result<PathBuf> {
    let size = meta.size;
    if !part.exists() {
        ensure_space(dest, size)?;
    }
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(part)?;
    file.set_len(size)?;

    let remaining: u64 = segments.iter().map(|s| s.end.saturating_sub(s.pos)).sum();
    let mut pending: Vec<SegmentState> = segments.into_iter().filter(|s| s.pos < s.end).collect();
    // the opening response covers the segment that starts at 0
    let mut active = vec![];
    let first = match conn.first {
        Some((resp, slot)) => match pending.iter().position(|s| s.start == 0 && s.pos == 0) {
            Some(i) => {
                let seg = Segment::new(pending.remove(i));
                active.push(seg.clone());
                Some((seg, resp, slot))
            }
            None => None,
        },
        None => None,
    };
    pending.reverse(); // workers pop from the back: take segments front to back
    let fallback_client = client.clone();
    let shared = Arc::new(Shared {
        file: Arc::new(file),
        url: url.to_owned(),
        client,
        pending: Mutex::new(pending),
        active: Mutex::new(active),
        done_bytes: AtomicU64::new(size.saturating_sub(remaining)),
        host: host_of(url),
        local_limiter: opts.speed_limit.filter(|r| *r > 0).map(Limiter::new),
        opts: opts.clone(),
        stop: AtomicBool::new(false),
        first: Mutex::new(first),
        user: conn.user,
        held: conn.held,
        yielding: AtomicUsize::new(0),
        state_path: state_path.to_owned(),
        size,
        etag: meta.etag,
        last_modified: meta.last_modified,
    });
    let persist = |sh: &Arc<Shared>| {
        let sh = sh.clone();
        tokio::task::spawn_blocking(move || sh.persist())
    };
    persist(&shared).await.map_err(join_err)??;

    // every connection is its own task, so they run in parallel across threads
    let mut workers = JoinSet::new();
    for _ in 0..opts.connections.clamp(1, 32) {
        workers.spawn(shared.clone().worker());
    }

    let mut ticker = tokio::time::interval(Duration::from_millis(250));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let (mut last_save, mut last_bytes, mut last_t) =
        (Instant::now(), shared.done_bytes.load(Ordering::Relaxed), Instant::now());
    let mut result: Result<()> = Ok(());
    loop {
        tokio::select! {
            j = workers.join_next() => match j {
                None => break,
                Some(Ok(Ok(()))) => {}
                Some(r) => {
                    // keep the first real failure; the rest are workers winding down
                    if result.is_ok() {
                        result = r.map_err(join_err).and_then(|x| x);
                        shared.stop.store(true, Ordering::SeqCst);
                    }
                }
            },
            _ = ticker.tick() => {
                let now = Instant::now();
                let bytes = shared.done_bytes.load(Ordering::Relaxed);
                if let Some(cb) = &opts.on_progress {
                    let dt = now.duration_since(last_t).as_secs_f64().max(0.001);
                    cb(Progress {
                        downloaded: bytes,
                        total: Some(size),
                        speed_bps: (bytes.saturating_sub(last_bytes) as f64 / dt) as u64,
                        segments: shared.live(),
                        connections: shared.connections(),
                    });
                }
                last_bytes = bytes;
                last_t = now;
                if now.duration_since(last_save) >= opts.save_interval {
                    persist(&shared).await.map_err(join_err)??;
                    last_save = now;
                }
            }
        }
    }
    // all workers have returned here, so nothing is still writing to the file
    if let Err(Error::RangeIgnored) = result {
        // the server promised ranges but then ignored them: start over as one plain stream
        drop(shared);
        let _ = std::fs::remove_file(part);
        let _ = std::fs::remove_file(state_path);
        return single(url, dest, part, fallback_client, &opts, None).await;
    }
    if let Err(e) = result {
        persist(&shared).await.map_err(join_err)??;
        return Err(e);
    }
    if !shared.snapshot().is_empty() {
        persist(&shared).await.map_err(join_err)??;
        return Err(Error::ShortRead); // never report success with bytes missing
    }
    let file = shared.file.clone();
    tokio::task::spawn_blocking(move || sync_file(&file)).await.map_err(join_err)??;
    finish(part, dest, &opts).await?;
    let _ = std::fs::remove_file(state_path);
    Ok(dest.to_owned())
}

/// One plain stream: the server can't do ranges (or wouldn't say how big the file is).
async fn single(
    url: &str,
    dest: &Path,
    part: &Path,
    client: Client,
    opts: &DownloadOptions,
    resp: Option<Response>,
) -> Result<PathBuf> {
    let resp = match resp {
        Some(r) => r,
        None => opts.net.send(client.get(url)).await?,
    };
    if !resp.status().is_success() {
        return Err(Error::Status(resp.status().as_u16()));
    }
    let total = resp.content_length();
    let file = Arc::new(File::create(part)?);
    let mut w = Writer::new(file.clone(), 0);
    let mut stream = resp.bytes_stream();
    let mut off = 0u64;
    let mut local: Option<Limiter> = None;
    let (mut last_cb, mut last_bytes) = (Instant::now(), 0u64);
    while let Some(chunk) = stream.next().await {
        if opts.cancel.load(Ordering::SeqCst) {
            drop(w);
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
        w.push(&chunk).await?;
        off += chunk.len() as u64;
        if let Some(cb) = &opts.on_progress {
            let el = last_cb.elapsed();
            if el >= Duration::from_millis(250) {
                let speed = ((off - last_bytes) as f64 / el.as_secs_f64()) as u64;
                cb(Progress { downloaded: off, total, speed_bps: speed, segments: vec![], connections: 1 });
                (last_cb, last_bytes) = (Instant::now(), off);
            }
        }
    }
    w.flush().await?;
    if let Some(cb) = &opts.on_progress {
        cb(Progress { downloaded: off, total, speed_bps: 0, segments: vec![], connections: 1 });
    }
    if total.is_some_and(|t| t != off) {
        let _ = std::fs::remove_file(part);
        return Err(Error::ShortRead);
    }
    tokio::task::spawn_blocking(move || sync_file(&file)).await.map_err(join_err)??;
    finish(part, dest, opts).await?;
    Ok(dest.to_owned())
}

/// Verify (hashing a big file is slow: keep it off the async threads) and rename.
async fn finish(part: &Path, dest: &Path, opts: &DownloadOptions) -> Result<()> {
    let (part, dest, sum) = (part.to_owned(), dest.to_owned(), opts.checksum.clone());
    tokio::task::spawn_blocking(move || finish_file(&part, &dest, sum.as_ref())).await.map_err(join_err)?
}

fn finish_file(part: &Path, dest: &Path, checksum: Option<&Checksum>) -> Result<()> {
    if let Some(c) = checksum {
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
