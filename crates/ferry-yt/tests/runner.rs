#![cfg(unix)]
use ferry_core::{Manager, Settings, Status, Store};
use ferry_yt::args::{Choice, Options};
use ferry_yt::tools::Sidecars;
use ferry_yt::{YtRequest, YtService};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn tmp(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let d = std::env::temp_dir().join(format!("fyr-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

const PLAYLIST: &str = r#"{"_type":"playlist","id":"PL1","title":"PL","entries":[
  {"id":"a","title":"One","url":"https://www.youtube.com/watch?v=a"},
  {"id":"b","title":"Two","url":"https://www.youtube.com/watch?v=b"},
  {"id":"c","title":"Three","url":"https://www.youtube.com/watch?v=c"}]}"#;

const SINGLE: &str = r#"{"id":"abc","title":"Fake Title","formats":[
  {"format_id":"137","ext":"mp4","vcodec":"avc1","acodec":"none","height":1080,"fps":30,"tbr":4000},
  {"format_id":"140","ext":"m4a","vcodec":"none","acodec":"mp4a.40.2","abr":129}]}"#;

/// A fake yt-dlp: canned `-J` output, canned progress, writes the output file, logs its arguments.
fn fake_tools(info: &str) -> (Sidecars, PathBuf) {
    let d = tmp("tools");
    std::fs::write(d.join("info.json"), info).unwrap();
    let yt = d.join("yt-dlp");
    script(
        &yt,
        r#"dir=$(dirname "$0")
{ printf '%s\n' "$@"; echo ---; } >> "$dir/args.log"
case "$1" in
  --version) echo 2026.01.05; exit 0;;
  -J) cat "$dir/info.json"; exit 0;;
esac
mode=$(cat "$dir/mode" 2>/dev/null)
if [ "$mode" = fail ]; then echo "ERROR: [youtube] abc: Sign in to confirm you're not a bot" >&2; exit 1; fi
out=""; prev=""; url=""
for a in "$@"; do if [ "$prev" = "-o" ]; then out="$a"; fi; prev="$a"; url="$a"; done
ext=mp4; case "$*" in *mp3*) ext=mp3;; esac
title="Fake Title"; case "$url" in *watch?v=a) title="One";; *watch?v=b) title="Two";; esac
file=$(printf '%s' "$out" | sed "s/%(title)s/$title/; s/%(ext)s/$ext/")
echo "ferry-progress:1000:4000:NA:2000:2"
echo "ferry-progress:4000:4000:NA:2000:0"
echo "ferry-progress:100:500:NA:100:4"
if [ "$mode" = slow ]; then sleep 30; fi
head -c 4096 /dev/zero > "$file"
echo "ferry-file:$file"
"#,
    );
    let deno = d.join("deno");
    script(&deno, "echo 'deno 2.1.4 (stable)'");
    (Sidecars { yt_dlp: Some(yt), deno: Some(deno), ffmpeg: None }, d)
}

async fn mgr(dir: &Path, svc: &YtService) -> Manager {
    let s = Settings { download_dir: dir.to_path_buf(), ..Default::default() };
    let m = Manager::with_store(Store::open_memory().await.unwrap(), s).await.unwrap();
    m.register_runner(ferry_yt::KIND, svc.runner());
    m
}

