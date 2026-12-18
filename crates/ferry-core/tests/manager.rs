mod common;
use common::*;
use ferry_core::{AddRequest, Event, Manager, Settings, Status, Store};
use std::sync::atomic::Ordering;
use std::time::Duration;

async fn mgr(dir: &std::path::Path) -> Manager {
    let s = Settings { download_dir: dir.to_path_buf(), ..Default::default() };
    Manager::with_store(Store::open_memory().await.unwrap(), s).await.unwrap()
}

async fn wait_for(m: &Manager, id: i64, want: Status) {
    for _ in 0..400 {
        if m.store().get(id).await.unwrap().status == want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("download {id} never reached {want:?}: {:?}", m.store().get(id).await.unwrap());
}

fn req(url: &str) -> AddRequest {
    AddRequest { url: url.into(), start: true, ..Default::default() }
}

#[tokio::test]
async fn add_downloads_into_category_folder() {
    let (url, srv) = start(200 * 1024, true, 0).await;
    let dir = tempdir();
    let m = mgr(&dir).await;
    let id = m.add(AddRequest { file_name: Some("movie.mp4".into()), ..req(&url) }).await.unwrap();
    wait_for(&m, id, Status::Completed).await;
    let d = m.store().get(id).await.unwrap();
    assert_eq!(d.save_path, dir.join("Video").join("movie.mp4").to_string_lossy());
    assert!(std::fs::read(&d.save_path).unwrap() == srv.body);
    assert_eq!(d.downloaded, 200 * 1024);
    assert!(d.finished_at.is_some());
}

#[tokio::test]
async fn duplicate_names_get_a_suffix() {
    let (url, _s) = start(10 * 1024, true, 0).await;
    let dir = tempdir();
    let m = mgr(&dir).await;
    let a = m.add(AddRequest { file_name: Some("a.zip".into()), ..req(&url) }).await.unwrap();
    wait_for(&m, a, Status::Completed).await;
    let b = m.add(AddRequest { file_name: Some("a.zip".into()), ..req(&url) }).await.unwrap();
    wait_for(&m, b, Status::Completed).await;
    assert_eq!(m.store().get(b).await.unwrap().file_name, "a (1).zip");
}

#[tokio::test]
async fn queue_max_parallel_is_enforced() {
    let (url, srv) = start(256 * 1024, true, 20).await;
    let dir = tempdir();
    let m = mgr(&dir).await;
    let mut q = m.store().queues().await.unwrap().remove(0);
    q.max_parallel = 1;
    m.store().update_queue(&q).await.unwrap();
    let mut ids = vec![];
    for i in 0..3 {
        let r = AddRequest { file_name: Some(format!("f{i}.bin")), connections: Some(1), ..req(&url) };
        ids.push(m.add(r).await.unwrap());
    }
    for id in ids {
        wait_for(&m, id, Status::Completed).await;
    }
    assert_eq!(srv.max_inflight.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn pause_and_resume() {
    let (url, srv) = start(1024 * 1024, true, 30).await;
    let dir = tempdir();
    let m = mgr(&dir).await;
    let id = m.add(req(&url)).await.unwrap();
    wait_for(&m, id, Status::Downloading).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    m.pause(id).await.unwrap();
    wait_for(&m, id, Status::Paused).await;
    m.resume(id).await.unwrap();
    wait_for(&m, id, Status::Completed).await;
    let d = m.store().get(id).await.unwrap();
    assert!(std::fs::read(&d.save_path).unwrap() == srv.body);
}

#[tokio::test]
async fn expired_link_fails_then_refresh_resumes() {
    let (url, srv) = start(512 * 1024, true, 0).await;
    srv.forbid_after.store(0, Ordering::SeqCst);
    let dir = tempdir();
    let m = mgr(&dir).await;
    let id = m.add(req(&url)).await.unwrap();
    wait_for(&m, id, Status::Failed).await;
    assert!(m.store().get(id).await.unwrap().error.unwrap().contains("403"));
    srv.forbid_after.store(usize::MAX, Ordering::SeqCst);
    m.refresh_url(id, &url).await.unwrap();
    wait_for(&m, id, Status::Completed).await;
}

#[tokio::test]
async fn crash_recovery_requeues_downloading_rows() {
    let (url, srv) = start(100 * 1024, true, 0).await;
    let dir = tempdir();
    let data = dir.join("data");
    let s = Settings { download_dir: dir.join("dl"), ..Default::default() };
    std::fs::create_dir_all(&data).unwrap();
    s.save(&data.join("settings.toml")).unwrap();
    let id = {
        let m = Manager::open(&data).await.unwrap();
        let id = m.add(AddRequest { url: url.clone(), ..Default::default() }).await.unwrap(); // paused
        m.store().set_status(id, Status::Downloading, None).await.unwrap(); // as left by a crash
        id
    };
    let m2 = Manager::open(&data).await.unwrap();
    wait_for(&m2, id, Status::Completed).await;
    assert!(std::fs::read(m2.store().get(id).await.unwrap().save_path).unwrap() == srv.body);
}

#[tokio::test]
async fn remove_deletes_row_and_files() {
    let (url, _s) = start(20 * 1024, true, 0).await;
    let dir = tempdir();
    let m = mgr(&dir).await;
    let id = m.add(req(&url)).await.unwrap();
    wait_for(&m, id, Status::Completed).await;
    let path = m.store().get(id).await.unwrap().save_path;
    m.remove(id, true).await.unwrap();
    assert!(!std::path::Path::new(&path).exists());
    assert!(m.store().get(id).await.is_err());
}

#[tokio::test]
async fn queue_finished_event_fires_once_drained() {
    let (url, _s) = start(20 * 1024, true, 0).await;
    let m = mgr(&tempdir()).await;
    let mut rx = m.subscribe();
    let id = m.add(req(&url)).await.unwrap();
    wait_for(&m, id, Status::Completed).await;
    let mut seen = false;
    while let Ok(Ok(e)) = tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
        if matches!(e, Event::QueueFinished { queue_id: 1, .. }) {
            seen = true;
            break;
        }
    }
    assert!(seen);
}

#[tokio::test]
async fn bad_checksum_marks_download_failed() {
    let (url, _s) = start(20 * 1024, true, 0).await;
    let m = mgr(&tempdir()).await;
    let id = m.add(AddRequest { checksum: Some("sha256:00".into()), ..req(&url) }).await.unwrap();
    wait_for(&m, id, Status::Failed).await;
    assert!(m.store().get(id).await.unwrap().error.unwrap().contains("checksum"));
}

#[tokio::test]
async fn store_headers_and_site_logins() {
    let s = Store::open_memory().await.unwrap();
    s.seed(&tempdir(), 4).await.unwrap();
    let id = s.add_download("http://h/x", None, "x", "/tmp/x", None, None, 1, None, None).await.unwrap();
    let h = ferry_core::store::SavedHeaders { cookies: Some("a=b".into()), user_agent: None, extra: vec![("X".into(), "1".into())] };
    s.set_headers(id, &h).await.unwrap();
    assert_eq!(s.headers(id).await.unwrap(), h);
    s.set_site_login("*.example.com", "bob").await.unwrap();
    assert_eq!(s.site_login("cdn.example.com").await.unwrap().unwrap().1, "bob");
    assert!(s.site_login("example.org").await.unwrap().is_none());
}

#[test]
fn settings_roundtrip_and_schema_guard() {
    let dir = tempdir();
    let p = dir.join("settings.toml");
    assert_eq!(Settings::load(&p).unwrap().connections, 8); // missing file => defaults
    let s = Settings { connections: 16, speed_limit: 1000, ..Default::default() };
    s.save(&p).unwrap();
    assert_eq!(Settings::load(&p).unwrap(), s);
    std::fs::write(&p, "schema = 99\n").unwrap();
    assert!(Settings::load(&p).is_err());
    std::fs::write(&p, "connections = 3\n").unwrap(); // unversioned file migrates
    let l = Settings::load(&p).unwrap();
    assert_eq!((l.connections, l.schema), (3, ferry_core::settings::CURRENT_SCHEMA));
}

#[test]
fn categories_classify_by_extension() {
    use ferry_core::category::{classify, Category};
    let c = vec![Category { id: 1, name: "Video".into(), extensions: "mp4 mkv".into(), folder: "/v".into() }];
    assert!(classify(&c, "A.MP4").is_some());
    assert!(classify(&c, "a.txt").is_none());
    assert!(classify(&c, "mp4").is_none());
}

#[tokio::test]
async fn paused_downloads_with_the_same_name_get_distinct_paths() {
    let (url, srv) = start(10 * 1024, true, 0).await;
    let (url2, srv2) = start(12 * 1024, true, 0).await;
    let dir = tempdir();
    let m = mgr(&dir).await;
    let a = m.add(AddRequest { file_name: Some("a.zip".into()), url: url.clone(), ..Default::default() }).await.unwrap();
    let b = m.add(AddRequest { file_name: Some("a.zip".into()), url: url2.clone(), ..Default::default() }).await.unwrap();
    let (ra, rb) = (m.store().get(a).await.unwrap(), m.store().get(b).await.unwrap());
    assert_ne!(ra.save_path, rb.save_path);
    m.resume(a).await.unwrap();
    m.resume(b).await.unwrap();
    wait_for(&m, a, Status::Completed).await;
    wait_for(&m, b, Status::Completed).await;
    assert!(std::fs::read(&ra.save_path).unwrap() == srv.body);
    assert!(std::fs::read(&rb.save_path).unwrap() == srv2.body);
}

#[tokio::test]
async fn checksum_and_limits_survive_a_restart() {
    let (url, _s) = start(20 * 1024, true, 0).await;
    let dir = tempdir();
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    Settings { download_dir: dir.join("dl"), ..Default::default() }.save(&data.join("settings.toml")).unwrap();
    let id = {
        let m = Manager::open(&data).await.unwrap();
        m.add(AddRequest { url: url.clone(), checksum: Some("sha256:00".into()), connections: Some(2), ..Default::default() })
            .await
            .unwrap()
    };
    let m2 = Manager::open(&data).await.unwrap();
    m2.resume(id).await.unwrap();
    wait_for(&m2, id, Status::Failed).await; // the bad checksum is still enforced
}

#[tokio::test]
async fn pattern_adds_every_expanded_url_in_order() {
    let (url, _s) = start(8 * 1024, true, 0).await;
    let dir = tempdir();
    let m = mgr(&dir).await;
    let out = m.add_pattern(&format!("{url}?n=[01-03]"), AddRequest { start: true, ..Default::default() }).await.unwrap();
    assert_eq!(out.ids.len(), 3);
    assert!(out.failed.is_empty());
    for id in &out.ids {
        wait_for(&m, *id, Status::Completed).await;
    }
    let urls: Vec<_> = futures_util::future::join_all(out.ids.iter().map(|i| m.store().get(*i))).await.into_iter().map(|r| r.unwrap().url).collect();
    assert!(urls[0].ends_with("?n=01") && urls[2].ends_with("?n=03"));
}

#[tokio::test]
async fn import_reports_failures_and_export_round_trips() {
    let (url, _s) = start(4 * 1024, true, 0).await;
    let dir = tempdir();
    let m = mgr(&dir).await;
    let text = format!("# list\n{url}?a=1\nhttp://127.0.0.1:1/nope\n\n{url}?a=2\n");
    let out = m.import_list(&text, AddRequest::default()).await.unwrap();
    assert_eq!(out.ids.len(), 2);
    assert_eq!(out.failed.len(), 1);
    assert_eq!(out.failed[0].0, "http://127.0.0.1:1/nope");
    let exported = m.export_list().await.unwrap();
    assert_eq!(ferry_core::batch::parse_list(&exported), vec![format!("{url}?a=1"), format!("{url}?a=2")]);
}

use ferry_core::scheduler::{AfterFinish, FakeClock, LocalTime, RecordingActions, Weekday};

fn at(h: u16) -> LocalTime {
    LocalTime { weekday: Weekday::Mon, minutes: h * 60 }
}

async fn set_schedule(m: &Manager, json: Option<&str>, after: &str) {
    let mut q = m.store().queues().await.unwrap().remove(0);
    q.schedule = json.map(str::to_owned);
    q.after_finish = after.into();
    m.store().update_queue(&q).await.unwrap();
}

#[tokio::test]
async fn queue_outside_its_window_does_not_start_then_starts_when_it_opens() {
    let (url, _s) = start(20 * 1024, true, 0).await;
    let m = mgr(&tempdir()).await;
    let clock = FakeClock::new(at(8));
    m.set_clock(clock.clone());
    set_schedule(&m, Some(r#"{"start":"22:00","stop":"23:00"}"#), "none").await;
    let id = m.add(AddRequest { file_name: Some("s.bin".into()), ..req(&url) }).await.unwrap();
    m.schedule_tick().await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(m.store().get(id).await.unwrap().status, Status::Queued);
    clock.set(at(22));
    m.schedule_tick().await.unwrap();
    wait_for(&m, id, Status::Completed).await;
}

#[tokio::test]
async fn running_download_stops_at_stop_time_and_resumes_next_window() {
    let (url, srv) = start(400 * 1024, true, 40).await;
    let m = mgr(&tempdir()).await;
    let clock = FakeClock::new(at(22));
    m.set_clock(clock.clone());
    set_schedule(&m, Some(r#"{"start":"22:00","stop":"23:00"}"#), "none").await;
    let id = m.add(AddRequest { file_name: Some("s.bin".into()), ..req(&url) }).await.unwrap();
    wait_for(&m, id, Status::Downloading).await;
    clock.set(at(23));
    m.schedule_tick().await.unwrap();
    wait_for(&m, id, Status::Queued).await; // waiting for the next window, not paused
    clock.set(at(22));
    m.schedule_tick().await.unwrap();
    wait_for(&m, id, Status::Completed).await;
    let d = m.store().get(id).await.unwrap();
    assert!(std::fs::read(&d.save_path).unwrap() == srv.body);
}

#[tokio::test]
async fn user_pause_is_not_overridden_by_the_scheduler() {
    let (url, _s) = start(400 * 1024, true, 40).await;
    let m = mgr(&tempdir()).await;
    let clock = FakeClock::new(at(22));
    m.set_clock(clock.clone());
    set_schedule(&m, Some(r#"{"start":"22:00","stop":"23:00"}"#), "none").await;
    let id = m.add(AddRequest { file_name: Some("s.bin".into()), ..req(&url) }).await.unwrap();
    wait_for(&m, id, Status::Downloading).await;
    m.pause(id).await.unwrap();
    wait_for(&m, id, Status::Paused).await;
    m.schedule_tick().await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(m.store().get(id).await.unwrap().status, Status::Paused);
}

#[tokio::test]
async fn after_finish_action_runs_once_through_the_injected_handler() {
    let (url, _s) = start(10 * 1024, true, 0).await;
    let m = mgr(&tempdir()).await;
    let rec = std::sync::Arc::new(RecordingActions::default());
    m.set_post_actions(rec.clone());
    set_schedule(&m, None, "command:echo done").await;
    let id = m.add(AddRequest { file_name: Some("a.bin".into()), ..req(&url) }).await.unwrap();
    wait_for(&m, id, Status::Completed).await;
    for _ in 0..100 {
        if !rec.0.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(*rec.0.lock().unwrap(), vec![AfterFinish::Command("echo done".into())]);
}
