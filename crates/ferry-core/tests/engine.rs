mod common;
use common::*;
use ferry_core::{download, Error};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn multi_segment_download_matches_source() {
    let (url, srv) = start(3 * 1024 * 1024 + 123, true, 0).await;
    let dir = tempdir();
    let dest = dir.join("out.bin");
    download(&url, &dest, fast()).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body, "content mismatch");
    assert!(!dir.join("out.bin.ferry").exists());
    assert!(!dir.join("out.bin.ferry.json").exists());
    assert!(srv.gets.load(Ordering::SeqCst) >= 8, "should use several connections");
}

#[tokio::test]
async fn idle_connections_steal_work_from_slow_segment() {
    let (url, srv) = start(2 * 1024 * 1024, true, 0).await;
    srv.slow_head_ms.store(20, Ordering::SeqCst); // first segment crawls
    let dir = tempdir();
    let dest = dir.join("o.bin");
    let t0 = std::time::Instant::now();
    download(&url, &dest, fast()).await.unwrap();
    let took = t0.elapsed();
    assert!(std::fs::read(&dest).unwrap() == srv.body, "content mismatch");
    // 8 initial connections; stealing opens more on the slow segment's back half
    assert!(srv.gets.load(Ordering::SeqCst) > 8, "gets={}", srv.gets.load(Ordering::SeqCst));
    // unsplit, the first 256KB segment alone would take 16 chunks*20ms=320ms; stealing must beat that comfortably
    assert!(took < Duration::from_millis(300), "took {took:?}");
}

#[tokio::test]
async fn pause_then_resume_completes() {
    let (url, srv) = start(2 * 1024 * 1024, true, 40).await;
    let dir = tempdir();
    let dest = dir.join("r.bin");
    let mut o = fast();
    o.cancel = Arc::new(AtomicBool::new(false));
    let cancel = o.cancel.clone();
    let t = tokio::spawn({
        let (url, dest, o) = (url.clone(), dest.clone(), o.clone());
        async move { download(&url, &dest, o).await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    cancel.store(true, Ordering::SeqCst);
    assert!(matches!(t.await.unwrap(), Err(Error::Cancelled)));
    assert!(dir.join("r.bin.ferry.json").exists());
    let before = srv.gets.load(Ordering::SeqCst);
    let mut o2 = fast();
    o2.cancel = Arc::new(AtomicBool::new(false));
    download(&url, &dest, o2).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body, "content mismatch");
    assert!(srv.gets.load(Ordering::SeqCst) > before);
}

#[tokio::test]
async fn resume_refuses_changed_remote() {
    let (url, srv) = start(1024 * 1024, true, 40).await;
    let dir = tempdir();
    let dest = dir.join("c.bin");
    let o = fast();
    let cancel = o.cancel.clone();
    let t = tokio::spawn({
        let (url, dest) = (url.clone(), dest.clone());
        async move { download(&url, &dest, o).await }
    });
    tokio::time::sleep(Duration::from_millis(150)).await;
    cancel.store(true, Ordering::SeqCst);
    let _ = t.await.unwrap();
    *srv.etag.lock().unwrap() = "\"v2\"".into();
    let r = download(&url, &dest, fast()).await;
    assert!(matches!(r, Err(Error::Changed)), "got {:?}", r.map(|_| ()));
}

#[tokio::test]
async fn transient_errors_are_retried() {
    let (url, srv) = start(512 * 1024, true, 0).await;
    srv.fail_first.store(5, Ordering::SeqCst);
    let dir = tempdir();
    let dest = dir.join("t.bin");
    download(&url, &dest, fast()).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body, "content mismatch");
}

#[tokio::test]
async fn expired_link_403_surfaces_and_keeps_progress() {
    let (url, srv) = start(1024 * 1024, true, 0).await;
    srv.forbid_after.store(2, Ordering::SeqCst);
    let dir = tempdir();
    let dest = dir.join("e.bin");
    let r = download(&url, &dest, fast()).await;
    assert!(matches!(r, Err(Error::Status(403))), "got {:?}", r.map(|_| ()));
    assert!(dir.join("e.bin.ferry.json").exists());
    // link "refreshed": resume finishes
    srv.forbid_after.store(usize::MAX, Ordering::SeqCst);
    download(&url, &dest, fast()).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body, "content mismatch");
}

