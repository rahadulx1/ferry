use ferry_core::{AddRequest, Event, Manager, Status};
use ferry_ipc::{AddParams, DownloadInfo, EventMsg, FailedAdd, Handler, Request, Response, ServerHandle, PROTOCOL_VERSION};
use futures_util::future::BoxFuture;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::broadcast;

pub struct CoreHandler {
    manager: Manager,
    events: broadcast::Sender<EventMsg>,
}

fn status_str(s: Status) -> String {
    s.as_str().to_owned()
}

pub fn to_event(e: Event) -> EventMsg {
    match e {
        Event::Added { id } => EventMsg::Added { id },
        Event::Status { id, status, error } => EventMsg::Status { id, status: status_str(status), error },
        Event::Progress { id, downloaded, total, speed_bps } => EventMsg::Progress { id, downloaded, total, speed_bps },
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
    pub fn new(manager: Manager) -> Arc<Self> {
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
        Arc::new(Self { manager, events: tx })
    }
}

impl Handler for CoreHandler {
    fn handle(&self, req: Request) -> BoxFuture<'static, Response> {
        let m = self.manager.clone();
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
    let server = ferry_ipc::serve(&ferry_ipc::endpoint_path(data_dir), CoreHandler::new(manager.clone())).await?;
    Ok((manager, server, lock, exit))
}
