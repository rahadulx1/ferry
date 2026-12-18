//! Throughput benchmark for the download engine against a local server.
//!
//!   cargo run --release -p ferry-core --example bench -- [scenario...]
//!
//! Scenarios:
//!   loopback   1 GiB, unthrottled: measures the engine's CPU / disk path
//!   capped     256 MiB, each connection capped at 8 MiB/s with 30 ms latency:
//!              measures how well segmentation and ramp-up use parallel connections
//!   small      200 x 256 KiB files sequentially with 30 ms latency: per-download overhead
//!
//! The server serves a repeating 1 MiB pattern so the body is never stored in full.

use axum::body::{Body, Bytes};
use axum::extract::{Path as AxPath, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use ferry_core::{download, DownloadOptions};
use std::sync::Arc;
use std::time::{Duration, Instant};

const BLOCK: usize = 1 << 20;

#[derive(Clone)]
struct Cfg {
    size: u64,
    per_conn_bps: u64, // 0 = unlimited
    latency: Duration,
    pattern: Bytes,
}

fn pattern() -> Bytes {
    (0..BLOCK).map(|i| (i.wrapping_mul(31) ^ (i >> 8)) as u8).collect::<Vec<_>>().into()
}

async fn serve(State(c): State<Arc<Cfg>>, _p: AxPath<String>, method: Method, h: HeaderMap) -> Response {
    tokio::time::sleep(c.latency).await; // time to first byte
    let total = c.size;
    let range = h
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes="))
        .and_then(|v| {
            let (a, b) = v.split_once('-')?;
            let a: u64 = a.parse().ok()?;
            let b: u64 = if b.is_empty() { total - 1 } else { b.parse().ok()? };
            Some((a, b.min(total - 1) + 1))
        });
    let (start, end, status) = match range {
        Some((a, b)) if a < b => (a, b, StatusCode::PARTIAL_CONTENT),
        _ => (0, total, StatusCode::OK),
    };
    let mut r = Response::builder()
        .status(status)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, end - start);
    if status == StatusCode::PARTIAL_CONTENT {
        r = r.header(header::CONTENT_RANGE, format!("bytes {start}-{}/{total}", end - 1));
    }
    if method == Method::HEAD {
        return r.body(Body::empty()).unwrap();
    }
    let chunk = 64 * 1024u64;
    let stream = futures_util::stream::unfold((start, Instant::now(), 0u64), move |(off, t0, sent)| {
        let c = c.clone();
        async move {
            if off >= end {
                return None;
            }
            if c.per_conn_bps > 0 {
                let due = Duration::from_secs_f64(sent as f64 / c.per_conn_bps as f64);
                let el = t0.elapsed();
                if due > el {
                    tokio::time::sleep(due - el).await;
                }
            }
            let i = (off % BLOCK as u64) as usize;
            let n = chunk.min(end - off).min((BLOCK - i) as u64) as usize;
            let b = c.pattern.slice(i..i + n);
            Some((Ok::<_, std::io::Error>(b), (off + n as u64, t0, sent + n as u64)))
        }
    });
    r.body(Body::from_stream(stream)).unwrap()
}

async fn server(cfg: Cfg) -> String {
    let app = Router::new().route("/*p", get(serve)).with_state(Arc::new(cfg));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    url
}

fn verify(path: &std::path::Path, size: u64, pat: &Bytes) {
    use std::io::Read;
    let mut f = std::fs::File::open(path).unwrap();
    assert_eq!(f.metadata().unwrap().len(), size, "size");
    let mut buf = vec![0u8; BLOCK];
    let mut off = 0u64;
    while off < size {
        let n = f.read(&mut buf).unwrap();
        assert!(n > 0);
        let mut k = 0;
        while k < n {
            let i = ((off + k as u64) % BLOCK as u64) as usize;
            let m = (BLOCK - i).min(n - k);
            assert!(buf[k..k + m] == pat[i..i + m], "content mismatch near {}", off + k as u64);
            k += m;
        }
        off += n as u64;
    }
}

/// Let the OS finish writing back earlier runs so they don't slow this one.
fn settle() {
    #[cfg(unix)]
    unsafe {
        libc::sync()
    };
    std::thread::sleep(Duration::from_millis(1500));
}