#[tokio::test]
async fn server_without_ranges_uses_single_stream() {
    let (url, srv) = start(300 * 1024, false, 0).await;
    let dir = tempdir();
    let dest = dir.join("n.bin");
    download(&url, &dest, fast()).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body, "content mismatch");
    assert_eq!(srv.gets.load(Ordering::SeqCst), 1);
}


#[tokio::test]
async fn per_host_cap_limits_concurrent_connections() {
    let (url, srv) = start(1024 * 1024, true, 10).await;
    let dir = tempdir();
    let mut o = fast();
    o.hosts = Some(Arc::new(ferry_core::HostLimits::new(2)));
    download(&url, &dir.join("h.bin"), o).await.unwrap();
    assert!(std::fs::read(dir.join("h.bin")).unwrap() == srv.body);
    let max = srv.max_inflight.load(Ordering::SeqCst);
    assert!(max <= 2, "max concurrent {max}");
    assert!(max >= 1);
}

#[tokio::test]
async fn throttle_503_reduces_host_cap() {
    let (url, srv) = start(256 * 1024, true, 0).await;
    srv.fail_first.store(3, Ordering::SeqCst);
    srv.fail_status.store(503, Ordering::SeqCst);
    let hosts = Arc::new(ferry_core::HostLimits::new(8));
    let mut o = fast();
    o.hosts = Some(hosts.clone());
    download(&url, &tempdir().join("x.bin"), o).await.unwrap();
    let host = url.trim_start_matches("http://").split('/').next().unwrap().to_owned();
    assert!(hosts.cap(&host) < 8, "cap {}", hosts.cap(&host));
}

#[tokio::test]
async fn speed_limit_is_respected() {
    let (url, srv) = start(400 * 1024, true, 0).await;
    let dir = tempdir();
    let mut o = fast();
    o.speed_limit = Some(200 * 1024); // 200 KB/s => ~1.75s after the 0.25s burst
    let t0 = std::time::Instant::now();
    download(&url, &dir.join("l.bin"), o).await.unwrap();
    let took = t0.elapsed();
    assert!(std::fs::read(dir.join("l.bin")).unwrap() == srv.body);
    assert!(took >= Duration::from_millis(1400), "too fast: {took:?}");
    assert!(took <= Duration::from_millis(3500), "too slow: {took:?}");
}

#[tokio::test]
async fn global_limiter_is_shared_across_downloads() {
    let (url, _srv) = start(200 * 1024, true, 0).await;
    let dir = tempdir();
    let g = Arc::new(ferry_core::Limiter::new(200 * 1024));
    let t0 = std::time::Instant::now();
    let mut hs = vec![];
    for i in 0..2 {
        let mut o = fast();
        o.global_limiter = Some(g.clone());
        let (url, d) = (url.clone(), dir.join(format!("g{i}.bin")));
        hs.push(tokio::spawn(async move { download(&url, &d, o).await }));
    }
    for h in hs {
        h.await.unwrap().unwrap();
    }
    // 400KB total at a shared 200KB/s => ~1.75s, not ~0.75s
    assert!(t0.elapsed() >= Duration::from_millis(1400), "{:?}", t0.elapsed());
}

#[tokio::test]
async fn checksum_verified_and_mismatch_rejected() {
    let (url, srv) = start(100 * 1024, true, 0).await;
    let dir = tempdir();
    let good = {
        let p = dir.join("ref");
        std::fs::write(&p, &srv.body).unwrap();
        ferry_core::Checksum::compute(ferry_core::Algo::Sha256, &p).unwrap()
    };
    let mut o = fast();
    o.checksum = Some(ferry_core::Checksum::parse(&format!("sha256:{good}")).unwrap());
    download(&url, &dir.join("ok.bin"), o).await.unwrap();
    let mut o = fast();
    o.checksum = Some(ferry_core::Checksum::parse("sha256:00").unwrap());
    let r = download(&url, &dir.join("bad.bin"), o).await;
    assert!(matches!(r, Err(Error::ChecksumMismatch { .. })));
    assert!(!dir.join("bad.bin").exists() && !dir.join("bad.bin.ferry").exists());
}

