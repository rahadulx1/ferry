use ferry_core::{AddRequest, Event, Manager, Status};
use ferry_ipc::{GrabFile, YtParams, AddParams, DownloadInfo, EventMsg, FailedAdd, Handler, Request, Response, ServerHandle, PROTOCOL_VERSION};
use futures_util::future::BoxFuture;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::broadcast;

pub struct CoreHandler {
    manager: Manager,
    yt: ferry_yt::YtService,
    bin_dir: PathBuf,
    events: broadcast::Sender<EventMsg>,
}

fn status_str(s: Status) -> String {
    s.as_str().to_owned()
}

pub fn to_event(e: Event) -> EventMsg {
    match e {
        Event::Added { id } => EventMsg::Added { id },
        Event::Status { id, status, error } => EventMsg::Status { id, status: status_str(status), error },
        Event::Progress { id, downloaded, total, speed_bps, connections } => {
            EventMsg::Progress { id, downloaded, total, speed_bps, connections }
        }
        Event::Removed { id } => EventMsg::Removed { id },
        Event::QueueFinished { queue_id, after_finish } => EventMsg::QueueFinished { queue_id, after_finish },
    }
}

fn to_add(p: AddParams) -> AddRequest {
    AddRequest {
        url: p.url,
        referrer: p.referrer,
        file_name: p.file_name,
        dir: p.dir.map(PathBuf::from),
        queue_id: p.queue_id,
        connections: p.connections,
        speed_limit: p.speed_limit,
        checksum: p.checksum,
        cookies: p.cookies,
        user_agent: p.user_agent,
        headers: p.headers,
        basic_auth: None,
        start: p.start,
    }
}

impl CoreHandler {
    pub fn new(manager: Manager, bin_dir: PathBuf) -> Arc<Self> {
        let yt = ferry_yt::YtService::locating(bin_dir.clone());
        manager.register_runner(ferry_yt::KIND, yt.runner());
        let (tx, _) = broadcast::channel(1024);
        let relay = tx.clone();
        let mut rx = manager.subscribe();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(e) => {
                        let _ = relay.send(to_event(e));
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
        });
        Arc::new(Self { manager, yt, bin_dir, events: tx })
    }
}

impl Handler for CoreHandler {
    fn handle(&self, req: Request) -> BoxFuture<'static, Response> {
        let m = self.manager.clone();
        let (yt, bin_dir) = (self.yt.clone(), self.bin_dir.clone());
        Box::pin(async move {
            let r: ferry_core::Result<Response> = async {
                Ok(match req {
                    Request::Ping => Response::Pong {
                        version: PROTOCOL_VERSION,
                        app_version: env!("CARGO_PKG_VERSION").into(),
                    },
                    Request::Add(p) => Response::Added { id: m.add(to_add(p)).await? },
                    Request::List => Response::Downloads {
                        downloads: m
                            .list()
                            .await?
                            .into_iter()
                            .map(|d| DownloadInfo {
                                id: d.id,
                                url: d.url,
                                file_name: d.file_name,
                                save_path: d.save_path,
                                size: d.size,
                                downloaded: d.downloaded,
                                status: status_str(d.status),
                                error: d.error,
                            })
                            .collect(),
                    },
                    Request::AddBatch { pattern, params } => many(m.add_pattern(&pattern, to_add(params)).await?),
                    Request::Import { text, params } => many(m.import_list(&text, to_add(params)).await?),
                    Request::Export => Response::Text { text: m.export_list().await? },
                    Request::Grab(g) => {
                        let opts = ferry_core::grabber::GrabOptions {
                            depth: g.depth,
                            same_host: !g.other_hosts,
                            extensions: g.extensions,
                            include: g.include,
                            exclude: g.exclude,
                            max_pages: g.max_pages.unwrap_or(200),
                            max_files: g.max_files.unwrap_or(10_000),
                            ..Default::default()
                        };
                        let found = m.grab(&g.url, opts).await?;
                        let out = if g.add {
                            m.add_many(found.files.iter().map(|f| f.url.clone()).collect(), to_add(g.params)).await
                        } else {
                            Default::default()
                        };
                        Response::Grabbed {
                            files: found.files.into_iter().map(|f| GrabFile { url: f.url, file_name: f.file_name, found_on: f.found_on }).collect(),
                            pages_crawled: found.pages_crawled,
                            truncated: found.truncated,
                            added: out.ids,
                            failed: out.failed.into_iter().map(|(url, error)| FailedAdd { url, error }).collect(),
                        }
                    }
                    Request::YtInfo { url, cookies_from_browser } => {
                        let info = yt.info(&url, cookies_from_browser.as_deref()).await.map_err(yt_err)?;
                        Response::YtInfo { info: serde_json::to_value(info).map_err(|e| yt_err(e.into_yt()))? }
                    }
                    Request::AddYoutube(p) => {
                        let req = to_yt_request(p).map_err(yt_err)?;
                        let ids = yt.add(&m, &req).await.map_err(yt_err)?;
                        Response::AddedMany { ids, failed: vec![] }
                    }
                    Request::YtUpdate { force } => Response::Text { text: update_ytdlp(&yt, &bin_dir, force).await.map_err(yt_err)? },
                    Request::Pause { id } => ok(m.pause(id).await)?,
                    Request::PauseAll => ok(m.pause_all().await)?,
                    Request::Resume { id } => ok(m.resume(id).await)?,
                    Request::Remove { id, delete_files } => ok(m.remove(id, delete_files).await)?,
                    Request::RefreshUrl { id, url } => ok(m.refresh_url(id, &url).await)?,
                    Request::SetSpeedLimit { bps } => {
                        m.set_speed_limit(bps);
                        Response::Ok
                    }
                    // handled by the transport itself
                    Request::Subscribe | Request::Shutdown => Response::Ok,
                })
            }
            .await;
            r.unwrap_or_else(|e| Response::Error { message: e.to_string() })
        })
    }

    fn subscribe(&self) -> broadcast::Receiver<EventMsg> {
        self.events.subscribe()
    }
}

