use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use ferry_core::{download, DownloadOptions, Error};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

struct Srv {
    body: Vec<u8>,
    etag: std::sync::Mutex<String>,
    ranges: bool,
    chunk_delay_ms: u64,
    slow_head_ms: std::sync::atomic::AtomicU64, // extra per-chunk delay for requests starting in the first segment
    fail_first: AtomicUsize,    // GET requests to answer with 500 first
    forbid_after: AtomicUsize,  // answer 403 to GETs after this many (usize::MAX = never)
    gets: AtomicUsize,
}

fn body_bytes(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i.wrapping_mul(31) ^ (i >> 8)) as u8).collect()
}

async fn serve(State(s): State<Arc<Srv>>, headers: HeaderMap, method: axum::http::Method) -> Response {
    let total = s.body.len();
    let etag = s.etag.lock().unwrap().clone();
    let mut r = Response::builder().header(header::ETAG, etag);
    if s.ranges {
        r = r.header(header::ACCEPT_RANGES, "bytes");
    }
    if method == axum::http::Method::HEAD {
        return r.header(header::CONTENT_LENGTH, total).body(Body::empty()).unwrap();
    }
    let n = s.gets.fetch_add(1, Ordering::SeqCst);
    if s.fail_first.load(Ordering::SeqCst) > 0 {
        s.fail_first.fetch_sub(1, Ordering::SeqCst);
        return Response::builder().status(500).body(Body::empty()).unwrap();
    }
    if n >= s.forbid_after.load(Ordering::SeqCst) {
        return Response::builder().status(403).body(Body::empty()).unwrap();
    }
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|v| {
        let (a, b) = v.strip_prefix("bytes=")?.split_once('-')?;
        Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))
    });
    let (start, end, status) = match (range, s.ranges) {
        (Some((a, b)), true) => (a, b.min(total - 1) + 1, StatusCode::PARTIAL_CONTENT),
        _ => (0, total, StatusCode::OK),
    };
    let data = s.body[start..end].to_vec();
    let delay = s.chunk_delay_ms + if start < total / 8 { s.slow_head_ms.load(Ordering::SeqCst) } else { 0 };
    let stream = futures_util::stream::unfold(0usize, move |off| {
        let data = data.clone();
        async move {
            if off >= data.len() {
                return None;
            }
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            let e = (off + 16 * 1024).min(data.len());
            Some((Ok::<_, std::io::Error>(data[off..e].to_vec()), e))
        }
    });
    let mut r = r.status(status).header(header::CONTENT_LENGTH, end - start);
    if status == StatusCode::PARTIAL_CONTENT {
        r = r.header(header::CONTENT_RANGE, format!("bytes {}-{}/{}", start, end - 1, total));
    }
    r.body(Body::from_stream(stream)).unwrap()
}

async fn start(size: usize, ranges: bool, delay: u64) -> (String, Arc<Srv>) {
    let srv = Arc::new(Srv {
        body: body_bytes(size),
        etag: std::sync::Mutex::new("\"v1\"".into()),
        ranges,
        chunk_delay_ms: delay,
        slow_head_ms: std::sync::atomic::AtomicU64::new(0),
        fail_first: AtomicUsize::new(0),
        forbid_after: AtomicUsize::new(usize::MAX),
        gets: AtomicUsize::new(0),
    });
    let app = Router::new().route("/f.bin", get(serve)).with_state(srv.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/f.bin", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, srv)
}

fn fast() -> DownloadOptions {
    DownloadOptions {
        backoff_base: Duration::from_millis(10),
        save_interval: Duration::from_millis(50),
        min_split: 32 * 1024,
        ..Default::default()
    }
}

#[tokio::test]
async fn multi_segment_download_matches_source() {
    let (url, srv) = start(3 * 1024 * 1024 + 123, true, 0).await;
    let dir = tempdir();
    let dest = dir.join("out.bin");
    download(&url, &dest, fast()).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body, "content mismatch");
    assert!(!dir.join("out.bin.ferry").exists());
    assert!(!dir.join("out.bin.ferry.json").exists());
    assert!(srv.gets.load(Ordering::SeqCst) >= 8, "should use several connections");
}

