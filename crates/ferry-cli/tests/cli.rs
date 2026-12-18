use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Arc;
use std::time::Duration;

fn body() -> Vec<u8> {
    (0..600_000u32).map(|i| (i.wrapping_mul(131) >> 3) as u8).collect()
}

async fn serve(State(b): State<Arc<Vec<u8>>>, h: HeaderMap) -> Response {
    let total = b.len();
    let r = h.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|v| {
        let (a, e) = v.strip_prefix("bytes=")?.split_once('-')?;
        Some((a.parse::<usize>().ok()?, e.parse::<usize>().ok()?))
    });
    let base = Response::builder().header(header::ACCEPT_RANGES, "bytes").header(header::ETAG, "\"e\"");
    match r {
        Some((a, e)) => {
            let e = e.min(total - 1);
            base.status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_RANGE, format!("bytes {a}-{e}/{total}"))
                .header(header::CONTENT_LENGTH, e - a + 1)
                .body(Body::from(b[a..=e].to_vec()))
                .unwrap()
        }
        None => base.header(header::CONTENT_LENGTH, total).body(Body::from(b.to_vec())).unwrap(),
    }
}

async fn http() -> String {
    let app = Router::new().route("/file.bin", get(serve)).with_state(Arc::new(body()));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/file.bin", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    url
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fcli-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ferry(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ferry")).arg("--data-dir").arg(dir).args(args).output().unwrap()
}

async fn ferry_async(dir: &Path, args: &[&str]) -> Output {
    let (d, a): (PathBuf, Vec<String>) = (dir.to_path_buf(), args.iter().map(|s| s.to_string()).collect());
    tokio::task::spawn_blocking(move || {
        let refs: Vec<&str> = a.iter().map(String::as_str).collect();
        ferry(&d, &refs)
    })
    .await
    .unwrap()
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

async fn start_daemon(dir: &Path, dl: &Path) -> Daemon {
    std::fs::write(dir.join("settings.toml"), format!("download_dir = {:?}\n", dl.to_string_lossy())).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_ferry"))
        .arg("--data-dir")
        .arg(dir)
        .arg("daemon")
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let d = Daemon(child);
    for _ in 0..100 {
        if ferry_async(dir, &["status"]).await.status.success() {
            return d;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("daemon did not come up");
}

async fn wait_status(dir: &Path, id: i64, want: &str) -> serde_json::Value {
    for _ in 0..200 {
        let o = ferry_async(dir, &["list", "--json"]).await;
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        if let Some(d) = v.as_array().unwrap().iter().find(|d| d["id"] == id) {
            if d["status"] == want {
                return d.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("download {id} never became {want}");
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_work_end_to_end() {
    let url = http().await;
    let (dir, dl) = (tmp("e2e"), tmp("e2e-dl"));
    let mut d = start_daemon(&dir, &dl).await;

    // add + complete
    let o = ferry_async(&dir, &["add", &url, "--name", "a.zip", "--limit", "10M", "--connections", "4"]).await;
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(text(&o).contains("added #1"));
    let done = wait_status(&dir, 1, "completed").await;
    assert_eq!(std::fs::read(done["save_path"].as_str().unwrap()).unwrap(), body());
    assert!(done["save_path"].as_str().unwrap().contains("Compressed")); // categorised by extension

    // add later -> paused, then resume
    ferry_async(&dir, &["add", &url, "--name", "b.bin", "--later"]).await;
    wait_status(&dir, 2, "paused").await;
    assert!(ferry_async(&dir, &["resume", "2"]).await.status.success());
    wait_status(&dir, 2, "completed").await;

    // human table
    let t = text(&ferry_async(&dir, &["list"]).await);
    assert!(t.contains("a.zip") && t.contains("completed") && t.contains("100%"), "{t}");

    // checksum failure surfaces as failed with an error
    ferry_async(&dir, &["add", &url, "--name", "c.bin", "--checksum", "sha256:00"]).await;
    let failed = wait_status(&dir, 3, "failed").await;
    assert!(failed["error"].as_str().unwrap().contains("checksum"));

    // global limit, pause --all, refresh, remove
    assert!(ferry_async(&dir, &["limit", "1M"]).await.status.success());
    assert!(ferry_async(&dir, &["pause", "--all"]).await.status.success());
    assert!(ferry_async(&dir, &["refresh", "3", &url]).await.status.success());
    assert!(ferry_async(&dir, &["remove", "1", "--delete-files"]).await.status.success());
    assert!(!Path::new(done["save_path"].as_str().unwrap()).exists());

    // bad input is rejected client-side
    assert!(!ferry_async(&dir, &["add", &url, "--limit", "fast"]).await.status.success());
    assert!(!ferry_async(&dir, &["pause"]).await.status.success());

    // stop ends the daemon process
    assert!(ferry_async(&dir, &["stop"]).await.status.success());
    for _ in 0..100 {
        if d.0.try_wait().unwrap().is_some() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("daemon did not exit after `ferry stop`");
}

#[test]
fn without_daemon_commands_explain_how_to_start_it() {
    let dir = tmp("nodaemon");
    let o = ferry(&dir, &["list"]);
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("ferry daemon"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_resume_after_daemon_restart() {
    let url = http().await;
    let (dir, dl) = (tmp("restart"), tmp("restart-dl"));
    {
        let d = start_daemon(&dir, &dl).await;
        ferry_async(&dir, &["add", &url, "--name", "r.bin", "--later"]).await;
        wait_status(&dir, 1, "paused").await;
        drop(d); // kill the daemon: not a clean shutdown
    }
    // the db keeps the row; a fresh daemon sees it
    let _d2 = start_daemon(&dir, &dl).await;
    let v = wait_status(&dir, 1, "paused").await;
    assert_eq!(v["file_name"], "r.bin");
    ferry_async(&dir, &["resume", "1"]).await;
    let done = wait_status(&dir, 1, "completed").await;
    assert_eq!(std::fs::read(done["save_path"].as_str().unwrap()).unwrap(), body());
}

#[tokio::test(flavor = "multi_thread")]
async fn second_daemon_refuses_to_start_and_leaves_the_first_alone() {
    let (dir, dl) = (tmp("twice"), tmp("twice-dl"));
    let _d = start_daemon(&dir, &dl).await;
    let o = Command::new(env!("CARGO_BIN_EXE_ferry")).arg("--data-dir").arg(&dir).arg("daemon").output().unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("already running"), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(ferry(&dir, &["status"]).status.success()); // first daemon still serving
}

#[tokio::test(flavor = "multi_thread")]
async fn relative_dir_is_resolved_against_the_cli_working_directory() {
    let url = http().await;
    let (dir, dl, cwd) = (tmp("rel"), tmp("rel-dl"), tmp("rel-cwd"));
    let _d = start_daemon(&dir, &dl).await;
    let (d2, u2, c2) = (dir.clone(), url.clone(), cwd.clone());
    let o = tokio::task::spawn_blocking(move || {
        Command::new(env!("CARGO_BIN_EXE_ferry"))
            .current_dir(&c2)
            .arg("--data-dir")
            .arg(&d2)
            .args(["add", &u2, "--dir", "saved", "--name", "x.bin"])
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = wait_status(&dir, 1, "completed").await;
    let saved = v["save_path"].as_str().unwrap().to_owned();
    // Compare the tail: Windows temp dirs can appear as 8.3 short names (RUNNER~1) or \\?\ paths.
    let tail = std::path::Path::new(cwd.file_name().unwrap()).join("saved").join("x.bin");
    assert!(std::path::Path::new(&saved).ends_with(&tail), "{saved} vs {}", tail.display());
}

#[tokio::test(flavor = "multi_thread")]
async fn pattern_import_and_export() {
    let url = http().await;
    let (dir, dl) = (tmp("batch"), tmp("batch-dl"));
    let _d = start_daemon(&dir, &dl).await;

    let o = ferry_async(&dir, &["add", "--pattern", &format!("{url}?p=[1-3]"), "--later"]).await;
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(text(&o).contains("added 3"), "{}", text(&o));

    let list = dl.join("urls.txt");
    std::fs::write(&list, format!("# comment\n{url}?i=1\nhttp://127.0.0.1:1/bad\n")).unwrap();
    let o = ferry_async(&dir, &["import", list.to_str().unwrap(), "--later"]).await;
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(text(&o).contains("added 1"), "{}", text(&o));
    assert!(String::from_utf8_lossy(&o.stderr).contains("http://127.0.0.1:1/bad"));

    let out = dl.join("out.txt");
    let o = ferry_async(&dir, &["export", out.to_str().unwrap()]).await;
    assert!(o.status.success());
    let exported = std::fs::read_to_string(&out).unwrap();
    assert_eq!(exported.lines().count(), 4, "{exported}");
    // export to stdout
    assert_eq!(text(&ferry_async(&dir, &["export"]).await), exported);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn youtube_downloads_run_through_a_fake_yt_dlp() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, dl, tools) = (tmp("yt"), tmp("yt-dl"), tmp("yt-tools"));
    let script = |name: &str, body: &str| {
        let p = tools.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    };
    let yt = script(
        "yt-dlp",
        r#"case "$1" in
  -J) echo '{"id":"v1","title":"Clip","formats":[{"format_id":"137","ext":"mp4","vcodec":"avc1","acodec":"none","height":1080,"fps":30,"tbr":4000,"filesize":1000000},{"format_id":"140","ext":"m4a","vcodec":"none","acodec":"mp4a.40.2","abr":129,"filesize":100000}]}'; exit 0;;
esac
prev=""; for a in "$@"; do if [ "$prev" = "-o" ]; then out="$a"; fi; prev="$a"; done
file=$(printf '%s' "$out" | sed 's/%(title)s/Clip/; s/%(ext)s/mp3/')
echo "ferry-progress:10:100:NA:5:1"
head -c 2048 /dev/zero > "$file"
echo "ferry-file:$file""#,
    );
    let deno = script("deno", "echo 'deno 2.1.4'");
    std::fs::write(dir.join("settings.toml"), format!("download_dir = {:?}\n", dl.to_string_lossy())).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_ferry"))
        .arg("--data-dir")
        .arg(&dir)
        .arg("daemon")
        .env("FERRY_YT_DLP", &yt)
        .env("FERRY_DENO", &deno)
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _d = Daemon(child);
    for _ in 0..100 {
        if ferry_async(&dir, &["status"]).await.status.success() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let o = ferry_async(&dir, &["yt", "https://www.youtube.com/watch?v=v1", "--info"]).await;
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let info: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(info["video"][0]["label"], "1080p");

    let o = ferry_async(&dir, &["yt", "https://www.youtube.com/watch?v=v1", "--format", "mp3-320"]).await;
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stderr).contains("Creative Commons"), "terms notice shown");
    let done = wait_status(&dir, 1, "completed").await;
    assert!(done["save_path"].as_str().unwrap().ends_with("Music/Clip.mp3"), "{done}");

    let o = ferry_async(&dir, &["yt", "https://www.youtube.com/watch?v=v1", "--format", "weird"]).await;
    assert!(!o.status.success());
}

#[tokio::test(flavor = "multi_thread")]
async fn grab_previews_and_adds() {
    let file_url = http().await;
    let html = format!(r#"<html><a href="{file_url}">get</a> <a href="/other.pdf">pdf</a> <a href="/sub/">sub</a></html>"#);
    let app = Router::new()
        .route("/", get(move || async move { ([(header::CONTENT_TYPE, "text/html")], html) }))
        .route("/sub/", get(|| async { ([(header::CONTENT_TYPE, "text/html")], r#"<a href="/deep.bin">d</a>"#) }));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let site = format!("http://{}/", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });

    let (dir, dl) = (tmp("grab"), tmp("grab-dl"));
    let _d = start_daemon(&dir, &dl).await;
    let o = ferry_async(&dir, &["grab", &site, "--depth", "0", "--ext", "bin,pdf"]).await;
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = text(&o);
    assert!(out.contains("file.bin") && out.contains("other.pdf"), "{out}");
    assert!(!out.contains("deep.bin"), "depth 0 does not enter /sub/: {out}");
    assert!(String::from_utf8_lossy(&o.stderr).contains("2 file(s)"), "{}", String::from_utf8_lossy(&o.stderr));
    // nothing was added by a preview
    assert_eq!(text(&ferry_async(&dir, &["list", "--json"]).await).trim(), "[]");

    let o = ferry_async(&dir, &["grab", &site, "--depth", "1", "--ext", "bin", "--add"]).await;
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    wait_status(&dir, 1, "completed").await;
}

#[test]
fn completions_are_generated_without_a_daemon() {
    let dir = tmp("compl");
    let o = ferry(&dir, &["completions", "bash"]);
    assert!(o.status.success());
    let s = text(&o);
    assert!(s.contains("ferry") && s.contains("import") && s.contains("grab"), "{}", &s[..s.len().min(200)]);
    assert!(!ferry(&dir, &["completions", "klingon"]).status.success());
}

#[tokio::test(flavor = "multi_thread")]
async fn list_can_filter_by_status() {
    let url = http().await;
    let (dir, dl) = (tmp("filter"), tmp("filter-dl"));
    let _d = start_daemon(&dir, &dl).await;
    ferry_async(&dir, &["add", &url, "--name", "a.bin", "--later"]).await;
    ferry_async(&dir, &["add", &url, "--name", "b.bin"]).await;
    wait_status(&dir, 2, "completed").await;
    let json = |args: Vec<&str>| {
        let dir = dir.clone();
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        async move {
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let o = ferry_async(&dir, &refs).await;
            (o.status.success(), serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
        }
    };
    let (ok, v) = json(vec!["list", "--json", "--status", "paused"]).await;
    assert!(ok);
    assert_eq!(v.unwrap().as_array().unwrap().len(), 1);
    let (_, v) = json(vec!["list", "--json", "--status", "completed"]).await;
    assert_eq!(v.unwrap()[0]["file_name"], "b.bin");
    let (ok, _) = json(vec!["list", "--status", "sleeping"]).await;
    assert!(!ok);
}