#[tokio::test]
async fn request_headers_referrer_cookies_auth_are_sent() {
    let (url, srv) = start(64 * 1024, true, 0).await;
    let mut o = fast();
    o.net.referrer = Some("https://example.org/page".into());
    o.net.cookies = Some("sid=abc".into());
    o.net.basic_auth = Some(("u".into(), "p".into()));
    o.net.user_agent = Some("FerryTest/1".into());
    o.net.headers.push(("X-Extra".into(), "1".into()));
    download(&url, &tempdir().join("n.bin"), o).await.unwrap();
    let seen = srv.seen.lock().unwrap();
    let h = seen.first().unwrap();
    assert_eq!(h.get("referer").unwrap(), "https://example.org/page");
    assert_eq!(h.get("cookie").unwrap(), "sid=abc");
    assert_eq!(h.get("authorization").unwrap(), "Basic dTpw");
    assert_eq!(h.get("user-agent").unwrap(), "FerryTest/1");
    assert_eq!(h.get("x-extra").unwrap(), "1");
}

#[tokio::test]
async fn refuses_when_disk_too_small() {
    let r = ferry_core::download::ensure_space(&std::env::temp_dir().join("x"), u64::MAX);
    assert!(matches!(r, Err(Error::DiskFull { .. })));
}


#[tokio::test]
async fn short_206_replies_are_continued_not_zero_filled() {
    let (url, srv) = start(1024 * 1024, true, 0).await;
    srv.truncate.store(64 * 1024, Ordering::SeqCst); // CDN caps every ranged reply
    let dir = tempdir();
    download(&url, &dir.join("s.bin"), fast()).await.unwrap();
    assert!(std::fs::read(dir.join("s.bin")).unwrap() == srv.body, "file has holes");
}

#[tokio::test]
async fn server_that_ignores_range_falls_back_to_single_stream() {
    let (url, srv) = start(300 * 1024, true, 0).await;
    srv.ignore_range.store(true, Ordering::SeqCst); // HEAD says bytes, GET answers 200
    let dir = tempdir();
    let t0 = std::time::Instant::now();
    download(&url, &dir.join("i.bin"), fast()).await.unwrap();
    assert!(std::fs::read(dir.join("i.bin")).unwrap() == srv.body);
    assert!(t0.elapsed() < Duration::from_secs(3), "should not sit in retry backoff");
}

