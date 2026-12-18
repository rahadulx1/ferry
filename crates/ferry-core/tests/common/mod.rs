#![allow(dead_code)]
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub struct Srv {
    pub body: Vec<u8>,
    pub etag: std::sync::Mutex<String>,
    pub ranges: bool,
    pub chunk_delay_ms: u64,
    pub slow_head_ms: std::sync::atomic::AtomicU64, // extra per-chunk delay for requests starting in the first segment
    pub fail_first: AtomicUsize,    // GET requests to answer with 500 first
    pub forbid_after: AtomicUsize,  // answer 403 to GETs after this many (usize::MAX = never)
    pub gets: AtomicUsize,
    pub truncate: AtomicUsize,      // >0: answer ranged GETs with at most this many bytes
    pub ignore_range: std::sync::atomic::AtomicBool,
    pub inflight: AtomicUsize,
    pub max_inflight: AtomicUsize,
    pub fail_status: AtomicUsize,
    pub seen: std::sync::Mutex<Vec<HeaderMap>>,
}

pub struct Guard(Arc<Srv>, std::sync::atomic::AtomicBool);
impl Guard {
    /// Idempotent: the server counts a request as finished when its last chunk is produced,
    /// not when hyper later drops the body (which lags the client and made the cap test flaky).
    fn release(&self) {
        if !self.1.swap(true, Ordering::SeqCst) {
            self.0.inflight.fetch_sub(1, Ordering::SeqCst);
        }
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        self.release();
    }
}

pub fn body_bytes(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i.wrapping_mul(31) ^ (i >> 8)) as u8).collect()
}

pub async fn serve(State(s): State<Arc<Srv>>, headers: HeaderMap, method: axum::http::Method) -> Response {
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
    s.seen.lock().unwrap().push(headers.clone());
    if s.fail_first.load(Ordering::SeqCst) > 0 {
        s.fail_first.fetch_sub(1, Ordering::SeqCst);
        return Response::builder().status(s.fail_status.load(Ordering::SeqCst) as u16).body(Body::empty()).unwrap();
    }
    if n >= s.forbid_after.load(Ordering::SeqCst) {
        return Response::builder().status(403).body(Body::empty()).unwrap();
    }
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|v| {
        let (a, b) = v.strip_prefix("bytes=")?.split_once('-')?;
        // open-ended "bytes=N-" means to the end of the file
        let b = if b.is_empty() { usize::MAX } else { b.parse::<usize>().ok()? };
        Some((a.parse::<usize>().ok()?, b))
    });
    let trunc = s.truncate.load(Ordering::SeqCst);
    let (start, end, status) = match (range, s.ranges && !s.ignore_range.load(Ordering::SeqCst)) {
        (Some((a, b)), true) => {
            let mut e = b.min(total - 1) + 1;
            if trunc > 0 {
                e = e.min(a + trunc);
            }
            (a, e, StatusCode::PARTIAL_CONTENT)
        }
        _ => (0, total, StatusCode::OK),
    };
    let data = s.body[start..end].to_vec();
    let now = s.inflight.fetch_add(1, Ordering::SeqCst) + 1;
    s.max_inflight.fetch_max(now, Ordering::SeqCst);
    let guard = Guard(s.clone(), Default::default());
    let delay = s.chunk_delay_ms + if start < total / 8 { s.slow_head_ms.load(Ordering::SeqCst) } else { 0 };
    let guard = Arc::new(guard);
    let stream = futures_util::stream::unfold(0usize, move |off| {
        let data = data.clone();
        let _g = guard.clone();
        async move {
            if off >= data.len() {
                return None;
            }
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            let e = (off + 16 * 1024).min(data.len());
            if e == data.len() {
                _g.release();
            }
            Some((Ok::<_, std::io::Error>(data[off..e].to_vec()), e))
        }
    });
    let mut r = r.status(status).header(header::CONTENT_LENGTH, end - start);
    if status == StatusCode::PARTIAL_CONTENT {
        r = r.header(header::CONTENT_RANGE, format!("bytes {}-{}/{}", start, end - 1, total));
    }
    r.body(Body::from_stream(stream)).unwrap()
}

pub fn new_srv() -> Srv {
    Srv {
        body: vec![],
        etag: std::sync::Mutex::new("\"v1\"".into()),
        ranges: true,
        chunk_delay_ms: 0,
        slow_head_ms: std::sync::atomic::AtomicU64::new(0),
        fail_first: AtomicUsize::new(0),
        forbid_after: AtomicUsize::new(usize::MAX),
        gets: AtomicUsize::new(0),
        truncate: AtomicUsize::new(0),
        ignore_range: std::sync::atomic::AtomicBool::new(false),
        inflight: AtomicUsize::new(0),
        max_inflight: AtomicUsize::new(0),
        fail_status: AtomicUsize::new(500),
        seen: Default::default(),
    }
}

pub async fn start(size: usize, ranges: bool, delay: u64) -> (String, Arc<Srv>) {
    let srv = Arc::new(Srv {
        body: body_bytes(size),
        etag: std::sync::Mutex::new("\"v1\"".into()),
        ranges,
        chunk_delay_ms: delay,
        slow_head_ms: std::sync::atomic::AtomicU64::new(0),
        fail_first: AtomicUsize::new(0),
        forbid_after: AtomicUsize::new(usize::MAX),
        gets: AtomicUsize::new(0),
        truncate: AtomicUsize::new(0),
        ignore_range: std::sync::atomic::AtomicBool::new(false),
        inflight: AtomicUsize::new(0),
        max_inflight: AtomicUsize::new(0),
        fail_status: AtomicUsize::new(500),
        seen: Default::default(),
    });
    let app = Router::new().route("/f.bin", get(serve)).with_state(srv.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/f.bin", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, srv)
}


pub fn tempdir() -> std::path::PathBuf {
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

pub fn fast() -> ferry_core::DownloadOptions {
    ferry_core::DownloadOptions {
        backoff_base: Duration::from_millis(10),
        save_interval: Duration::from_millis(50),
        min_split: 32 * 1024,
        ..Default::default()
    }
}
