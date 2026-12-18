mod common;
use common::*;
use ferry_core::{download, probe, AddRequest, Manager, Settings, Status, Store};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

/// A tiny in-test FTP server: USER/PASS/TYPE/PASV/SIZE/REST/RETR/QUIT.
struct Ftp {
    body: Vec<u8>,
    password: String,
    /// Cut the first RETR's data connection after this many bytes (0 = never).
    drop_first_after: AtomicUsize,
    retrs: AtomicUsize,
    rests: Mutex<Vec<u64>>,
    commands: Mutex<Vec<String>>,
    supports_rest: AtomicBool,
    chunk_delay_ms: AtomicU64,
}

async fn ftp_server(size: usize) -> (u16, Arc<Ftp>) {
    let srv = Arc::new(Ftp {
        body: body_bytes(size),
        password: "pw".into(),
        drop_first_after: AtomicUsize::new(0),
        retrs: AtomicUsize::new(0),
        rests: Default::default(),
        commands: Default::default(),
        supports_rest: AtomicBool::new(true),
        chunk_delay_ms: AtomicU64::new(0),
    });
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let s = srv.clone();
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = l.accept().await else { break };
            let s = s.clone();
            tokio::spawn(async move {
                let _ = session(sock, s).await;
            });
        }
    });
    (port, srv)
}

async fn session(sock: TcpStream, s: Arc<Ftp>) -> std::io::Result<()> {
    let (rd, mut wr) = sock.into_split();
    let mut rd = BufReader::new(rd);
    wr.write_all(b"220 test ftp\r\n").await?;
    let mut user_ok = false;
    let mut authed = false;
    let mut pasv: Option<TcpListener> = None;
    let mut rest = 0u64;
    let mut line = String::new();
    loop {
        line.clear();
        if rd.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        let cmd = line.trim_end().to_string();
        s.commands.lock().unwrap().push(cmd.clone());
        let (verb, arg) = cmd.split_once(' ').map(|(v, a)| (v.to_ascii_uppercase(), a.to_string())).unwrap_or((cmd.to_ascii_uppercase(), String::new()));
        match verb.as_str() {
            "USER" => {
                user_ok = arg == "alice" || arg == "anonymous";
                wr.write_all(b"331 password please\r\n").await?;
            }
            "PASS" => {
                authed = user_ok && (arg == s.password || arg.contains('@'));
                wr.write_all(if authed { b"230 welcome\r\n" as &[u8] } else { b"530 login incorrect\r\n" }).await?;
            }
            "TYPE" => wr.write_all(b"200 type set\r\n").await?,
            "SIZE" => {
                if !authed || !arg.ends_with("file.bin") {
                    wr.write_all(b"550 no such file\r\n").await?;
                } else {
                    wr.write_all(format!("213 {}\r\n", s.body.len()).as_bytes()).await?;
                }
            }
            "REST" => {
                if s.supports_rest.load(Ordering::SeqCst) {
                    rest = arg.parse().unwrap_or(0);
                    s.rests.lock().unwrap().push(rest);
                    wr.write_all(format!("350 restarting at {rest}\r\n").as_bytes()).await?;
                } else {
                    wr.write_all(b"502 REST not implemented\r\n").await?;
                }
            }
            "PASV" => {
                let l = TcpListener::bind("127.0.0.1:0").await?;
                let p = l.local_addr()?.port();
                pasv = Some(l);
                wr.write_all(format!("227 Entering Passive Mode (127,0,0,1,{},{})\r\n", p >> 8, p & 255).as_bytes()).await?;
            }
            "RETR" => {
                if !authed || !arg.ends_with("file.bin") {
                    wr.write_all(b"550 no such file\r\n").await?;
                    continue;
                }
                let Some(l) = pasv.take() else {
                    wr.write_all(b"425 use PASV first\r\n").await?;
                    continue;
                };
                wr.write_all(b"150 opening data connection\r\n").await?;
                let (mut data, _) = l.accept().await?;
                let n = s.retrs.fetch_add(1, Ordering::SeqCst);
                let cut = s.drop_first_after.load(Ordering::SeqCst);
                let start = (rest as usize).min(s.body.len());
                rest = 0;
                let mut end = s.body.len();
                let dropping = n == 0 && cut > 0;
                if dropping {
                    end = (start + cut).min(end);
                }
                let delay = s.chunk_delay_ms.load(Ordering::SeqCst);
                for chunk in s.body[start..end].chunks(16 * 1024) {
                    data.write_all(chunk).await?;
                    if delay > 0 {
                        tokio::time::sleep(Duration::from_millis(delay)).await;
                    }
                }
                drop(data);
                if dropping {
                    wr.write_all(b"426 connection closed; transfer aborted\r\n").await?;
                } else {
                    wr.write_all(b"226 transfer complete\r\n").await?;
                }
            }
            "QUIT" => {
                wr.write_all(b"221 bye\r\n").await?;
                return Ok(());
            }
            _ => wr.write_all(b"502 not implemented\r\n").await?,
        }
    }
}

fn url(port: u16) -> String {
    format!("ftp://alice:pw@127.0.0.1:{port}/pub/file.bin")
}

#[tokio::test]
async fn ftp_download_with_credentials_from_the_url() {
    let (port, srv) = ftp_server(300 * 1024).await;
    let dest = tempdir().join("file.bin");
    let seen = Arc::new(AtomicU64::new(0));
    let s2 = seen.clone();
    let opts = ferry_core::DownloadOptions { on_progress: Some(Arc::new(move |p| s2.store(p.downloaded, Ordering::SeqCst))), ..fast() };
    download(&url(port), &dest, opts).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body);
    assert_eq!(seen.load(Ordering::SeqCst), 300 * 1024);
    assert!(!dest.with_file_name("file.bin.ferry").exists());
    let cmds = srv.commands.lock().unwrap().clone();
    assert!(cmds.contains(&"USER alice".to_string()) && cmds.iter().any(|c| c == "QUIT"), "{cmds:?}");
    assert!(cmds.iter().any(|c| c.starts_with("TYPE I")), "binary mode: {cmds:?}");
}