#[tokio::test]
async fn idle_connections_steal_work_from_slow_segment() {
    let (url, srv) = start(2 * 1024 * 1024, true, 0).await;
    srv.slow_head_ms.store(20, Ordering::SeqCst); // first segment crawls
    let dir = tempdir();
    let dest = dir.join("o.bin");
    let t0 = std::time::Instant::now();
    download(&url, &dest, fast()).await.unwrap();
    let took = t0.elapsed();
    assert!(std::fs::read(&dest).unwrap() == srv.body, "content mismatch");
    // 8 initial connections; stealing opens more on the slow segment's back half
    assert!(srv.gets.load(Ordering::SeqCst) > 8, "gets={}", srv.gets.load(Ordering::SeqCst));
    // unsplit, the first 256KB segment alone would take 16 chunks*20ms=320ms; stealing must beat that comfortably
    assert!(took < Duration::from_millis(300), "took {took:?}");
}

#[tokio::test]
async fn pause_then_resume_completes() {
    let (url, srv) = start(2 * 1024 * 1024, true, 40).await;
    let dir = tempdir();
    let dest = dir.join("r.bin");
    let mut o = fast();
    o.cancel = Arc::new(AtomicBool::new(false));
    let cancel = o.cancel.clone();
    let t = tokio::spawn({
        let (url, dest, o) = (url.clone(), dest.clone(), o.clone());
        async move { download(&url, &dest, o).await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    cancel.store(true, Ordering::SeqCst);
    assert!(matches!(t.await.unwrap(), Err(Error::Cancelled)));
    assert!(dir.join("r.bin.ferry.json").exists());
    let before = srv.gets.load(Ordering::SeqCst);
    let mut o2 = fast();
    o2.cancel = Arc::new(AtomicBool::new(false));
    download(&url, &dest, o2).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body, "content mismatch");
    assert!(srv.gets.load(Ordering::SeqCst) > before);
}

#[tokio::test]
async fn resume_refuses_changed_remote() {
    let (url, srv) = start(1024 * 1024, true, 40).await;
    let dir = tempdir();
    let dest = dir.join("c.bin");
    let o = fast();
    let cancel = o.cancel.clone();
    let t = tokio::spawn({
        let (url, dest) = (url.clone(), dest.clone());
        async move { download(&url, &dest, o).await }
    });
    tokio::time::sleep(Duration::from_millis(150)).await;
    cancel.store(true, Ordering::SeqCst);
    let _ = t.await.unwrap();
    *srv.etag.lock().unwrap() = "\"v2\"".into();
    let r = download(&url, &dest, fast()).await;
    assert!(matches!(r, Err(Error::Changed)), "got {:?}", r.map(|_| ()));
}

#[tokio::test]
async fn transient_errors_are_retried() {
    let (url, srv) = start(512 * 1024, true, 0).await;
    srv.fail_first.store(5, Ordering::SeqCst);
    let dir = tempdir();
    let dest = dir.join("t.bin");
    download(&url, &dest, fast()).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body, "content mismatch");
}

#[tokio::test]
async fn expired_link_403_surfaces_and_keeps_progress() {
    let (url, srv) = start(1024 * 1024, true, 0).await;
    srv.forbid_after.store(2, Ordering::SeqCst);
    let dir = tempdir();
    let dest = dir.join("e.bin");
    let r = download(&url, &dest, fast()).await;
    assert!(matches!(r, Err(Error::Status(403))), "got {:?}", r.map(|_| ()));
    assert!(dir.join("e.bin.ferry.json").exists());
    // link "refreshed": resume finishes
    srv.forbid_after.store(usize::MAX, Ordering::SeqCst);
    download(&url, &dest, fast()).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body, "content mismatch");
}

#[tokio::test]
async fn server_without_ranges_uses_single_stream() {
    let (url, srv) = start(300 * 1024, false, 0).await;
    let dir = tempdir();
    let dest = dir.join("n.bin");
    download(&url, &dest, fast()).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body, "content mismatch");
    assert_eq!(srv.gets.load(Ordering::SeqCst), 1);
}

fn tempdir() -> std::path::PathBuf {
    use std::sync::atomic::AtomicU64;
    static N: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!(
        "ferry-test-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}
