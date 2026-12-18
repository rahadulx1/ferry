//! ferry-host: the native messaging host a browser starts for the Ferry extension.
//! It relays a small, safe subset of `ferry-ipc` requests to the running app and
//! launches the app first if it is not running.
pub mod manifest;
pub mod native;

use ferry_ipc::{endpoint_path, Client, Request, Response};
use std::future::Future;
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};

/// What a browser page's extension may ask for. Remove, shutdown, speed limits and
/// the like stay out of reach of the extension.
pub fn allowed(req: &Request) -> bool {
    matches!(req, Request::Ping | Request::Add(_) | Request::List | Request::Pause { .. } | Request::Resume { .. })
}

async fn connect_or_launch<L, F>(data_dir: &Path, launch: &L) -> Option<Client>
where
    L: Fn() -> F,
    F: Future<Output = ()>,
{
    let path = endpoint_path(data_dir);
    if let Ok(c) = Client::connect(&path).await {
        return Some(c);
    }
    launch().await;
    for _ in 0..100 {
        if let Ok(c) = Client::connect(&path).await {
            return Some(c);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    None
}

/// Serve the browser until it closes stdin. One message in, one message out.
pub async fn run<R, W, L, F>(mut input: R, mut output: W, data_dir: &Path, launch: L) -> std::io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
    L: Fn() -> F,
    F: Future<Output = ()>,
{
    let mut app: Option<Client> = None;
    while let Some(raw) = native::read_message(&mut input).await? {
        let reply = match serde_json::from_slice::<Request>(&raw) {
            Err(e) => Response::Error { message: format!("bad request: {e}") },
            Ok(req) if !allowed(&req) => Response::Error { message: "request not allowed from the browser".into() },
            Ok(req) => {
                if app.is_none() {
                    app = connect_or_launch(data_dir, &launch).await;
                }
                match app.as_mut() {
                    None => Response::Error { message: "Ferry is not running and could not be started".into() },
                    Some(c) => match c.request(&req).await {
                        Ok(r) => r,
                        Err(ferry_ipc::Error::Server(message)) => Response::Error { message },
                        Err(e) => {
                            app = None; // reconnect (or relaunch) on the next message
                            Response::Error { message: e.to_string() }
                        }
                    },
                }
            }
        };
        native::write_message(&mut output, &serde_json::to_vec(&reply).unwrap()).await?;
    }
    Ok(())
}
