//! Download manager: owns the store, the queues and the running tasks.
//! The app, the CLI daemon and tests all drive downloads through this type.
use crate::category::classify;
use crate::checksum::Checksum;
use crate::download::{download, DownloadOptions, Progress};
use crate::external::{AddExternal, ExternalJob, ExternalProgress, ExternalRunner};
use crate::hosts::HostLimits;
use crate::limiter::Limiter;
use crate::net::NetOptions;
use crate::probe::probe;
use crate::scheduler::{AfterFinish, Clock, NoActions, PostActions, Schedule, SystemClock};
use crate::settings::Settings;
use crate::store::{DownloadRow, RunOpts, SavedHeaders, Status, Store};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Added { id: i64 },
    Status { id: i64, status: Status, error: Option<String> },
    Progress {
        id: i64,
        downloaded: u64,
        total: Option<u64>,
        speed_bps: u64,
        /// Open connections; 0 = waiting for a free slot on a busy server.
        #[serde(default)]
        connections: u32,
    },
    Removed { id: i64 },
    /// A queue has nothing left to run; the app layer performs `after_finish`.
    QueueFinished { queue_id: i64, after_finish: String },
}

#[derive(Debug, Clone, Default)]
pub struct AddRequest {
    pub url: String,
    pub referrer: Option<String>,
    pub file_name: Option<String>,
    pub dir: Option<PathBuf>,
    pub queue_id: Option<i64>,
    pub connections: Option<u32>,
    pub speed_limit: Option<u64>,
    pub checksum: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    pub headers: Vec<(String, String)>,
    pub basic_auth: Option<(String, String)>,
    /// Queue it to run now (otherwise it is added paused).
    pub start: bool,
}

/// Result of adding many URLs at once: ids in order, plus the URLs that could not be added.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BatchOutcome {
    pub ids: Vec<i64>,
    pub failed: Vec<(String, String)>,
}

struct Inner {
    store: Store,
    settings: RwLock<Settings>,
    hosts: Arc<HostLimits>,
    limiter: Arc<Limiter>,
    running: Mutex<HashMap<i64, Arc<AtomicBool>>>,
    live: Mutex<HashMap<i64, (u64, Option<u64>, u64)>>,
    add_lock: tokio::sync::Mutex<()>,
    runners: RwLock<HashMap<String, Arc<dyn ExternalRunner>>>,
    clock: RwLock<Arc<dyn Clock>>,
    actions: RwLock<Arc<dyn PostActions>>,
    /// Downloads the scheduler stopped at a queue's stop time: they go back to `Queued`, not `Paused`.
    sched_stopped: Mutex<HashSet<i64>>,
    sched: tokio::sync::Mutex<()>,
    events: broadcast::Sender<Event>,
    backoff_base: Duration,
}

#[derive(Clone)]
pub struct Manager(Arc<Inner>);

fn sanitize(name: &str) -> String {
    let n: String = name.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '\0') { '_' } else { c }).collect();
    let n = n.trim().trim_start_matches('.').to_owned();
    if n.is_empty() { "download".into() } else { n }
}

/// First free `name`, `name (1)`, ... in `dir`: free on disk *and* not claimed by another
/// download (a paused or queued one has no file yet but still owns its path).
async fn unique_path(store: &Store, dir: &Path, name: &str) -> Result<PathBuf> {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) => (s.to_owned(), format!(".{e}")),
        None => (name.to_owned(), String::new()),
    };
    for i in 0u32.. {
        let file = if i == 0 { name.to_owned() } else { format!("{stem} ({i}){ext}") };
        let p = dir.join(&file);
        let on_disk = p.exists() || dir.join(format!("{file}.ferry")).exists();
        if !on_disk && !store.path_taken(&p.to_string_lossy()).await? {
            return Ok(p);
        }
    }
    unreachable!()
}

