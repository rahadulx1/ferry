use ferry_host::{manifest, native, run};
use ferry_ipc::*;
use futures_util::future::BoxFuture;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

struct Rec(Arc<Mutex<Vec<Request>>>, broadcast::Sender<EventMsg>);
impl Handler for Rec {
    fn handle(&self, req: Request) -> BoxFuture<'static, Response> {
        self.0.lock().unwrap().push(req.clone());
        Box::pin(async move {
            match req {
                Request::Ping => Response::Pong { version: PROTOCOL_VERSION, app_version: "t".into() },
                Request::Add(p) if p.url.is_empty() => Response::Error { message: "empty url".into() },
                Request::Add(_) => Response::Added { id: 5 },
                _ => Response::Ok,
            }
        })
    }
    fn subscribe(&self) -> broadcast::Receiver<EventMsg> {
        self.1.subscribe()
    }
}

fn dir() -> std::path::PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!("fhost-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Feed `msgs` to the host as a browser would; return the decoded replies.
async fn exchange(data_dir: &std::path::Path, msgs: &[&str], launch: impl Fn() -> BoxFuture<'static, ()>) -> Vec<serde_json::Value> {
    let mut input = vec![];
    for m in msgs {
        native::write_message(&mut input, m.as_bytes()).await.unwrap();
    }
    let mut out = vec![];
    run(&input[..], &mut out, data_dir, launch).await.unwrap();
    let mut cur = &out[..];
    let mut replies = vec![];
    while let Some(b) = native::read_message(&mut cur).await.unwrap() {
        replies.push(serde_json::from_slice(&b).unwrap());
    }
    replies
}

#[tokio::test]
async fn relays_add_and_ping_to_the_running_app() {
    let d = dir();
    let seen = Arc::new(Mutex::new(vec![]));
    let _srv = serve(&endpoint_path(&d), Arc::new(Rec(seen.clone(), broadcast::channel(4).0))).await.unwrap();
    let r = exchange(
        &d,
        &[r#"{"cmd":"ping"}"#, r#"{"cmd":"add","url":"http://x/f.zip","referrer":"http://x/","start":true}"#, r#"{"cmd":"add","url":""}"#],
        || Box::pin(async { panic!("app is running; must not launch") }),
    )
    .await;
    assert_eq!(r[0]["type"], "pong");
    assert_eq!(r[1], serde_json::json!({"type":"added","id":5}));
    assert_eq!(r[2], serde_json::json!({"type":"error","message":"empty url"}));
    let got = seen.lock().unwrap();
    assert!(matches!(&got[1], Request::Add(p) if p.referrer.as_deref() == Some("http://x/") && p.start));
}

#[tokio::test]
async fn launches_the_app_when_it_is_not_running() {
    let d = dir();
    let launched = Arc::new(AtomicUsize::new(0));
    let (l2, d2) = (launched.clone(), d.clone());
    let keep = Arc::new(Mutex::new(None));
    let k2 = keep.clone();
    let r = exchange(&d, &[r#"{"cmd":"ping"}"#, r#"{"cmd":"list"}"#], move || {
        let (l, d, k) = (l2.clone(), d2.clone(), k2.clone());
        Box::pin(async move {
            l.fetch_add(1, Ordering::SeqCst);
            let h = serve(&endpoint_path(&d), Arc::new(Rec(Default::default(), broadcast::channel(4).0))).await.unwrap();
            *k.lock().unwrap() = Some(h);
        })
    })
    .await;
    assert_eq!(r[0]["type"], "pong");
    assert_eq!(r[1]["type"], "ok");
    assert_eq!(launched.load(Ordering::SeqCst), 1, "launch once, then reuse the connection");
}

#[tokio::test]
async fn reports_an_error_when_the_app_cannot_be_started() {
    let d = dir();
    // launcher that does nothing; the host gives up after its wait
    let r = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        exchange(&d, &[r#"{"cmd":"ping"}"#], || Box::pin(async {})),
    )
    .await
    .unwrap();
    assert_eq!(r[0]["type"], "error");
    assert!(r[0]["message"].as_str().unwrap().contains("not running"));
}

#[tokio::test]
async fn dangerous_or_malformed_requests_never_reach_the_app() {
    let d = dir();
    let seen = Arc::new(Mutex::new(vec![]));
    let _srv = serve(&endpoint_path(&d), Arc::new(Rec(seen.clone(), broadcast::channel(4).0))).await.unwrap();
    let r = exchange(
        &d,
        &[r#"{"cmd":"shutdown"}"#, r#"{"cmd":"remove","id":1,"delete_files":true}"#, r#"{"cmd":"set_speed_limit","bps":1}"#, "not json", r#"{"cmd":"nope"}"#],
        || Box::pin(async {}),
    )
    .await;
    assert!(r.iter().all(|v| v["type"] == "error"), "{r:?}");
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn framing_uses_native_endian_and_rejects_oversize() {
    let mut buf = vec![];
    native::write_message(&mut buf, b"{}").await.unwrap();
    assert_eq!(&buf[..4], &2u32.to_ne_bytes());
    let mut big = u32::MAX.to_ne_bytes().to_vec();
    big.extend_from_slice(b"x");
    assert!(native::read_message(&mut &big[..]).await.is_err());
    assert!(native::write_message(&mut vec![], &vec![0u8; native::MAX_TO_BROWSER + 1]).await.is_err());
    assert_eq!(native::read_message(&mut &b""[..]).await.unwrap(), None);
}

#[test]
fn manifests_per_browser_family() {
    let host = std::path::Path::new("/opt/ferry/ferry-host");
    let c = manifest::manifest(manifest::Family::Chromium, host, &["abcd".into()]);
    assert_eq!(c["name"], "app.ferry.host");
    assert_eq!(c["allowed_origins"][0], "chrome-extension://abcd/");
    assert!(c.get("allowed_extensions").is_none());
    let f = manifest::manifest(manifest::Family::Firefox, host, &["ferry@ferry.app".into()]);
    assert_eq!(f["allowed_extensions"][0], "ferry@ferry.app");
    assert_eq!(f["type"], "stdio");
}

#[test]
fn install_only_touches_browsers_that_exist() {
    let home = dir();
    // pretend only Firefox and Chrome profiles exist
    let ts = manifest::targets(&home);
    for t in ts.iter().filter(|t| t.browser == "Chrome" || t.browser == "Firefox") {
        std::fs::create_dir_all(t.dir.parent().unwrap()).unwrap();
    }
    let done = manifest::install(&home, std::path::Path::new("/x/ferry-host"), &["id1".into()], &["ff@id".into()]).unwrap();
    assert_eq!(done, vec!["Chrome", "Firefox"]);
    let brave = ts.iter().find(|t| t.browser == "Brave").unwrap();
    assert!(!brave.dir.exists());
    assert_eq!(manifest::uninstall(&home).unwrap(), 2);
    assert_eq!(manifest::uninstall(&home).unwrap(), 0);
}
