mod common;
use axum::extract::State;
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use common::*;
use ferry_core::digest::Challenge;
use ferry_core::{download, probe, NetOptions};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

#[test]
fn rfc_2617_md5_example() {
    let c = Challenge::parse(r#"Digest realm="testrealm@host.com", qop="auth,auth-int", nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093", opaque="5ccc069c403ebaf9f0171e9517f40e41""#).unwrap();
    let h = c.authorization("Mufasa", "Circle Of Life", "GET", "/dir/index.html", 1, "0a4f113b");
    assert!(h.contains(r#"response="6629fae49393a05397450978507c4ef1""#), "{h}");
    assert!(h.starts_with("Digest ") && h.contains(r#"username="Mufasa""#) && h.contains("nc=00000001") && h.contains("qop=auth"));
    assert!(h.contains(r#"opaque="5ccc069c403ebaf9f0171e9517f40e41""#));
}

#[test]
fn rfc_7616_sha256_example() {
    let c = Challenge::parse(r#"Digest realm="http-auth@example.org", qop="auth, auth-int", algorithm=SHA-256, nonce="7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v", opaque="FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS""#).unwrap();
    let h = c.authorization("Mufasa", "Circle of Life", "GET", "/dir/index.html", 1, "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ");
    assert!(h.contains("response=\"753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1\""), "{h}");
    assert!(h.contains("algorithm=SHA-256"));
}

#[test]
fn non_digest_and_unknown_algorithms_are_not_challenges() {
    assert!(Challenge::parse(r#"Basic realm="x""#).is_none());
    assert!(Challenge::parse(r#"Digest realm="x", nonce="n", algorithm=SHA-512-256"#).is_none());
    // the strongest of several offers wins
    let c = Challenge::from_headers(&[r#"Digest realm="x", nonce="n", algorithm=MD5"#, r#"Digest realm="x", nonce="n", algorithm=SHA-256"#]).unwrap();
    assert_eq!(c.algorithm_name(), "SHA-256");
}

fn h256(s: &str) -> String {
    Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}
fn hmd5(s: &str) -> String {
    use md5::Md5;
    Md5::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

struct Auth {
    srv: Arc<Srv>,
    sha256: bool,
    seen_nc: Mutex<HashSet<String>>,
    challenges: std::sync::atomic::AtomicUsize,
}

fn field(h: &str, name: &str) -> Option<String> {
    let start = h.find(&format!("{name}="))? + name.len() + 1;
    let rest = &h[start..];
    Some(match rest.strip_prefix('"') {
        Some(q) => q[..q.find('"')?].to_string(),
        None => rest.split(',').next()?.trim().to_string(),
    })
}

/// An independent verifier: recomputes the digest from the header fields.
async fn guarded(State(a): State<Arc<Auth>>, headers: HeaderMap, method: Method) -> Response {
    let hash = |s: &str| if a.sha256 { h256(s) } else { hmd5(s) };
    let deny = || {
        a.challenges.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let alg = if a.sha256 { "SHA-256" } else { "MD5" };
        Response::builder()
            .status(StatusCode::UNAUTHORIZED)
            .header(header::WWW_AUTHENTICATE, format!(r#"Digest realm="ferry", nonce="abc123nonce", opaque="op", qop="auth", algorithm={alg}"#))
            .body(axum::body::Body::empty())
            .unwrap()
    };
    let Some(auth) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Digest ")) else { return deny() };
    let (user, uri, nc, cnonce, resp) = (field(auth, "username"), field(auth, "uri"), field(auth, "nc"), field(auth, "cnonce"), field(auth, "response"));
    let (Some(user), Some(uri), Some(nc), Some(cnonce), Some(resp)) = (user, uri, nc, cnonce, resp) else { return deny() };
    if user != "alice" || field(auth, "nonce").as_deref() != Some("abc123nonce") || field(auth, "opaque").as_deref() != Some("op") {
        return deny();
    }
    let ha1 = hash("alice:ferry:s3cret");
    let ha2 = hash(&format!("{}:{uri}", method.as_str()));
    let expect = hash(&format!("{ha1}:abc123nonce:{nc}:{cnonce}:auth:{ha2}"));
    if resp != expect || !a.seen_nc.lock().unwrap().insert(nc) {
        return deny(); // wrong password, or a replayed nonce count
    }
    common::serve(State(a.srv.clone()), headers, method).await
}

async fn auth_server(size: usize, sha256: bool) -> (String, Arc<Auth>) {
    let (_url, srv) = start(size, true, 0).await;
    let a = Arc::new(Auth { srv, sha256, seen_nc: Default::default(), challenges: Default::default() });
    let app = Router::new().route("/f.bin", get(guarded).head(guarded)).with_state(a.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/f.bin", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, a)
}

fn net(pass: &str) -> NetOptions {
    NetOptions { basic_auth: Some(("alice".into(), pass.into())), ..Default::default() }
}

#[tokio::test]
async fn downloads_through_a_digest_challenge_md5_and_sha256() {
    for sha in [false, true] {
        let (url, a) = auth_server(300 * 1024, sha).await;
        let dest = tempdir().join("f.bin");
        let opts = ferry_core::DownloadOptions { net: net("s3cret"), connections: 4, ..fast() };
        download(&url, &dest, opts).await.unwrap();
        assert!(std::fs::read(&dest).unwrap() == a.srv.body, "sha256={sha}");
        // challenged once per client session, not once per request
        assert!(a.challenges.load(std::sync::atomic::Ordering::SeqCst) <= 3, "challenges: {}", a.challenges.load(std::sync::atomic::Ordering::SeqCst));
    }
}

#[tokio::test]
async fn probe_answers_the_challenge_and_wrong_password_is_a_401() {
    let (url, _a) = auth_server(10_000, false).await;
    let client = reqwest::Client::new();
    let info = probe(&client, &url, &net("s3cret")).await.unwrap();
    assert_eq!(info.size, Some(10_000));
    let e = probe(&client, &url, &net("wrong")).await.unwrap_err();
    assert!(matches!(e, ferry_core::Error::Status(401)), "{e}");
    // no credentials at all: still a clean 401
    let e = probe(&client, &url, &NetOptions::default()).await.unwrap_err();
    assert!(matches!(e, ferry_core::Error::Status(401)), "{e}");
}