/// `<url>.sha256` next to the file, if the server has one we can read.
/// Best effort: any failure just means "no checksum".
async fn sibling_checksum(client: &reqwest::Client, net: &NetOptions, url: &str, file_name: &str) -> Option<String> {
    let mut u = url::Url::parse(url).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    u.set_path(&format!("{}.sha256", u.path()));
    u.set_query(None);
    u.set_fragment(None);
    let resp = tokio::time::timeout(Duration::from_secs(5), net.send(client.get(u))).await.ok()?.ok()?;
    if !resp.status().is_success() || resp.content_length().is_some_and(|n| n > 64 * 1024) {
        return None;
    }
    let bytes = tokio::time::timeout(Duration::from_secs(5), resp.bytes()).await.ok()?.ok()?;
    if bytes.len() > 64 * 1024 {
        return None;
    }
    let c = Checksum::from_sidecar_text(&String::from_utf8_lossy(&bytes), file_name)?;
    Some(format!("sha256:{}", c.hex))
}

impl Manager {
    /// Open (or create) the app-data directory: `ferry.db` and `settings.toml`.
    /// Downloads interrupted by a crash or reboot are re-queued and resumed.
    pub async fn open(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir)?;
        let settings = Settings::load(&data_dir.join("settings.toml"))?;
        let store = Store::open(&data_dir.join("ferry.db")).await?;
        Self::with_store(store, settings).await
    }

    pub async fn with_store(store: Store, settings: Settings) -> Result<Self> {
        store.seed(&settings.download_dir, settings.max_parallel).await?;
        for d in store.list().await? {
            if d.status == Status::Downloading {
                store.set_status(d.id, Status::Queued, None).await?;
            }
        }
        let (tx, _) = broadcast::channel(1024);
        let m = Manager(Arc::new(Inner {
            hosts: Arc::new(HostLimits::new(settings.per_host_cap)),
            limiter: Arc::new(Limiter::new(settings.speed_limit)),
            store,
            settings: RwLock::new(settings),
            running: Default::default(),
            live: Default::default(),
            add_lock: tokio::sync::Mutex::new(()),
            runners: Default::default(),
            clock: RwLock::new(Arc::new(SystemClock)),
            actions: RwLock::new(Arc::new(NoActions)),
            sched_stopped: Default::default(),
            sched: tokio::sync::Mutex::new(()),
            events: tx,
            backoff_base: Duration::from_secs(1),
        }));
        m.kick().await?;
        Ok(m)
    }

    pub fn store(&self) -> &Store {
        &self.0.store
    }
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.0.events.subscribe()
    }
    pub fn settings(&self) -> Settings {
        self.0.settings.read().unwrap().clone()
    }
    /// Global speed limit in bytes/sec (0 = unlimited), effective immediately.
    pub fn set_speed_limit(&self, bps: u64) {
        self.0.settings.write().unwrap().speed_limit = bps;
        self.0.limiter.set_rate(bps);
    }
    /// Replace the clock queue schedules are checked against (tests inject a fake).
    pub fn set_clock(&self, c: Arc<dyn Clock>) {
        *self.0.clock.write().unwrap() = c;
    }
    /// Install the handler for after-finish actions (exit, sleep, shutdown, command).
    pub fn set_post_actions(&self, a: Arc<dyn PostActions>) {
        *self.0.actions.write().unwrap() = a;
    }

    /// May this queue run right now? A missing or unparsable schedule never blocks it.
    fn queue_open(&self, q: &crate::store::Queue) -> bool {
        let Some(json) = &q.schedule else { return true };
        match Schedule::parse(json) {
            Ok(s) => s.is_active(self.0.clock.read().unwrap().now()),
            Err(e) => {
                tracing::warn!(queue = q.id, "ignoring invalid schedule: {e}");
                true
            }
        }
    }

    /// Enforce queue schedules: stop running downloads of queues whose window has closed
    /// (they wait as `Queued`) and start the ones whose window has opened. Call it about
    /// every 30 seconds; `spawn_scheduler` does that.
    pub async fn schedule_tick(&self) -> Result<()> {
        for q in self.0.store.queues().await? {
            if self.queue_open(&q) {
                continue;
            }
            for d in self.0.store.list().await?.into_iter().filter(|d| d.queue_id == q.id) {
                let flag = self.0.running.lock().unwrap().get(&d.id).cloned();
                if let Some(f) = flag {
                    self.0.sched_stopped.lock().unwrap().insert(d.id);
                    f.store(true, Ordering::SeqCst);
                }
            }
        }
        self.kick().await
    }

    pub fn spawn_scheduler(&self, every: Duration) -> tokio::task::JoinHandle<()> {
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                if let Err(e) = this.schedule_tick().await {
                    tracing::warn!("scheduler tick failed: {e}");
                }
            }
        })
    }

    fn emit(&self, e: Event) {
        let _ = self.0.events.send(e);
    }

    pub async fn add(&self, req: AddRequest) -> Result<i64> {
        let settings = self.settings();
        let net = NetOptions {
            headers: req.headers.clone(),
            referrer: req.referrer.clone(),
            user_agent: req.user_agent.clone().or(settings.user_agent.clone()),
            cookies: req.cookies.clone(),
            basic_auth: req.basic_auth.clone(),
            proxy: settings.proxy.clone(),
            ..Default::default()
        };
        if let Some(c) = &req.checksum {
            Checksum::parse(c)?; // reject a malformed checksum now, not after the download
        }
        let client = net.build_client()?;
        let info = tokio::time::timeout(Duration::from_secs(60), probe(&client, &req.url, &net))
            .await
            .map_err(|_| Error::Timeout("probing the address"))??;
        let file_name = sanitize(&req.file_name.clone().unwrap_or(info.file_name.clone()));
        let mut req = req;
        if req.checksum.is_none() && settings.auto_checksum {
            req.checksum = sibling_checksum(&client, &net, &req.url, &info.file_name).await;
        }
        let cats = self.0.store.categories().await?;
        let cat = classify(&cats, &file_name);
        let dir = req
            .dir
            .clone()
            .or_else(|| cat.map(|c| PathBuf::from(&c.folder)))
            .unwrap_or(settings.download_dir.clone());
        std::fs::create_dir_all(&dir)?;
        let _serialize = self.0.add_lock.lock().await; // name choice and row insert must be atomic
        let path = unique_path(&self.0.store, &dir, &file_name).await?;
        let final_name = path.file_name().unwrap().to_string_lossy().into_owned();
        let queue_id = req.queue_id.unwrap_or(1);
        let id = self
            .0
            .store
            .add_download(
                &req.url,
                req.referrer.as_deref(),
                &final_name,
                &path.to_string_lossy(),
                info.size,
                cat.map(|c| c.id),
                queue_id,
                info.etag.as_deref(),
                info.last_modified.as_deref(),
            )
            .await?;
        self.0
            .store
            .set_headers(id, &SavedHeaders { cookies: req.cookies, user_agent: net.user_agent, extra: req.headers })
            .await?;
        self.0
            .store
            .set_run_opts(id, &RunOpts { connections: req.connections, speed_limit: req.speed_limit, checksum: req.checksum })
            .await?;
        drop(_serialize);
        self.emit(Event::Added { id });
        if req.start {
            self.resume(id).await?;
        }
        Ok(id)
    }

    /// Register the runner for an external download kind (e.g. `youtube`).
    pub fn register_runner(&self, kind: &str, r: Arc<dyn ExternalRunner>) {
        self.0.runners.write().unwrap().insert(kind.to_owned(), r);
    }

    /// Add a download that an external runner performs (no probe, no segments).
    pub async fn add_external(&self, req: AddExternal) -> Result<i64> {
        let settings = self.settings();
        let file_name = sanitize(&req.file_name);
        let cats = self.0.store.categories().await?;
        let cat = classify(&cats, &file_name);
        let dir = req.dir.clone().or_else(|| cat.map(|c| PathBuf::from(&c.folder))).unwrap_or(settings.download_dir.clone());
        std::fs::create_dir_all(&dir)?;
        let _serialize = self.0.add_lock.lock().await;
        let path = unique_path(&self.0.store, &dir, &file_name).await?;
        let final_name = path.file_name().unwrap().to_string_lossy().into_owned();
        let id = self
            .0
            .store
            .add_download(&req.url, None, &final_name, &path.to_string_lossy(), None, cat.map(|c| c.id), req.queue_id.unwrap_or(1), None, None)
            .await?;
        self.0.store.set_kind(id, &req.kind, req.opts.as_deref()).await?;
        drop(_serialize);
        self.emit(Event::Added { id });
        if req.start {
            self.resume(id).await?;
        }
        Ok(id)
    }

    async fn run_external(&self, id: i64, kind: &str, opts: Option<String>, cancel: Arc<AtomicBool>) -> Result<()> {
        let runner = self.0.runners.read().unwrap().get(kind).cloned();
        let runner = runner.ok_or_else(|| Error::External(format!("no downloader registered for {kind:?} downloads")))?;
        let d = self.0.store.get(id).await?;
        let dir = Path::new(&d.save_path).parent().map(Path::to_path_buf).unwrap_or_default();
        let me = self.clone();
        let progress = Arc::new(move |p: ExternalProgress| {
            me.0.live.lock().unwrap().insert(id, (p.downloaded, p.total, p.speed_bps));
            me.emit(Event::Progress {
                id,
                downloaded: p.downloaded,
                total: p.total,
                speed_bps: p.speed_bps,
                connections: 1, // external tools (yt-dlp, ffmpeg) manage their own
            });
        });
        let file = runner.run(ExternalJob { id, url: d.url.clone(), dir, opts, cancel, progress }).await?;
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(d.file_name);
        self.0.store.set_file(id, &name, &file.to_string_lossy()).await?;
        let size = std::fs::metadata(&file).map(|m| m.len()).ok();
        self.0.store.set_progress(id, size.unwrap_or(0), size).await?;
        self.0.live.lock().unwrap().remove(&id);
        Ok(())
    }

    /// Crawl a start page and list the files it links to (a preview: nothing is added).
    /// Add the ones you want with `add_many`.
    pub async fn grab(&self, start: &str, mut opts: crate::grabber::GrabOptions) -> Result<crate::grabber::GrabResult> {
        let s = self.settings();
        opts.net.proxy = opts.net.proxy.or(s.proxy);
        opts.net.user_agent = opts.net.user_agent.or(s.user_agent);
        crate::grabber::grab(start, &opts).await
    }

    /// Add each URL using `template` for everything except the URL and file name.
    pub async fn add_many(&self, urls: Vec<String>, template: AddRequest) -> BatchOutcome {
        let mut out = BatchOutcome::default();
        for url in urls {
            match self.add(AddRequest { url: url.clone(), file_name: None, ..template.clone() }).await {
                Ok(id) => out.ids.push(id),
                Err(e) => out.failed.push((url, e.to_string())),
            }
        }
        out
    }

    /// Expand a `file[001-100].zip` style pattern and add every URL.
    pub async fn add_pattern(&self, pattern: &str, template: AddRequest) -> Result<BatchOutcome> {
        Ok(self.add_many(crate::batch::expand(pattern)?, template).await)
    }

    /// Add every URL of a text list (one per line, `#` comments).
    pub async fn import_list(&self, text: &str, template: AddRequest) -> Result<BatchOutcome> {
        Ok(self.add_many(crate::batch::parse_list(text), template).await)
    }

    /// All download URLs as an importable text list, oldest first.
    pub async fn export_list(&self) -> Result<String> {
        let urls: Vec<String> = self.0.store.list().await?.into_iter().map(|d| d.url).collect();
        Ok(crate::batch::format_list(&urls))
    }

    /// Queue a paused or failed download. It starts when its queue has a free slot.
    pub async fn resume(&self, id: i64) -> Result<()> {
        let d = self.0.store.get(id).await?;
        if d.status == Status::Completed || self.0.running.lock().unwrap().contains_key(&id) {
            return Ok(());
        }
        self.set_status(id, Status::Queued, None).await?;
        self.kick().await
    }

    pub async fn pause(&self, id: i64) -> Result<()> {
        let flag = self.0.running.lock().unwrap().get(&id).cloned();
        match flag {
            Some(f) => {
                self.0.sched_stopped.lock().unwrap().remove(&id); // the user's pause wins over the scheduler's
                f.store(true, Ordering::SeqCst) // the task records Paused
            }
            None => {
                let d = self.0.store.get(id).await?;
                if d.status == Status::Queued {
                    self.set_status(id, Status::Paused, None).await?;
                }
            }
        }
        Ok(())
    }

    pub async fn pause_all(&self) -> Result<()> {
        for d in self.0.store.list().await? {
            if matches!(d.status, Status::Queued | Status::Downloading) {
                self.pause(d.id).await?;
            }
        }
        Ok(())
    }

    /// Replace an expired link; segments continue if the file is unchanged.
    pub async fn refresh_url(&self, id: i64, url: &str) -> Result<()> {
        self.0.store.set_url(id, url).await?;
        self.resume(id).await
    }

    pub async fn remove(&self, id: i64, delete_files: bool) -> Result<()> {
        let d = self.0.store.get(id).await?;
        let flag = self.0.running.lock().unwrap().get(&id).cloned();
        if let Some(f) = flag {
            f.store(true, Ordering::SeqCst);
            // cancel is honoured promptly now; refuse to delete files out from under a live task
            let mut gone = false;
            for _ in 0..500 {
                if !self.0.running.lock().unwrap().contains_key(&id) {
                    gone = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            if !gone {
                return Err(Error::Timeout("stopping the download"));
            }
        }
        let p = PathBuf::from(&d.save_path);
        let sib = |ext: &str| PathBuf::from(format!("{}{ext}", d.save_path));
        let _ = std::fs::remove_file(sib(".ferry"));
        let _ = std::fs::remove_file(sib(".ferry.json"));
        if delete_files {
            let _ = std::fs::remove_file(p);
        }
        self.0.store.delete(id).await?;
        self.emit(Event::Removed { id });
        Ok(())
    }

    /// All downloads, with live progress overlaid on running ones.
    pub async fn list(&self) -> Result<Vec<DownloadRow>> {
        let mut rows = self.0.store.list().await?;
        let live = self.0.live.lock().unwrap();
        for r in rows.iter_mut() {
            if r.status == Status::Downloading {
                if let Some((done, total, _)) = live.get(&r.id) {
                    r.downloaded = *done;
                    r.size = total.or(r.size);
                }
            }
        }
        Ok(rows)
    }

    async fn set_status(&self, id: i64, status: Status, error: Option<String>) -> Result<()> {
        tracing::info!(id, status = status.as_str(), error = error.as_deref().unwrap_or(""), "download status");
        self.0.store.set_status(id, status, error.as_deref()).await?;
        self.emit(Event::Status { id, status, error });
        Ok(())
    }

    /// Start queued downloads up to each queue's `max_parallel`.
    fn kick(&self) -> futures_util::future::BoxFuture<'_, Result<()>> {
        // boxed: kick -> run -> kick is recursive, and the explicit `Send` breaks the cycle
        Box::pin(self.kick_inner())
    }

    async fn kick_inner(&self) -> Result<()> {
        let _guard = self.0.sched.lock().await;
        for q in self.0.store.queues().await? {
            if !self.queue_open(&q) {
                continue;
            }
            let rows: Vec<_> = self.0.store.list().await?.into_iter().filter(|d| d.queue_id == q.id).collect();
            let mut running = rows.iter().filter(|d| d.status == Status::Downloading).count() as u32;
            for d in rows.iter().filter(|d| d.status == Status::Queued) {
                if running >= q.max_parallel {
                    break;
                }
                running += 1;
                self.set_status(d.id, Status::Downloading, None).await?;
                let flag = Arc::new(AtomicBool::new(false));
                self.0.running.lock().unwrap().insert(d.id, flag.clone());
                let this = self.clone();
                let id = d.id;
                tokio::spawn(async move { this.run(id, flag).await });
            }
        }
        Ok(())
    }

    async fn run(self, id: i64, cancel: Arc<AtomicBool>) {
        let result = self.run_inner(id, cancel).await;
        let (status, err) = match &result {
            Ok(()) => (Status::Completed, None),
            Err(Error::Cancelled) if self.0.sched_stopped.lock().unwrap().remove(&id) => (Status::Queued, None),
            Err(Error::Cancelled) => (Status::Paused, None),
            Err(e) => (Status::Failed, Some(e.to_string())),
        };
        let last = self.0.live.lock().unwrap().remove(&id);
        if let Some((done, total, _)) = last {
            let _ = self.0.store.set_progress(id, done, total).await;
        }
        if status == Status::Completed {
            if let Ok(d) = self.0.store.get(id).await {
                let _ = self.0.store.set_progress(id, d.size.unwrap_or(d.downloaded), d.size).await;
            }
        }
        let _ = self.set_status(id, status, err).await;
        self.0.running.lock().unwrap().remove(&id);
        if matches!(status, Status::Completed | Status::Failed) {
            self.maybe_queue_finished(id).await;
        }
        let _ = self.kick().await;
    }

    async fn maybe_queue_finished(&self, id: i64) {
        let Ok(d) = self.0.store.get(id).await else { return };
        let Ok(rows) = self.0.store.list().await else { return };
        let busy = rows
            .iter()
            .any(|r| r.queue_id == d.queue_id && matches!(r.status, Status::Queued | Status::Downloading));
        if !busy {
            if let Ok(qs) = self.0.store.queues().await {
                if let Some(q) = qs.into_iter().find(|q| q.id == d.queue_id) {
                    let action = AfterFinish::parse(&q.after_finish);
                    self.emit(Event::QueueFinished { queue_id: q.id, after_finish: q.after_finish });
                    if action != AfterFinish::None {
                        let actions = self.0.actions.read().unwrap().clone();
                        actions.perform(&action);
                    }
                }
            }
        }
    }

    async fn run_inner(&self, id: i64, cancel: Arc<AtomicBool>) -> Result<()> {
        let (kind, kind_opts) = self.0.store.kind(id).await?;
        if kind != "http" {
            return self.run_external(id, &kind, kind_opts, cancel).await;
        }
        let d = self.0.store.get(id).await?;
        let saved = self.0.store.headers(id).await?;
        let ro = self.0.store.run_opts(id).await?;
        let checksum = ro.checksum.as_deref().map(Checksum::parse).transpose()?;
        let s = self.settings();
        let me = self.clone();
        let opts = DownloadOptions {
            connections: ro.connections.unwrap_or(s.connections),
            backoff_base: self.0.backoff_base,
            net: NetOptions {
                headers: saved.extra,
                referrer: d.referrer.clone(),
                user_agent: saved.user_agent.or(s.user_agent),
                cookies: saved.cookies,
                basic_auth: None, // site logins: the password lookup lives in the app layer (OS keychain)
                proxy: s.proxy,
                ..Default::default()
            },
            global_limiter: Some(self.0.limiter.clone()),
            speed_limit: ro.speed_limit,
            hosts: Some(self.0.hosts.clone()),
            checksum,
            cancel,
            on_progress: Some(Arc::new(move |p: Progress| {
                me.0.live.lock().unwrap().insert(id, (p.downloaded, p.total, p.speed_bps));
                me.emit(Event::Progress {
                    id,
                    downloaded: p.downloaded,
                    total: p.total,
                    speed_bps: p.speed_bps,
                    connections: p.connections,
                });
            })),
            ..Default::default()
        };
        download(&d.url, Path::new(&d.save_path), opts).await?;
        Ok(())
    }
}