/// Process CPU time (user + system); zero where not measured.
#[cfg(unix)]
fn cpu() -> Duration {
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    let tv = |t: libc::timeval| Duration::new(t.tv_sec as u64, t.tv_usec as u32 * 1000);
    tv(u.ru_utime) + tv(u.ru_stime)
}
#[cfg(not(unix))]
fn cpu() -> Duration {
    Duration::ZERO
}

fn opts(conns: u32) -> DownloadOptions {
    DownloadOptions { connections: conns, save_interval: std::time::Duration::from_secs(std::env::var("SAVE").ok().and_then(|v| v.parse().ok()).unwrap_or(2)), ..Default::default() }
}

async fn one(url: &str, dir: &std::path::Path, name: &str, conns: u32) -> Duration {
    let dest = dir.join(name);
    let _ = std::fs::remove_file(&dest);
    let t = Instant::now();
    download(&format!("{url}/{name}"), &dest, opts(conns)).await.unwrap();
    t.elapsed()
}

fn mibs(bytes: u64, d: Duration) -> f64 {
    bytes as f64 / (1 << 20) as f64 / d.as_secs_f64()
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let want = |s: &str| args.is_empty() || args.iter().any(|a| a == s);
    let dir = std::env::temp_dir().join(format!("ferry-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pat = pattern();

    if want("loopback") {
        let size = 1u64 << 30;
        let url = server(Cfg { size, per_conn_bps: 0, latency: Duration::ZERO, pattern: pat.clone() }).await;
        let mut res: std::collections::BTreeMap<u32, Vec<(Duration, Duration)>> = Default::default();
        for round in 0..3 {
            for conns in [1u32, 8] {
                settle();
                let cpu0 = cpu();
                let name = format!("loop{conns}-{round}.bin");
                let d = one(&url, &dir, &name, conns).await;
                let c = cpu() - cpu0; // includes the in-process server
                verify(&dir.join(&name), size, &pat);
                let _ = std::fs::remove_file(dir.join(&name));
                res.entry(conns).or_default().push((d, c));
            }
        }
        for (conns, v) in res {
            let mut ds: Vec<_> = v.iter().map(|x| x.0).collect();
            ds.sort();
            let cpu_ms = v.iter().map(|x| x.1.as_secs_f64()).sum::<f64>() / v.len() as f64 * 1e3;
            println!(
                "loopback  1 GiB  conns={conns:<2}  median {:>6.0} ms  {:>6.0} MiB/s   cpu {:>5.0} ms (client+server)",
                ds[1].as_secs_f64() * 1e3,
                mibs(size, ds[1]),
                cpu_ms
            );
        }
    }
    if want("capped") {
        let size = 256u64 << 20;
        let url = server(Cfg { size, per_conn_bps: 8 << 20, latency: Duration::from_millis(30), pattern: pat.clone() }).await;
        for conns in [1, 4, 8, 16] {
            let d = one(&url, &dir, &format!("cap{conns}.bin"), conns).await;
            verify(&dir.join(format!("cap{conns}.bin")), size, &pat);
            let _ = std::fs::remove_file(dir.join(format!("cap{conns}.bin")));
            let ideal = size as f64 / (conns as f64 * (8 << 20) as f64);
            println!(
                "capped    256 MiB conns={conns:<2}  {:>7.0} ms  {:>6.1} MiB/s  (ideal {:>5.0} ms, eff {:>3.0}%)",
                d.as_secs_f64() * 1e3,
                mibs(size, d),
                ideal * 1e3,
                ideal / d.as_secs_f64() * 100.0
            );
        }
    }
    if want("small") {
        let size = 256u64 << 10;
        let url = server(Cfg { size, per_conn_bps: 0, latency: Duration::from_millis(30), pattern: pat.clone() }).await;
        let n = 200;
        let t = Instant::now();
        for i in 0..n {
            one(&url, &dir, &format!("s{i}.bin"), 8).await;
        }
        let d = t.elapsed();
        println!("small     {n} x 256 KiB, 30 ms latency  {:>7.0} ms total  {:>5.1} ms/file", d.as_secs_f64() * 1e3, d.as_secs_f64() * 1e3 / n as f64);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