#[tokio::test]
async fn anonymous_login_and_netoptions_credentials() {
    let (port, srv) = ftp_server(10 * 1024).await;
    let dir = tempdir();
    // no credentials anywhere: anonymous (the server accepts user "anonymous" with an e-mail-like password)
    download(&format!("ftp://127.0.0.1:{port}/pub/file.bin"), &dir.join("a.bin"), fast()).await.unwrap();
    assert!(srv.commands.lock().unwrap().contains(&"USER anonymous".to_string()));
    // credentials from the site login
    let opts = ferry_core::DownloadOptions { net: ferry_core::NetOptions { basic_auth: Some(("alice".into(), "pw".into())), ..Default::default() }, ..fast() };
    download(&format!("ftp://127.0.0.1:{port}/pub/file.bin"), &dir.join("b.bin"), opts).await.unwrap();
    assert_eq!(std::fs::read(dir.join("b.bin")).unwrap(), srv.body);
}

#[tokio::test]
async fn wrong_password_and_missing_file_are_errors() {
    let (port, _srv) = ftp_server(1024).await;
    let dir = tempdir();
    let e = download(&format!("ftp://alice:nope@127.0.0.1:{port}/pub/file.bin"), &dir.join("x"), fast()).await.unwrap_err();
    assert!(e.to_string().to_lowercase().contains("login") || e.to_string().contains("530"), "{e}");
    let e = download(&format!("ftp://alice:pw@127.0.0.1:{port}/pub/missing.bin"), &dir.join("y"), fast()).await.unwrap_err();
    assert!(e.to_string().contains("550") || e.to_string().to_lowercase().contains("no such"), "{e}");
    assert!(!dir.join("x").exists() && !dir.join("y").exists());
}

#[tokio::test]
async fn dropped_data_connection_resumes_with_rest() {
    let (port, srv) = ftp_server(400 * 1024).await;
    srv.drop_first_after.store(150 * 1024, Ordering::SeqCst);
    let dest = tempdir().join("file.bin");
    download(&url(port), &dest, fast()).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body);
    let rests = srv.rests.lock().unwrap().clone();
    assert_eq!(rests.len(), 1, "{rests:?}");
    assert!(rests[0] > 0 && rests[0] <= 150 * 1024, "{rests:?}");
    assert_eq!(srv.retrs.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn cancel_keeps_the_partial_file_and_a_later_call_resumes_it() {
    let (port, srv) = ftp_server(600 * 1024).await;
    srv.chunk_delay_ms.store(15, Ordering::SeqCst);
    let dest = tempdir().join("file.bin");
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let task = tokio::spawn({
        let (u, d) = (url(port), dest.clone());
        async move { download(&u, &d, ferry_core::DownloadOptions { cancel: c2, ..fast() }).await }
    });
    tokio::time::sleep(Duration::from_millis(250)).await;
    cancel.store(true, Ordering::SeqCst);
    let e = task.await.unwrap().unwrap_err();
    assert!(matches!(e, ferry_core::Error::Cancelled), "{e}");
    let part = dest.with_file_name("file.bin.ferry");
    let have = std::fs::metadata(&part).unwrap().len();
    assert!(have > 0 && have < 600 * 1024, "{have}");

    srv.chunk_delay_ms.store(0, Ordering::SeqCst);
    download(&url(port), &dest, fast()).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body);
    assert!(srv.rests.lock().unwrap().iter().any(|r| *r > 0));
}

#[tokio::test]
async fn server_without_rest_restarts_from_the_beginning() {
    let (port, srv) = ftp_server(200 * 1024).await;
    srv.drop_first_after.store(50 * 1024, Ordering::SeqCst);
    srv.supports_rest.store(false, Ordering::SeqCst);
    let dest = tempdir().join("file.bin");
    download(&url(port), &dest, fast()).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body);
}

#[tokio::test]
async fn probe_reads_size_and_name() {
    let (port, _srv) = ftp_server(12_345).await;
    let info = probe(&reqwest::Client::new(), &url(port), &Default::default()).await.unwrap();
    assert_eq!((info.size, info.file_name.as_str()), (Some(12_345), "file.bin"));
}

#[tokio::test]
async fn ftps_is_refused_clearly() {
    let e = download("ftps://h/file.bin", &tempdir().join("f"), fast()).await.unwrap_err();
    assert!(e.to_string().to_lowercase().contains("ftps"), "{e}");
}

#[tokio::test]
async fn manager_downloads_ftp_urls() {
    let (port, srv) = ftp_server(80 * 1024).await;
    let dir = tempdir();
    let m = Manager::with_store(Store::open_memory().await.unwrap(), Settings { download_dir: dir.clone(), ..Default::default() }).await.unwrap();
    let id = m.add(AddRequest { url: url(port), start: true, ..Default::default() }).await.unwrap();
    for _ in 0..200 {
        if m.store().get(id).await.unwrap().status == Status::Completed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let d = m.store().get(id).await.unwrap();
    assert_eq!(d.status, Status::Completed, "{d:?}");
    assert_eq!(d.file_name, "file.bin");
    assert!(std::fs::read(&d.save_path).unwrap() == srv.body);
}
