use ferry_ipc::*;
use futures_util::future::BoxFuture;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

struct Echo(broadcast::Sender<EventMsg>);

impl Handler for Echo {
    fn handle(&self, req: Request) -> BoxFuture<'static, Response> {
        let tx = self.0.clone();
        Box::pin(async move {
            match req {
                Request::Ping => Response::Pong { version: PROTOCOL_VERSION, app_version: "test".into() },
                Request::Add(p) if p.url.is_empty() => Response::Error { message: "empty url".into() },
                Request::Add(_) => {
                    let _ = tx.send(EventMsg::Added { id: 7 });
                    Response::Added { id: 7 }
                }
                _ => Response::Ok,
            }
        })
    }
    fn subscribe(&self) -> broadcast::Receiver<EventMsg> {
        self.0.subscribe()
    }
}

fn dir() -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("fipc-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn handler() -> Arc<Echo> {
    Arc::new(Echo(broadcast::channel(16).0))
}

#[tokio::test]
async fn request_response_and_server_errors() {
    let p = endpoint_path(&dir());
    let h = serve(&p, handler()).await.unwrap();
    let mut c = Client::connect(&p).await.unwrap();
    assert!(matches!(c.request(&Request::Ping).await.unwrap(), Response::Pong { version: PROTOCOL_VERSION, .. }));
    let add = Request::Add(AddParams { url: "http://x".into(), ..Default::default() });
    assert_eq!(c.request(&add).await.unwrap(), Response::Added { id: 7 }); // same connection, many requests
    let bad = c.request(&Request::Add(AddParams::default())).await;
    assert!(matches!(bad, Err(Error::Server(m)) if m == "empty url"));
    h.stop();
}

#[tokio::test]
async fn subscribers_receive_events() {
    let p = endpoint_path(&dir());
    let hd = handler();
    let _h = serve(&p, hd.clone()).await.unwrap();
    let mut sub = Client::connect(&p).await.unwrap();
    sub.subscribe().await.unwrap();
    let mut other = Client::connect(&p).await.unwrap();
    other.request(&Request::Add(AddParams { url: "http://x".into(), ..Default::default() })).await.unwrap();
    let ev = tokio::time::timeout(Duration::from_secs(2), sub.next_event()).await.unwrap().unwrap();
    assert_eq!(ev, Some(EventMsg::Added { id: 7 }));
}

#[tokio::test]
async fn shutdown_request_stops_server() {
    let p = endpoint_path(&dir());
    let mut h = serve(&p, handler()).await.unwrap();
    Client::connect(&p).await.unwrap().request(&Request::Shutdown).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), h.stopped()).await.expect("server should stop");
}

#[tokio::test]
async fn second_instance_is_refused_and_stale_socket_replaced() {
    let d = dir();
    let p = endpoint_path(&d);
    let h = serve(&p, handler()).await.unwrap();
    assert!(matches!(serve(&p, handler()).await, Err(Error::AlreadyRunning(_))));
    h.stop();
    h.wait().await;
    // a socket file left behind by a crashed instance must not block startup
    std::fs::write(&p, b"stale").unwrap();
    assert!(serve(&p, handler()).await.is_ok());
}

#[tokio::test]
async fn connect_without_server_reports_not_running() {
    let p = endpoint_path(&dir());
    assert!(matches!(Client::connect(&p).await, Err(Error::NotRunning(_))));
}

#[cfg(unix)]
#[tokio::test]
async fn socket_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let p = endpoint_path(&dir());
    let _h = serve(&p, handler()).await.unwrap();
    assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
}
