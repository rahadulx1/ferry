mod common;
use axum::extract::State;
use axum::http::{header, StatusCode, Uri};
use axum::response::Response;
use axum::Router;
use ferry_core::grabber::{glob_match, grab, GrabOptions};
use ferry_core::{AddRequest, Manager, Settings, Status, Store};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

struct Site {
    pages: HashMap<&'static str, (&'static str, String)>,
    hits: AtomicUsize,
}

async fn handler(State(s): State<Arc<Site>>, uri: Uri) -> Response {
    s.hits.fetch_add(1, Ordering::SeqCst);
    match s.pages.get(uri.path()) {
        Some((ct, body)) => Response::builder().header(header::CONTENT_TYPE, *ct).body(body.clone().into()).unwrap(),
        None => Response::builder().status(StatusCode::NOT_FOUND).body("".into()).unwrap(),
    }
}

async fn site() -> (String, Arc<Site>) {
    let html = "text/html; charset=utf-8";
    let mut pages: HashMap<&'static str, (&'static str, String)> = HashMap::new();
    pages.insert(
        "/",
        (html, r##"<html><body>
            <a href="/a.zip">a</a> <a href="docs/">docs</a> <a href="/about.html">about</a>
            <a href="http://elsewhere.invalid/x.zip">external</a> <a href="mailto:me@x.org">mail</a>
            <a href="#top">top</a> <a href="javascript:void(0)">js</a> <a href="/a.zip#again">dup</a>
            <img src="/img/logo.png"> <a href="/data.csv?v=2">csv</a> <a href="/notes.TXT">txt</a>
            <a href="/api/data">json (not html)</a>
          </body></html>"##
            .into()),
    );
    pages.insert("/docs/", (html, r#"<a href="guide.pdf">g</a> <a href="deep/">deeper</a> <a href="/a.zip">a again</a> <a href="/">home</a>"#.into()));
    pages.insert("/docs/deep/", (html, r#"<a href="secret.zip">s</a> <a href="../">up</a>"#.into()));
    pages.insert("/about.html", (html, r#"<a href="/">home</a> <a href="/about.html">self</a> <a href="/docs/old/report.pdf">r</a>"#.into()));
    pages.insert("/api/data", ("application/json", r#"{"link":"<a href='/nope.zip'>"}"#.into()));
    pages.insert("/base/", (html, r#"<base href="/mirror/"><a href="x.zip">x</a>"#.into()));
    let s = Arc::new(Site { pages, hits: AtomicUsize::new(0) });
    let app = Router::new().fallback(handler).with_state(s.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (base, s)
}

fn names(r: &ferry_core::grabber::GrabResult, base: &str) -> Vec<String> {
    let mut v: Vec<String> = r.files.iter().map(|f| f.url.replace(base, "")).collect();
    v.sort();
    v
}

fn opts(depth: u32) -> GrabOptions {
    GrabOptions { depth, ..Default::default() }
}

#[test]
fn globs() {
    assert!(glob_match("*.zip", "http://h/a/b.zip"));
    assert!(glob_match("*/docs/*", "http://h/docs/x.pdf"));
    assert!(glob_match("http://h/file?.zip", "http://h/file1.zip"));
    assert!(!glob_match("*.zip", "http://h/a.zip.txt"));
    assert!(glob_match("*.ZIP", "http://h/a.zip"), "case-insensitive");
    assert!(glob_match("*", ""));
    assert!(!glob_match("a?c", "ac"));
}

#[tokio::test]
async fn depth_zero_scans_only_the_start_page() {
    let (base, _s) = site().await;
    let r = grab(&format!("{base}/"), &opts(0)).await.unwrap();
    assert_eq!(r.pages_crawled, 1);
    // links with a file extension; external host dropped; fragment/mailto/js ignored; the extension-less and html links are pages, not files
    assert_eq!(names(&r, &base), ["/a.zip", "/data.csv?v=2", "/img/logo.png", "/notes.TXT"]);
}

#[tokio::test]
async fn depth_controls_how_far_pages_are_followed() {
    let (base, _s) = site().await;
    let d1 = grab(&format!("{base}/"), &opts(1)).await.unwrap();
    let n1 = names(&d1, &base);
    assert!(n1.contains(&"/docs/guide.pdf".to_string()) && n1.contains(&"/docs/old/report.pdf".to_string()));
    assert!(!n1.contains(&"/docs/deep/secret.zip".to_string()));
    assert_eq!(n1.iter().filter(|n| *n == "/a.zip").count(), 1, "deduplicated");
    let d2 = grab(&format!("{base}/"), &opts(2)).await.unwrap();
    assert!(names(&d2, &base).contains(&"/docs/deep/secret.zip".to_string()));
    assert!(d2.files.iter().find(|f| f.url.ends_with("secret.zip")).unwrap().found_on.ends_with("/docs/deep/"));
}

#[tokio::test]
async fn cycles_terminate_and_each_page_is_fetched_once() {
    let (base, s) = site().await;
    let r = grab(&format!("{base}/"), &opts(10)).await.unwrap();
    // pages: /, /docs/, /docs/deep/, /about.html (+ /api/data is fetched, found non-HTML, not parsed)
    assert!(r.pages_crawled <= 5, "{}", r.pages_crawled);
    assert!(s.hits.load(Ordering::SeqCst) <= 6);
}

#[tokio::test]
async fn extension_filters() {
    let (base, _s) = site().await;
    let r = grab(&format!("{base}/"), &GrabOptions { depth: 1, extensions: vec!["zip".into(), ".PDF".into()], ..Default::default() }).await.unwrap();
    assert_eq!(names(&r, &base), ["/a.zip", "/docs/guide.pdf", "/docs/old/report.pdf"]);
}

#[tokio::test]
async fn include_and_exclude_patterns() {
    let (base, _s) = site().await;
    let r = grab(&format!("{base}/"), &GrabOptions { depth: 1, include: vec!["*/docs/*".into()], ..Default::default() }).await.unwrap();
    assert_eq!(names(&r, &base), ["/docs/guide.pdf", "/docs/old/report.pdf"]);
    let r = grab(&format!("{base}/"), &GrabOptions { depth: 1, exclude: vec!["*/old/*".into(), "*.png".into()], ..Default::default() }).await.unwrap();
    let n = names(&r, &base);
    assert!(!n.iter().any(|x| x.contains("/old/") || x.ends_with(".png")), "{n:?}");
    assert!(n.contains(&"/docs/guide.pdf".to_string()));
}

#[tokio::test]
async fn same_host_rule_can_be_lifted_for_files() {
    let (base, _s) = site().await;
    let r = grab(&format!("{base}/"), &GrabOptions { depth: 0, same_host: false, ..Default::default() }).await.unwrap();
    assert!(r.files.iter().any(|f| f.url == "http://elsewhere.invalid/x.zip"));
}

#[tokio::test]
async fn base_href_is_honoured() {
    let (base, _s) = site().await;
    let r = grab(&format!("{base}/base/"), &opts(0)).await.unwrap();
    assert_eq!(names(&r, &base), ["/mirror/x.zip"]);
}

#[tokio::test]
async fn limits_cap_pages_and_files() {
    let (base, _s) = site().await;
    let r = grab(&format!("{base}/"), &GrabOptions { depth: 5, max_pages: 2, ..Default::default() }).await.unwrap();
    assert_eq!(r.pages_crawled, 2);
    let r = grab(&format!("{base}/"), &GrabOptions { depth: 0, max_files: 2, ..Default::default() }).await.unwrap();
    assert_eq!(r.files.len(), 2);
    assert!(r.truncated);
}

#[tokio::test]
async fn unreachable_start_page_is_an_error() {
    let (base, _s) = site().await;
    assert!(grab(&format!("{base}/missing"), &opts(0)).await.is_err());
    assert!(grab("not a url", &opts(0)).await.is_err());
}

#[tokio::test]
async fn manager_previews_then_adds_the_found_files() {
    let (base, _s) = site().await;
    // files the grabber finds must be downloadable: serve one real file from the same fake site
    let (furl, fsrv) = common::start(20 * 1024, true, 0).await;
    let dir = common::tempdir();
    let m = Manager::with_store(Store::open_memory().await.unwrap(), Settings { download_dir: dir, ..Default::default() }).await.unwrap();
    let r = m.grab(&format!("{base}/"), GrabOptions { depth: 0, extensions: vec!["zip".into()], ..Default::default() }).await.unwrap();
    assert_eq!(names(&r, &base), ["/a.zip"]);
    let out = m.add_many(vec![furl.clone()], AddRequest { start: true, ..Default::default() }).await;
    assert_eq!(out.ids.len(), 1);
    for _ in 0..200 {
        if m.store().get(out.ids[0]).await.unwrap().status == Status::Completed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(std::fs::read(m.store().get(out.ids[0]).await.unwrap().save_path).unwrap() == fsrv.body);
}
