mod common;
use axum::extract::State;
use axum::routing::get;
use axum::Router;
use common::*;
use ferry_core::{AddRequest, Checksum, Manager, Settings, Status, Store};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;

fn sha(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn sidecar_text_formats() {
    let h = "ab".repeat(32);
    let c = |t: &str, n: &str| Checksum::from_sidecar_text(t, n).map(|c| c.hex);
    assert_eq!(c(&h, "f.bin"), Some(h.clone()));
    assert_eq!(c(&format!("{h}\n"), "f.bin"), Some(h.clone()));
    assert_eq!(c(&format!("{h}  f.bin\n"), "f.bin"), Some(h.clone()));
    assert_eq!(c(&format!("{h} *f.bin"), "f.bin"), Some(h.clone()));
    let other = "cd".repeat(32);
    assert_eq!(c(&format!("{other}  g.bin\n{h}  f.bin\n"), "f.bin"), Some(h.clone()));
    assert_eq!(c(&format!("{other}  g.bin\n"), "f.bin"), None, "entry for another file");
    assert_eq!(c("<html>not found</html>", "f.bin"), None);
    assert_eq!(c("abcd", "f.bin"), None, "wrong length");
    assert_eq!(c(&"zz".repeat(32), "f.bin"), None, "not hex");
    assert_eq!(c(&h.to_uppercase(), "f.bin"), Some(h));
}

struct Sidecar(Option<String>);

/// `/f.bin` (ranges, from the shared test server) plus `/f.bin.sha256` with the given body (404 if `None`).
async fn start_site(sidecar: Option<String>) -> (String, Arc<Srv>) {
    let srv = Arc::new(Srv { body: body_bytes(30 * 1024), ..common::new_srv() });
    let files = Router::new().route("/f.bin", get(common::serve).head(common::serve)).with_state(srv.clone());
    let side = Router::new()
        .route(
            "/f.bin.sha256",
            get(|State(s): State<Arc<Sidecar>>| async move {
                match &s.0 {
                    Some(t) => (axum::http::StatusCode::OK, t.clone()),
                    None => (axum::http::StatusCode::NOT_FOUND, String::new()),
                }
            }),
        )
        .with_state(Arc::new(Sidecar(sidecar)));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/f.bin", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, files.merge(side)).await.unwrap() });
    (url, srv)
}

async fn mgr() -> Manager {
    Manager::with_store(Store::open_memory().await.unwrap(), Settings { download_dir: tempdir(), ..Default::default() }).await.unwrap()
}

async fn finish(m: &Manager, id: i64) -> Status {
    for _ in 0..200 {
        let s = m.store().get(id).await.unwrap().status;
        if matches!(s, Status::Completed | Status::Failed) {
            return s;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("stuck")
}

fn req(url: &str) -> AddRequest {
    AddRequest { url: url.into(), start: true, ..Default::default() }
}

#[tokio::test]
async fn sibling_sha256_file_is_picked_up_and_verified() {
    let body = body_bytes(30 * 1024);
    let (url, _s) = start_site(Some(format!("{}  f.bin\n", sha(&body)))).await;
    let m = mgr().await;
    let id = m.add(req(&url)).await.unwrap();
    assert_eq!(m.store().run_opts(id).await.unwrap().checksum, Some(format!("sha256:{}", sha(&body))));
    assert_eq!(finish(&m, id).await, Status::Completed);
}

#[tokio::test]
async fn a_wrong_sibling_checksum_fails_the_download() {
    let (url, _s) = start_site(Some("00".repeat(32))).await;
    let m = mgr().await;
    let id = m.add(req(&url)).await.unwrap();
    assert_eq!(finish(&m, id).await, Status::Failed);
    assert!(m.store().get(id).await.unwrap().error.unwrap().contains("checksum"));
}

#[tokio::test]
async fn no_sibling_garbage_or_explicit_checksum_leave_things_alone() {
    let m = mgr().await;
    let (url, _s) = start_site(None).await;
    let id = m.add(req(&url)).await.unwrap();
    assert_eq!(m.store().run_opts(id).await.unwrap().checksum, None);
    let (url, _s) = start_site(Some("<html>nope</html>".into())).await;
    let id = m.add(req(&url)).await.unwrap();
    assert_eq!(m.store().run_opts(id).await.unwrap().checksum, None);
    let body = body_bytes(30 * 1024);
    let (url, _s) = start_site(Some("00".repeat(32))).await;
    let explicit = format!("sha256:{}", sha(&body));
    let id = m.add(AddRequest { checksum: Some(explicit.clone()), ..req(&url) }).await.unwrap();
    assert_eq!(m.store().run_opts(id).await.unwrap().checksum, Some(explicit));
    assert_eq!(finish(&m, id).await, Status::Completed);
}

#[tokio::test]
async fn auto_detect_can_be_turned_off() {
    let (url, _s) = start_site(Some("00".repeat(32))).await;
    let m = Manager::with_store(
        Store::open_memory().await.unwrap(),
        Settings { download_dir: tempdir(), auto_checksum: false, ..Default::default() },
    )
    .await
    .unwrap();
    let id = m.add(req(&url)).await.unwrap();
    assert_eq!(m.store().run_opts(id).await.unwrap().checksum, None);
}