fn yt_err(e: ferry_yt::Error) -> ferry_core::Error {
    ferry_core::Error::External(e.to_string())
}

trait IntoYt {
    fn into_yt(self) -> ferry_yt::Error;
}
impl IntoYt for serde_json::Error {
    fn into_yt(self) -> ferry_yt::Error {
        ferry_yt::Error::Parse(self.to_string())
    }
}

fn to_yt_request(p: YtParams) -> Result<ferry_yt::YtRequest, ferry_yt::Error> {
    use ferry_yt::args::{Choice, Options, SubMode, Subtitles};
    let choice = if p.format.is_empty() { Choice::default() } else { Choice::parse(&p.format)? };
    let mode = if p.subtitles_srt { SubMode::Srt } else { SubMode::Embed };
    let subtitles = (!p.subtitle_langs.is_empty()).then_some(Subtitles { langs: p.subtitle_langs, mode });
    Ok(ferry_yt::YtRequest {
        url: p.url,
        options: Options { choice, subtitles, cookies_from_browser: p.cookies_from_browser, ..Default::default() },
        items: p.items,
        dir: p.dir.map(PathBuf::from),
        queue_id: p.queue_id,
        start: p.start,
    })
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Install or update the yt-dlp copy in Ferry's own `bin` folder.
pub async fn update_ytdlp(yt: &ferry_yt::YtService, bin_dir: &Path, force: bool) -> Result<String, ferry_yt::Error> {
    use ferry_yt::update::{ReqwestHttp, UpdateOutcome, Updater};
    let name = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
    let updater = Updater::new(Arc::new(ReqwestHttp::default()), bin_dir.join(name));
    let current = if updater.sidecar.is_file() { yt.installed_version().await.ok() } else { None };
    Ok(match updater.run(current.as_deref(), unix_now(), force).await? {
        UpdateOutcome::Skipped => "yt-dlp was checked less than a day ago".into(),
        UpdateOutcome::UpToDate { version } => format!("yt-dlp {version} is up to date"),
        UpdateOutcome::Updated { to, .. } => format!("yt-dlp updated to {to}"),
    })
}

/// Check for a yt-dlp update once a day while the service runs. Only Ferry's own copy is
/// updated, never one the user installed elsewhere.
fn spawn_ytdlp_updates(yt: ferry_yt::YtService, bin_dir: PathBuf) {
    tokio::spawn(async move {
        loop {
            let own = yt.sidecars().yt_dlp.is_some_and(|p| p.starts_with(&bin_dir));
            if own {
                match update_ytdlp(&yt, &bin_dir, false).await {
                    Ok(msg) => tracing::info!("{msg}"),
                    Err(e) => tracing::warn!("yt-dlp update check failed: {e}"),
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(6 * 3600)).await;
        }
    });
}

fn many(o: ferry_core::BatchOutcome) -> Response {
    Response::AddedMany {
        ids: o.ids,
        failed: o.failed.into_iter().map(|(url, error)| FailedAdd { url, error }).collect(),
    }
}

fn ok(r: ferry_core::Result<()>) -> ferry_core::Result<Response> {
    r.map(|_| Response::Ok)
}

/// Open the data directory and start serving on its socket.
/// Only one service per data directory: the returned lock file must be kept alive.
/// This is checked before the manager starts, so a second instance never touches
/// (or double-starts) the first one's downloads.
fn lock_data_dir(data_dir: &Path) -> Result<std::fs::File, Box<dyn std::error::Error>> {
    std::fs::create_dir_all(data_dir)?;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(data_dir.join("ferry.lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(f),
        Err(std::fs::TryLockError::WouldBlock) => {
            Err(format!("another Ferry instance is already running ({})", data_dir.display()).into())
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

/// Returns the manager, the server, the instance lock and a signal that fires when a queue's
/// "exit" after-finish action asks the service to quit.
pub async fn start(
    data_dir: &Path,
) -> Result<(Manager, ServerHandle, std::fs::File, Arc<tokio::sync::Notify>), Box<dyn std::error::Error>> {
    let lock = lock_data_dir(data_dir)?;
    let manager = Manager::open(data_dir).await?;
    let exit = Arc::new(tokio::sync::Notify::new());
    let e2 = exit.clone();
    manager.set_post_actions(ferry_core::scheduler::SystemActions::new(move || e2.notify_one()));
    manager.spawn_scheduler(std::time::Duration::from_secs(30));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let bin_dir = data_dir.join("bin");
    let handler = CoreHandler::new(manager.clone(), bin_dir.clone());
    spawn_ytdlp_updates(ferry_yt::YtService::locating(bin_dir), data_dir.join("bin"));
    let server = ferry_ipc::serve(&ferry_ipc::endpoint_path(data_dir), handler).await?;
    Ok((manager, server, lock, exit))
}