async fn wait_for(m: &Manager, id: i64, want: Status) {
    for _ in 0..200 {
        if m.store().get(id).await.unwrap().status == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("never reached {want:?}: {:?}", m.store().get(id).await.unwrap());
}

fn request(url: &str, choice: Choice) -> YtRequest {
    YtRequest { url: url.into(), options: Options { choice, ..Default::default() }, start: true, ..Default::default() }
}

#[tokio::test]
async fn youtube_video_downloads_through_the_manager_with_progress_and_category() {
    let (tools, tdir) = fake_tools(SINGLE);
    let svc = YtService::new(tools);
    let dl = tmp("dl");
    let m = mgr(&dl, &svc).await;
    let mut rx = m.subscribe();
    let ids = svc.add(&m, &request("https://www.youtube.com/watch?v=abc", Choice::Mp4Best)).await.unwrap();
    assert_eq!(ids.len(), 1);
    wait_for(&m, ids[0], Status::Completed).await;
    let d = m.store().get(ids[0]).await.unwrap();
    assert_eq!(d.file_name, "Fake Title.mp4");
    assert_eq!(d.save_path, dl.join("Video").join("Fake Title.mp4").to_string_lossy());
    assert_eq!(d.size, Some(4096));
    let mut seen = vec![];
    while let Ok(e) = rx.try_recv() {
        if let ferry_core::Event::Progress { downloaded, .. } = e {
            seen.push(downloaded);
        }
    }
    assert!(seen.contains(&1000) && seen.contains(&4000) && seen.contains(&4100), "{seen:?}"); // 2nd stream continues the count
    // the download command had the plan's flags
    let log = std::fs::read_to_string(tdir.join("args.log")).unwrap();
    let last = log.split("---\n").filter(|s| !s.trim().is_empty()).last().unwrap();
    let args: Vec<&str> = last.lines().collect();
    assert!(args.windows(2).any(|w| w == ["-N", "8"]), "{args:?}");
    assert!(args.contains(&"--embed-thumbnail") && args.contains(&"--merge-output-format"));
    assert!(args.windows(2).any(|w| w == ["--js-runtimes", &format!("deno:{}", tdir.join("deno").display())]));
    assert_eq!(*args.last().unwrap(), "https://www.youtube.com/watch?v=abc");
}

#[tokio::test]
async fn mp3_goes_to_the_music_folder() {
    let (tools, _t) = fake_tools(SINGLE);
    let svc = YtService::new(tools);
    let dl = tmp("dl");
    let m = mgr(&dl, &svc).await;
    let ids = svc.add(&m, &request("https://www.youtube.com/watch?v=abc", Choice::Mp3_320)).await.unwrap();
    wait_for(&m, ids[0], Status::Completed).await;
    let d = m.store().get(ids[0]).await.unwrap();
    assert!(d.save_path.ends_with("Music/Fake Title.mp3"), "{}", d.save_path);
}

#[tokio::test]
async fn playlist_items_become_numbered_downloads() {
    let (tools, _t) = fake_tools(PLAYLIST);
    let svc = YtService::new(tools);
    let m = mgr(&tmp("dl"), &svc).await;
    let req = YtRequest { items: Some(vec![1, 3]), ..request("https://www.youtube.com/playlist?list=PL", Choice::Mp4Best) };
    let ids = svc.add(&m, &req).await.unwrap();
    assert_eq!(ids.len(), 2);
    for id in &ids {
        wait_for(&m, *id, Status::Completed).await;
    }
    let names: Vec<_> = futures_util::future::join_all(ids.iter().map(|i| m.store().get(*i))).await.into_iter().map(|d| d.unwrap().file_name).collect();
    assert_eq!(names[0], "01 - One.mp4");
    assert!(names[1].starts_with("03 - "), "{names:?}"); // numbered by position in the playlist, not by selection
}

#[tokio::test]
async fn failure_text_is_explained() {
    let (tools, tdir) = fake_tools(SINGLE);
    std::fs::write(tdir.join("mode"), "fail").unwrap();
    let svc = YtService::new(tools);
    let m = mgr(&tmp("dl"), &svc).await;
    let ids = svc.add(&m, &request("https://www.youtube.com/watch?v=abc", Choice::Mp4Best)).await.unwrap();
    wait_for(&m, ids[0], Status::Failed).await;
    let e = m.store().get(ids[0]).await.unwrap().error.unwrap();
    assert!(e.contains("Sign in") && e.contains("cookies"), "{e}");
}

#[tokio::test]
async fn pausing_kills_the_tool_promptly_and_resume_finishes() {
    let (tools, tdir) = fake_tools(SINGLE);
    std::fs::write(tdir.join("mode"), "slow").unwrap();
    let svc = YtService::new(tools);
    let m = mgr(&tmp("dl"), &svc).await;
    let ids = svc.add(&m, &request("https://www.youtube.com/watch?v=abc", Choice::Mp4Best)).await.unwrap();
    wait_for(&m, ids[0], Status::Downloading).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let t = std::time::Instant::now();
    m.pause(ids[0]).await.unwrap();
    wait_for(&m, ids[0], Status::Paused).await;
    assert!(t.elapsed() < Duration::from_secs(5));
    std::fs::write(tdir.join("mode"), "ok").unwrap();
    m.resume(ids[0]).await.unwrap();
    wait_for(&m, ids[0], Status::Completed).await;
}

#[tokio::test]
async fn missing_tools_give_clear_errors_up_front() {
    let svc = YtService::new(Sidecars::default());
    let m = mgr(&tmp("dl"), &svc).await;
    let e = svc.add(&m, &request("https://www.youtube.com/watch?v=abc", Choice::Mp4Best)).await.unwrap_err().to_string();
    assert!(e.contains("yt-dlp") && e.contains("YouTube components"), "{e}");
    // yt-dlp present but Deno missing
    let (mut tools, _t) = fake_tools(SINGLE);
    tools.deno = None;
    let svc = YtService::new(tools);
    let e = svc.add(&m, &request("https://www.youtube.com/watch?v=abc", Choice::Mp4Best)).await.unwrap_err().to_string();
    assert!(e.contains("Deno"), "{e}");
}

#[tokio::test]
async fn info_returns_the_quality_picker_data() {
    let (tools, tdir) = fake_tools(SINGLE);
    let svc = YtService::new(tools);
    let i = svc.info("https://www.youtube.com/watch?v=abc", Some("firefox")).await.unwrap();
    assert_eq!(i.video[0].label, "1080p");
    let log = std::fs::read_to_string(tdir.join("args.log")).unwrap();
    assert!(log.contains("--cookies-from-browser\nfirefox"));
    assert_eq!(svc.installed_version().await.unwrap(), "2026.01.05");
}
