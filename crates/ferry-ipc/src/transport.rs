//! Local-socket transport: a Unix socket on macOS/Linux, a named pipe on Windows.
use crate::frame::{read_frame, write_frame};
use crate::{Error, EventMsg, Request, Response, Result};
use futures_util::future::BoxFuture;
use interprocess::local_socket::tokio::{prelude::*, Stream};
use interprocess::local_socket::{ListenerOptions, Name};
#[cfg(unix)]
use interprocess::local_socket::{GenericFilePath, ToFsName};
#[cfg(not(unix))]
use interprocess::local_socket::{GenericNamespaced, ToNsName};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{broadcast, Notify};

/// Where the app listens for a given data directory.
pub fn endpoint_path(data_dir: &Path) -> PathBuf {
    data_dir.join("ferry.sock")
}

#[cfg(unix)]
fn to_name(path: &Path) -> Result<Name<'static>> {
    Ok(path.to_path_buf().to_fs_name::<GenericFilePath>()?)
}

#[cfg(not(unix))]
fn to_name(path: &Path) -> Result<Name<'static>> {
    // named pipes live in a flat namespace: derive a stable name from the path
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    Ok(format!("ferry-{:016x}", h.finish()).to_ns_name::<GenericNamespaced>()?)
}

/// What the server does with requests. The app and the CLI daemon implement this.
pub trait Handler: Send + Sync + 'static {
    fn handle(&self, req: Request) -> BoxFuture<'static, Response>;
    fn subscribe(&self) -> broadcast::Receiver<EventMsg>;
}

pub struct ServerHandle {
    stop: Arc<Notify>,
    done: tokio::task::JoinHandle<()>,
}

impl ServerHandle {
    pub fn stop(&self) {
        self.stop.notify_waiters();
        self.stop.notify_one();
    }
    pub async fn wait(self) {
        let _ = self.done.await;
    }
    /// Resolves when the server stops (e.g. after a `Shutdown` request).
    pub async fn stopped(&mut self) {
        let _ = (&mut self.done).await;
    }
}

/// Start listening. Fails with `AlreadyRunning` if a live instance owns the endpoint;
/// a stale socket left by a crash is replaced.
pub async fn serve(path: &Path, handler: Arc<dyn Handler>) -> Result<ServerHandle> {
    if Client::connect(path).await.is_ok() {
        return Err(Error::AlreadyRunning(path.display().to_string()));
    }
    #[cfg(unix)]
    let _ = std::fs::remove_file(path);
    let listener = ListenerOptions::new().name(to_name(path)?).create_tokio()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // only the owner may talk to the app
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    let stop = Arc::new(Notify::new());
    let stop2 = stop.clone();
    let done = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = stop2.notified() => break,
                conn = listener.accept() => {
                    let Ok(conn) = conn else { continue };
                    let (h, s) = (handler.clone(), stop2.clone());
                    tokio::spawn(async move { let _ = connection(conn, h, s).await; });
                }
            }
        }
    });
    Ok(ServerHandle { stop, done })
}

async fn connection(conn: Stream, handler: Arc<dyn Handler>, stop: Arc<Notify>) -> Result<()> {
    let (mut rd, mut wr) = tokio::io::split(conn);
    while let Some(req) = read_frame::<_, Request>(&mut rd).await? {
        match req {
            Request::Subscribe => {
                let mut rx = handler.subscribe();
                write_frame(&mut wr, &Response::Ok).await?;
                loop {
                    match rx.recv().await {
                        Ok(event) => write_frame(&mut wr, &Response::Event { event }).await?,
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => return Ok(()),
                    }
                }
            }
            Request::Shutdown => {
                write_frame(&mut wr, &Response::Ok).await?;
                stop.notify_one();
                return Ok(());
            }
            other => write_frame(&mut wr, &handler.handle(other).await).await?,
        }
    }
    Ok(())
}

pub struct Client {
    rd: tokio::io::ReadHalf<Stream>,
    wr: tokio::io::WriteHalf<Stream>,
}

impl Client {
    pub async fn connect(path: &Path) -> Result<Self> {
        let conn = Stream::connect(to_name(path)?)
            .await
            .map_err(|_| Error::NotRunning(path.display().to_string()))?;
        let (rd, wr) = tokio::io::split(conn);
        Ok(Self { rd, wr })
    }

    pub async fn request(&mut self, req: &Request) -> Result<Response> {
        write_frame(&mut self.wr, req).await?;
        match read_frame(&mut self.rd).await? {
            Some(Response::Error { message }) => Err(Error::Server(message)),
            Some(r) => Ok(r),
            None => Err(Error::Closed),
        }
    }

    /// Switch to event streaming; call `next_event` repeatedly.
    pub async fn subscribe(&mut self) -> Result<()> {
        self.request(&Request::Subscribe).await.map(|_| ())
    }

    pub async fn next_event(&mut self) -> Result<Option<EventMsg>> {
        match read_frame::<_, Response>(&mut self.rd).await? {
            Some(Response::Event { event }) => Ok(Some(event)),
            Some(_) => Ok(None),
            None => Ok(None),
        }
    }
}
