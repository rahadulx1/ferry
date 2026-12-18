//! ferry-yt: YouTube (and other yt-dlp sites) through the yt-dlp sidecar.
//! Lives in the desktop app and CLI only; nothing here belongs in the browser extension.
pub mod args;
pub mod error;
pub mod info;
pub mod progress;
pub mod tools;
pub mod update;

pub use error::{Error, Result};

use args::{build_args, info_args, Options, Tools};
use ferry_core::external::{AddExternal, ExternalJob, ExternalProgress, ExternalRunner};
use ferry_core::Manager;
use futures_util::future::BoxFuture;
use info::VideoInfo;
use progress::{parse_line, Line, Tracker};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tools::{check_deno, Sidecars};

/// Download kind stored with YouTube jobs; register `YtService::runner` under this name.
pub const KIND: &str = "youtube";

/// Show this where the user starts a YouTube download (picker, first-use dialog) and in the terms of use.
pub const TERMS_NOTICE: &str = "Only download videos you own, videos licensed under Creative Commons, or content you otherwise have the rights to. \
YouTube's terms of service allow downloading only where YouTube or the rights holder permits it, and you are responsible for following those terms and the law where you live.";

/// Turn yt-dlp's stderr into something a user can act on.
pub fn explain_error(stderr: &str) -> String {
    let lower = stderr.to_ascii_lowercase();
    let line = stderr.lines().rev().find(|l| l.starts_with("ERROR")).or_else(|| stderr.lines().rev().find(|l| !l.trim().is_empty())).unwrap_or("yt-dlp failed");
    let line = line.trim_start_matches("ERROR: ").trim();
    let hint = if lower.contains("sign in") || lower.contains("confirm you") || lower.contains("members-only") || lower.contains("age") && lower.contains("restrict") {
        "YouTube wants a signed-in account for this video. Pick \"Use cookies from my browser\" and try again."
    } else if lower.contains("javascript runtime") || lower.contains("n challenge") || lower.contains("deno") {
        "yt-dlp could not solve YouTube's challenge. Make sure Deno is installed (Download YouTube components), then update them."
    } else if lower.contains("requested format is not available") || lower.contains("http error 403") || lower.contains("unable to extract") || lower.contains("nsig") {
        "YouTube probably changed. Update YouTube components and try again."
    } else {
        return line.to_owned();
    };
    format!("{line}. {hint}")
}

/// Runs yt-dlp for `youtube` downloads.
pub struct YtRunner {
    locate: Locator,
}

/// Finds the sidecars each time they are needed, so a freshly installed yt-dlp works without a restart.
pub type Locator = Arc<dyn Fn() -> Sidecars + Send + Sync>;

impl YtRunner {
    async fn run_job(sidecars: Sidecars, job: ExternalJob) -> ferry_core::Result<PathBuf> {
        let ext = |e: Error| ferry_core::Error::External(e.to_string());
        let opts: Options = match &job.opts {
            Some(j) => serde_json::from_str(j).map_err(|e| ferry_core::Error::External(format!("bad saved options: {e}")))?,
            None => Options::default(),
        };
        let tools = Tools { ffmpeg: sidecars.ffmpeg.clone(), deno: sidecars.deno.clone() };
        let bin = sidecars.require_yt_dlp().map_err(ext)?.to_owned();
        check_deno(&sidecars).await.map_err(ext)?;
        let argv = build_args(&job.url, &job.dir, &opts, &tools);
        tracing::info!(id = job.id, "starting yt-dlp");
        let mut child = tokio::process::Command::new(bin)
            .args(&argv)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| ferry_core::Error::External(format!("could not start yt-dlp: {e}")))?;
        let mut out = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut err = BufReader::new(child.stderr.take().unwrap());
        let stderr_task = tokio::spawn(async move {
            let mut s = String::new();
            let _ = tokio::io::AsyncReadExt::read_to_string(&mut err, &mut s).await;
            s
        });
        let mut tracker = Tracker::default();
        let mut file: Option<PathBuf> = None;
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        loop {
            tokio::select! {
                line = out.next_line() => match line {
                    Ok(Some(l)) => match parse_line(&l) {
                        Line::Progress { downloaded, total, speed_bps, .. } => {
                            let (done, total) = tracker.update(downloaded, total);
                            (job.progress)(ExternalProgress { downloaded: done, total, speed_bps });
                        }
                        Line::File(p) => file = Some(p),
                        _ => {}
                    },
                    _ => break,
                },
                _ = tick.tick() => {
                    if job.cancel.load(Ordering::SeqCst) {
                        let _ = child.kill().await; // partial files stay, so a resume continues them
                        return Err(ferry_core::Error::Cancelled);
                    }
                }
            }
        }
        let status = child.wait().await.map_err(|e| ferry_core::Error::External(e.to_string()))?;
        let stderr = stderr_task.await.unwrap_or_default();
        if !status.success() {
            return Err(ferry_core::Error::External(explain_error(&stderr)));
        }
        file.filter(|p| p.exists()).ok_or_else(|| ferry_core::Error::External("yt-dlp finished but reported no output file".into()))
    }
}