#[tokio::test]
async fn cancel_is_honoured_during_retry_backoff() {
    let (url, srv) = start(256 * 1024, true, 0).await;
    srv.fail_first.store(1000, Ordering::SeqCst);
    let mut o = fast();
    o.backoff_base = Duration::from_secs(30); // would sleep 30s between tries
    let cancel = o.cancel.clone();
    let dir = tempdir();
    let t = tokio::spawn({
        let (url, d) = (url.clone(), dir.join("b.bin"));
        async move { download(&url, &d, o).await }
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    cancel.store(true, Ordering::SeqCst);
    let r = tokio::time::timeout(Duration::from_secs(2), t).await.expect("pause must not wait out the backoff");
    assert!(matches!(r.unwrap(), Err(Error::Cancelled)));
}

#[tokio::test]
async fn corrupt_state_file_restarts_instead_of_panicking() {
    let (url, srv) = start(200 * 1024, true, 0).await;
    let dir = tempdir();
    let dest = dir.join("k.bin");
    std::fs::write(dir.join("k.bin.ferry"), vec![0u8; 10]).unwrap();
    // overlapping / out-of-range segments, as a duplicated snapshot would leave
    let st = format!(
        r#"{{"url":"{url}","size":{n},"etag":"\"v1\"","last_modified":null,"segments":[{{"start":0,"pos":0,"end":{n}}},{{"start":0,"pos":0,"end":{n}}}]}}"#,
        n = 200 * 1024
    );
    std::fs::write(dir.join("k.bin.ferry.json"), st).unwrap();
    download(&url, &dest, fast()).await.unwrap();
    assert!(std::fs::read(&dest).unwrap() == srv.body);
}

#[tokio::test]
async fn host_backoff_takes_effect_even_when_all_slots_are_busy() {
    let h = ferry_core::HostLimits::new(2);
    let (a, b) = (h.acquire("x").await, h.acquire("x").await); // both slots in use
    h.reduce("x");
    drop(a);
    drop(b);
    // cap is now 1: only one of two acquires may succeed at once
    let p1 = h.acquire("x").await;
    let second = tokio::time::timeout(Duration::from_millis(100), h.acquire("x")).await;
    assert!(second.is_err(), "second connection should wait: cap was reduced");
    drop(p1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloads_sharing_a_host_split_its_connection_cap() {
    // A takes all 4 slots; B arrives later and must get its share within moments,
    // not after one of A's 2 MiB segments finishes (~1.3 s at this pace).
    let (url, srv) = start(8 * 1024 * 1024, true, 10).await;
    let hosts = Arc::new(ferry_core::HostLimits::new(4));
    let dir = tempdir();
    let opts = |h: &Arc<ferry_core::HostLimits>| {
        let mut o = fast();
        o.connections = 4;
        o.hosts = Some(h.clone());
        o
    };
    let a = tokio::spawn({
        let (url, dest, o) = (url.clone(), dir.join("a.bin"), opts(&hosts));
        async move { download(&url, &dest, o).await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let first_byte = Arc::new(std::sync::Mutex::new(None::<std::time::Instant>));
    let mut ob = opts(&hosts);
    ob.on_progress = Some(Arc::new({
        let fb = first_byte.clone();
        move |p: ferry_core::Progress| {
            if p.downloaded > 0 {
                fb.lock().unwrap().get_or_insert_with(std::time::Instant::now);
            }
        }
    }));
    let t0 = std::time::Instant::now();
    let b = tokio::spawn({
        let (url, dest) = (url.clone(), dir.join("b.bin"));
        async move { download(&url, &dest, ob).await }
    });
    // the cap is checked on the client (the server sees dropped connections late)
    let host = url.trim_start_matches("http://").split('/').next().unwrap().to_owned();
    let sampler = tokio::spawn({
        let hosts = hosts.clone();
        async move {
            let mut peak = 0;
            loop {
                peak = peak.max(hosts.in_use(&host));
                if peak > 4 {
                    return peak;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    });
    a.await.unwrap().unwrap();
    b.await.unwrap().unwrap();
    let waited = first_byte.lock().unwrap().expect("B made progress") - t0;
    assert!(waited < Duration::from_millis(700), "B waited {waited:?} for a connection");
    assert!(!sampler.is_finished(), "cap exceeded: {:?}", sampler.await);
    sampler.abort();
    assert!(std::fs::read(dir.join("a.bin")).unwrap() == srv.body);
    assert!(std::fs::read(dir.join("b.bin")).unwrap() == srv.body);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shared_host_cap_is_fully_used_when_it_does_not_divide_evenly() {
    // 3 downloads, cap 8: fair shares are 2 each, but the 2 spare slots must not sit idle.
    let (url, srv) = start(16 * 1024 * 1024, true, 10).await;
    let hosts = Arc::new(ferry_core::HostLimits::new(8));
    let dir = tempdir();
    let mut tasks = vec![];
    for i in 0..3 {
        let mut o = fast();
        o.connections = 8;
        o.hosts = Some(hosts.clone());
        let (url, dest) = (url.clone(), dir.join(format!("{i}.bin")));
        tasks.push(tokio::spawn(async move { download(&url, &dest, o).await }));
    }
    // Counted on the client: the test server only notices a connection the client
    // dropped mid-body (a yield or a steal) a moment later, so its count can lag.
    let host = url.trim_start_matches("http://").split('/').next().unwrap().to_owned();
    tokio::time::sleep(Duration::from_millis(500)).await; // all three running
    let mut peak = 0;
    for _ in 0..20 {
        let n = hosts.in_use(&host);
        assert!(n <= 8, "cap exceeded: {n}");
        peak = peak.max(n);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    for t in tasks {
        t.await.unwrap().unwrap();
    }
    assert_eq!(peak, 8, "steady-state connections {peak}, expected the full cap");
    let _ = srv;
}
