use ferry_core::external::{AddExternal, ExternalJob, ExternalProgress, ExternalRunner};
use ferry_core::{Error, Manager, Settings, Status, Store};
use futures_util::future::BoxFuture;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

fn tempdir() -> PathBuf {
    use std::sync::atomic::AtomicU64;
    static N: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!("fext-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&p).unwrap();
    p
}

async fn mgr(dir: &std::path::Path) -> Manager {
    let s = Settings { download_dir: dir.to_path_buf(), ..Default::default() };
    Manager::with_store(Store::open_memory().await.unwrap(), s).await.unwrap()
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

/// Writes `<dir>/<opts>.mp4` (opts carries the real title) after reporting progress.
struct Fake {
    fail: bool,
    slow: bool,
}

impl ExternalRunner for Fake {
    fn run(&self, job: ExternalJob) -> BoxFuture<'static, ferry_core::Result<PathBuf>> {
        let (fail, slow) = (self.fail, self.slow);
        Box::pin(async move {
            (job.progress)(ExternalProgress { downloaded: 50, total: Some(100), speed_bps: 10 });
            if slow {
                for _ in 0..200 {
                    if job.cancel.load(Ordering::SeqCst) {
                        return Err(Error::Cancelled);
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
            if fail {
                return Err(Error::External("boom".into()));
            }
            let p = job.dir.join(format!("{}.mp4", job.opts.as_deref().unwrap_or("x")));
            std::fs::write(&p, vec![7u8; 1234]).unwrap();
            Ok(p)
        })
    }
}

fn add(opts: &str) -> AddExternal {
    AddExternal {
        kind: "fake".into(),
        url: "https://example.test/watch?v=1".into(),
        file_name: "placeholder.mp4".into(),
        opts: Some(opts.into()),
        start: true,
        ..Default::default()
    }
}

#[tokio::test]
async fn external_download_completes_and_row_points_at_the_real_file() {
    let dir = tempdir();
    let m = mgr(&dir).await;
    m.register_runner("fake", Arc::new(Fake { fail: false, slow: false }));
    let mut rx = m.subscribe();
    let id = m.add_external(add("Real Title")).await.unwrap();
    wait_for(&m, id, Status::Completed).await;
    let d = m.store().get(id).await.unwrap();
    assert_eq!(d.file_name, "Real Title.mp4");
    assert_eq!(d.save_path, dir.join("Video").join("Real Title.mp4").to_string_lossy());
    assert_eq!((d.size, d.downloaded), (Some(1234), 1234));
    assert!(d.category_id.is_some());
    let mut saw_progress = false;
    while let Ok(e) = rx.try_recv() {
        if let ferry_core::Event::Progress { id: i, downloaded: 50, total: Some(100), .. } = e {
            saw_progress = i == id;
        }
    }
    assert!(saw_progress);
    assert_eq!(m.store().kind(id).await.unwrap().0, "fake");
}

#[tokio::test]
async fn external_failure_and_missing_runner_mark_failed() {
    let dir = tempdir();
    let m = mgr(&dir).await;
    m.register_runner("fake", Arc::new(Fake { fail: true, slow: false }));
    let id = m.add_external(add("t")).await.unwrap();
    wait_for(&m, id, Status::Failed).await;
    assert!(m.store().get(id).await.unwrap().error.unwrap().contains("boom"));
    let id2 = m.add_external(AddExternal { kind: "nope".into(), ..add("t") }).await.unwrap();
    wait_for(&m, id2, Status::Failed).await;
    assert!(m.store().get(id2).await.unwrap().error.unwrap().contains("nope"));
}

#[tokio::test]
async fn external_download_can_be_paused_and_resumed() {
    let dir = tempdir();
    let m = mgr(&dir).await;
    m.register_runner("fake", Arc::new(Fake { fail: false, slow: true }));
    let id = m.add_external(add("slow")).await.unwrap();
    wait_for(&m, id, Status::Downloading).await;
    m.pause(id).await.unwrap();
    wait_for(&m, id, Status::Paused).await;
    m.resume(id).await.unwrap();
    wait_for(&m, id, Status::Completed).await;
}

#[tokio::test]
async fn external_downloads_added_later_do_not_start() {
    let dir = tempdir();
    let m = mgr(&dir).await;
    m.register_runner("fake", Arc::new(Fake { fail: false, slow: false }));
    let id = m.add_external(AddExternal { start: false, ..add("later") }).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(m.store().get(id).await.unwrap().status, Status::Paused);
}