impl ExternalRunner for YtRunner {
    fn run(&self, job: ExternalJob) -> BoxFuture<'static, ferry_core::Result<PathBuf>> {
        let sc = (self.locate)();
        Box::pin(Self::run_job(sc, job))
    }
}

/// What to download.
#[derive(Debug, Clone, Default)]
pub struct YtRequest {
    pub url: String,
    pub options: Options,
    /// For playlists: 1-based positions to download (`None` = all).
    pub items: Option<Vec<usize>>,
    pub dir: Option<PathBuf>,
    pub queue_id: Option<i64>,
    pub start: bool,
}

#[derive(Clone)]
pub struct YtService {
    locate: Locator,
}

fn sanitize_title(t: &str) -> String {
    t.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '\0' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).collect()
}

impl YtService {
    pub fn new(sidecars: Sidecars) -> Self {
        Self { locate: Arc::new(move || sidecars.clone()) }
    }
    /// Look for the sidecars in `bin_dir` and on PATH on every use.
    pub fn locating(bin_dir: PathBuf) -> Self {
        Self { locate: Arc::new(move || Sidecars::from_env(&bin_dir)) }
    }
    pub fn sidecars(&self) -> Sidecars {
        (self.locate)()
    }
    pub fn runner(&self) -> Arc<YtRunner> {
        Arc::new(YtRunner { locate: self.locate.clone() })
    }

    pub async fn installed_version(&self) -> Result<String> {
        let sc = self.sidecars();
        let bin = sc.require_yt_dlp()?;
        let o = tokio::process::Command::new(bin).arg("--version").stdin(std::process::Stdio::null()).output().await?;
        if !o.status.success() {
            return Err(Error::Tool("yt-dlp --version failed".into()));
        }
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_owned())
    }

    /// `yt-dlp -J`: everything the quality picker shows.
    pub async fn info(&self, url: &str, cookies_from_browser: Option<&str>) -> Result<VideoInfo> {
        let sc = self.sidecars();
        let bin = sc.require_yt_dlp()?;
        let mut cmd = tokio::process::Command::new(bin);
        cmd.args(info_args(url, cookies_from_browser)).stdin(std::process::Stdio::null()).kill_on_drop(true);
        if let Some(d) = &sc.deno {
            cmd.arg("--js-runtimes").arg(format!("deno:{}", d.display()));
        }
        let o = tokio::time::timeout(Duration::from_secs(120), cmd.output())
            .await
            .map_err(|_| Error::Tool("yt-dlp took too long to read the page".into()))??;
        if !o.status.success() {
            return Err(Error::Tool(explain_error(&String::from_utf8_lossy(&o.stderr))));
        }
        info::parse(&String::from_utf8_lossy(&o.stdout))
    }

    /// Read the page, then add one download per video (one per selected item for playlists).
    /// Returns the new download ids in order.
    pub async fn add(&self, manager: &Manager, req: &YtRequest) -> Result<Vec<i64>> {
        let sc = self.sidecars();
        sc.require_yt_dlp()?;
        check_deno(&sc).await?;
        let info = self.info(&req.url, req.options.cookies_from_browser.as_deref()).await?;
        let ext = req.options.choice.extension();
        let mut jobs: Vec<(String, String, Options)> = Vec::new();
        match &info.playlist {
            None => jobs.push((req.url.clone(), format!("{}.{ext}", sanitize_title(&info.title)), req.options.clone())),
            Some(entries) => {
                let width = entries.len().to_string().len().max(2);
                for e in entries.iter().filter(|e| req.items.as_ref().is_none_or(|sel| sel.contains(&e.index))) {
                    let prefix = format!("{:0width$} - ", e.index);
                    let mut o = req.options.clone();
                    o.filename_prefix = Some(prefix.clone());
                    jobs.push((e.url.clone(), format!("{prefix}{}.{ext}", sanitize_title(&e.title)), o));
                }
            }
        }
        if jobs.is_empty() {
            return Err(Error::Invalid("nothing selected to download".into()));
        }
        let mut ids = Vec::new();
        for (url, name, opts) in jobs {
            let id = manager
                .add_external(AddExternal {
                    kind: KIND.into(),
                    url,
                    file_name: name,
                    opts: Some(serde_json::to_string(&opts).unwrap()),
                    dir: req.dir.clone(),
                    queue_id: req.queue_id,
                    start: req.start,
                })
                .await?;
            ids.push(id);
        }
        Ok(ids)
    }
}
