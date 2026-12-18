use aes::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
use axum::extract::{Path as AxPath, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use ferry_video::dash;
use ferry_video::hls::{self, Playlist, Quality};
use ferry_video::{download_dash, download_hls, Error, FetchOptions, MuxJob, Muxer, RecordingMuxer};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use url::Url;

type Files = Arc<HashMap<String, Vec<u8>>>;

async fn serve_file(State(f): State<Files>, AxPath(name): AxPath<String>) -> Result<Vec<u8>, StatusCode> {
    f.get(&name).cloned().ok_or(StatusCode::NOT_FOUND)
}

async fn server(files: Vec<(&str, Vec<u8>)>) -> String {
    let map: HashMap<_, _> = files.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let app = Router::new().route("/*name", get(serve_file)).with_state(Arc::new(map));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    base
}

fn tmp() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!("fvideo-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn bytes(seed: u8, n: usize) -> Vec<u8> {
    (0..n).map(|i| (i as u8).wrapping_mul(7).wrapping_add(seed)).collect()
}

fn media(extra_head: &str, segs: &[&str], end: bool) -> String {
    let mut s = format!("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:0\n{extra_head}");
    for seg in segs {
        s += &format!("#EXTINF:4.0,\n{seg}\n");
    }
    if end {
        s += "#EXT-X-ENDLIST\n";
    }
    s
}

fn muxer() -> Arc<RecordingMuxer> {
    Arc::new(RecordingMuxer::default())
}

// ---------- HLS parsing ----------

#[test]
fn master_playlist_yields_variants_with_resolution_and_bandwidth() {
    let text = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,CODECS=\"avc1.4d401e,mp4a.40.2\"\nlow/index.m3u8\n\
                #EXT-X-STREAM-INF:BANDWIDTH=2800000,RESOLUTION=1280x720,FRAME-RATE=29.97\nhttp://cdn.example/hi/index.m3u8\n";
    let base = Url::parse("http://h/a/master.m3u8").unwrap();
    let Playlist::Master(v) = hls::parse(&base, text).unwrap() else { panic!() };
    assert_eq!(v.len(), 2);
    assert_eq!(v[0].url.as_str(), "http://h/a/low/index.m3u8");
    assert_eq!((v[0].bandwidth, v[0].resolution), (800000, Some((640, 360))));
    assert_eq!(v[0].codecs.as_deref(), Some("avc1.4d401e,mp4a.40.2"));
    assert_eq!(v[1].url.as_str(), "http://cdn.example/hi/index.m3u8");
    assert_eq!(v[1].frame_rate, Some(29.97));
    assert_eq!(hls::select(&v, Quality::Best).unwrap().bandwidth, 2800000);
    assert_eq!(hls::select(&v, Quality::Worst).unwrap().bandwidth, 800000);
    assert_eq!(hls::select(&v, Quality::Height(480)).unwrap().bandwidth, 800000);
    assert_eq!(hls::select(&v, Quality::Height(100)).unwrap().bandwidth, 800000);
}

#[test]
fn media_playlist_yields_segments_keys_and_default_iv() {
    let text = media("#EXT-X-KEY:METHOD=AES-128,URI=\"k.key\"\n", &["a.ts", "b.ts"], true)
        .replace("#EXT-X-MEDIA-SEQUENCE:0", "#EXT-X-MEDIA-SEQUENCE:7");
    let base = Url::parse("http://h/p/v.m3u8").unwrap();
    let Playlist::Media(m) = hls::parse(&base, &text).unwrap() else { panic!() };
    assert!(m.ended);
    assert_eq!(m.segments.len(), 2);
    assert_eq!(m.segments[1].url.as_str(), "http://h/p/b.ts");
    assert_eq!(m.segments[1].sequence, 8);
    let k = m.segments[1].key.as_ref().unwrap(); // the key carries forward
    assert_eq!(k.uri.as_str(), "http://h/p/k.key");
    assert!(k.iv.is_none());
    assert_eq!(m.duration(), 8.0);
}

#[test]
fn live_playlist_is_flagged_not_ended() {
    let base = Url::parse("http://h/v.m3u8").unwrap();
    let Playlist::Media(m) = hls::parse(&base, &media("", &["a.ts"], false)).unwrap() else { panic!() };
    assert!(!m.ended);
}

#[test]
fn drm_protected_hls_is_refused_with_a_clear_error() {
    let base = Url::parse("http://h/v.m3u8").unwrap();
    for key in [
        "#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://x\",KEYFORMAT=\"com.apple.streamingkeydelivery\",KEYFORMATVERSIONS=\"1\"",
        "#EXT-X-KEY:METHOD=SAMPLE-AES-CTR,URI=\"data:text/plain;base64,AAAA\",KEYFORMAT=\"urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed\"",
        "#EXT-X-KEY:METHOD=AES-128,URI=\"x\",KEYFORMAT=\"com.microsoft.playready\"",
        "#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"k\"",
        "#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES,URI=\"k\",KEYFORMAT=\"identity\"",
    ] {
        let text = media(&format!("{key}\n"), &["a.ts"], true);
        match hls::parse(&base, &text) {
            Err(Error::Drm(m)) => assert!(!m.is_empty()),
            other => panic!("{key}: {other:?}"),
        }
    }
    let e = hls::parse(&base, &media("#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"k\"\n", &["a.ts"], true)).unwrap_err();
    assert!(e.to_string().contains("DRM"), "{e}");
    // plain AES-128 with the identity key format is fine
    assert!(hls::parse(&base, &media("#EXT-X-KEY:METHOD=AES-128,URI=\"k\",KEYFORMAT=\"identity\"\n", &["a.ts"], true)).is_ok());
}

// ---------- HLS download ----------

#[tokio::test]
async fn hls_master_downloads_best_variant_to_ts_without_ffmpeg() {
    let (s0, s1, s2) = (bytes(1, 5000), bytes(2, 7000), bytes(3, 100));
    let base = server(vec![
        ("master.m3u8", b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=100,RESOLUTION=320x180\nlow.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=900,RESOLUTION=1280x720\nhigh.m3u8\n".to_vec()),
        ("low.m3u8", media("", &["l0.ts"], true).into_bytes()),
        ("high.m3u8", media("", &["s0.ts", "s1.ts", "s2.ts"], true).into_bytes()),
        ("l0.ts", bytes(9, 10)),
        ("s0.ts", s0.clone()),
        ("s1.ts", s1.clone()),
        ("s2.ts", s2.clone()),
    ])
    .await;
    let out = tmp().join("v.ts");
    let m = muxer();
    let mm: Arc<dyn Muxer> = m.clone();
    let progress = Arc::new(std::sync::Mutex::new(Vec::new()));
    let p2 = progress.clone();
    let opts = FetchOptions { concurrency: 3, on_progress: Some(Arc::new(move |p| p2.lock().unwrap().push(p.segments_done))), ..Default::default() };
    let r = download_hls(&format!("{base}/master.m3u8"), &out, Quality::Best, &mm, &opts).await.unwrap();
    assert_eq!(r.segments, 3);
    assert_eq!(std::fs::read(&out).unwrap(), [s0, s1, s2].concat());
    assert!(m.jobs.lock().unwrap().is_empty(), "a .ts output needs no muxer");
    assert_eq!(*progress.lock().unwrap().last().unwrap(), 3);
    assert!(!std::fs::read_dir(out.parent().unwrap()).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains("part")));
}

#[tokio::test]
async fn hls_to_mp4_remuxes_through_the_muxer() {
    let base = server(vec![("v.m3u8", media("", &["a.ts", "b.ts"], true).into_bytes()), ("a.ts", bytes(1, 300)), ("b.ts", bytes(2, 300))]).await;
    let out = tmp().join("clip.mp4");
    let m = muxer();
    let mm: Arc<dyn Muxer> = m.clone();
    download_hls(&format!("{base}/v.m3u8"), &out, Quality::Best, &mm, &FetchOptions::default()).await.unwrap();
    let jobs = m.jobs.lock().unwrap();
    assert_eq!(jobs.len(), 1);
    let MuxJob::Remux { input, output } = &jobs[0] else { panic!("{:?}", jobs[0]) };
    assert!(input.to_string_lossy().ends_with(".part.ts"));
    assert_eq!(output, &out);
    let a = jobs[0].args();
    assert_eq!(
        a,
        ["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i", &input.to_string_lossy(), "-c", "copy", "-bsf:a", "aac_adtstoasc", &out.to_string_lossy()]
    );
    assert_eq!(std::fs::read(&out).unwrap().len(), 600);
}

#[tokio::test]
async fn aes128_segments_are_decrypted_with_explicit_and_sequence_ivs() {
    let key = [7u8; 16];
    let plain0 = bytes(1, 1000);
    let plain1 = bytes(2, 777);
    let iv0 = [3u8; 16];
    let mut iv1 = [0u8; 16];
    iv1[15] = 1; // media sequence 1
    let enc = |p: &[u8], iv: &[u8; 16]| cbc::Encryptor::<aes::Aes128>::new(&key.into(), iv.into()).encrypt_padded_vec_mut::<Pkcs7>(p);
    let text = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\",IV=0x{}\n#EXTINF:4,\ne0.ts\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXTINF:4,\ne1.ts\n#EXT-X-ENDLIST\n",
        iv0.iter().map(|b| format!("{b:02x}")).collect::<String>()
    );
    let base = server(vec![("e.m3u8", text.into_bytes()), ("key.bin", key.to_vec()), ("e0.ts", enc(&plain0, &iv0)), ("e1.ts", enc(&plain1, &iv1))]).await;
    let out = tmp().join("e.ts");
    let mm: Arc<dyn Muxer> = muxer();
    download_hls(&format!("{base}/e.m3u8"), &out, Quality::Best, &mm, &FetchOptions::default()).await.unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), [plain0, plain1].concat());
}

#[tokio::test]
async fn separate_audio_rendition_is_merged() {
    let master = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"en\",DEFAULT=YES,URI=\"audio.m3u8\"\n\
                  #EXT-X-STREAM-INF:BANDWIDTH=900,RESOLUTION=1280x720,AUDIO=\"aud\"\nvideo.m3u8\n";
    let base = server(vec![
        ("m.m3u8", master.as_bytes().to_vec()),
        ("video.m3u8", media("", &["v0.ts"], true).into_bytes()),
        ("audio.m3u8", media("", &["a0.ts"], true).into_bytes()),
        ("v0.ts", vec![1; 50]),
        ("a0.ts", vec![2; 20]),
    ])
    .await;
    let out = tmp().join("o.mp4");
    let m = muxer();
    let mm: Arc<dyn Muxer> = m.clone();
    download_hls(&format!("{base}/m.m3u8"), &out, Quality::Best, &mm, &FetchOptions::default()).await.unwrap();
    let jobs = m.jobs.lock().unwrap();
    let MuxJob::Merge { video, audio, .. } = &jobs[0] else { panic!() };
    assert!(video.to_string_lossy().contains(".v.part") && audio.to_string_lossy().contains(".a.part"));
    assert_eq!(std::fs::read(&out).unwrap().len(), 70);
}

#[tokio::test]
async fn live_and_drm_streams_fail_without_writing_output() {
    let base = server(vec![
        ("live.m3u8", media("", &["a.ts"], false).into_bytes()),
        ("drm.m3u8", media("#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"k\"\n", &["a.ts"], true).into_bytes()),
        ("a.ts", vec![0; 10]),
    ])
    .await;
    let dir = tmp();
    let mm: Arc<dyn Muxer> = muxer();
    let o = FetchOptions::default();
    let e = download_hls(&format!("{base}/live.m3u8"), &dir.join("l.ts"), Quality::Best, &mm, &o).await.unwrap_err();
    assert!(matches!(e, Error::Unsupported(_)), "{e}");
    let e = download_hls(&format!("{base}/drm.m3u8"), &dir.join("d.ts"), Quality::Best, &mm, &o).await.unwrap_err();
    assert!(matches!(e, Error::Drm(_)), "{e}");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
}

#[tokio::test]
async fn missing_segment_fails_cleanly_and_removes_partials() {
    let base = server(vec![("v.m3u8", media("", &["a.ts", "gone.ts"], true).into_bytes()), ("a.ts", vec![0; 10])]).await;
    let dir = tmp();
    let mm: Arc<dyn Muxer> = muxer();
    let e = download_hls(&format!("{base}/v.m3u8"), &dir.join("x.ts"), Quality::Best, &mm, &FetchOptions::default()).await.unwrap_err();
    assert!(matches!(e, Error::Status(404, _)), "{e}");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
}

// ---------- DASH ----------

const MPD: &str = r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT12S" minBufferTime="PT2S">
 <Period>
  <AdaptationSet contentType="video" mimeType="video/mp4">
   <Representation id="v720" bandwidth="2000000" width="1280" height="720" codecs="avc1.64001f">
     <BaseURL>video720.mp4</BaseURL><SegmentBase indexRange="0-100"/>
   </Representation>
   <Representation id="v360" bandwidth="500000" width="640" height="360" codecs="avc1.4d401e">
     <BaseURL>video360.mp4</BaseURL><SegmentBase indexRange="0-100"/>
   </Representation>
  </AdaptationSet>
  <AdaptationSet contentType="audio" mimeType="audio/mp4" lang="en">
   <SegmentTemplate timescale="1000" duration="4000" startNumber="1" initialization="a/$RepresentationID$/init.mp4" media="a/$RepresentationID$/seg$Number%03d$.m4s"/>
   <Representation id="aud" bandwidth="128000" codecs="mp4a.40.2"/>
  </AdaptationSet>
 </Period>
</MPD>"#;

#[test]
fn dash_parses_representations_and_template_segments() {
    let base = Url::parse("http://h/d/manifest.mpd").unwrap();
    let m = dash::parse(&base, MPD).unwrap();
    assert!(!m.dynamic);
    assert_eq!(m.representations.len(), 3);
    let v = m.pick_video(None).unwrap();
    assert_eq!((v.id.as_str(), v.height, v.bandwidth), ("v720", Some(720), 2_000_000));
    assert_eq!(m.pick_video(Some(480)).unwrap().id, "v360");
    assert_eq!(v.source, dash::SegmentSource::Single(Url::parse("http://h/d/video720.mp4").unwrap()));
    let a = m.best_audio().unwrap();
    assert_eq!(a.lang.as_deref(), Some("en"));
    let dash::SegmentSource::Segments { init, media } = &a.source else { panic!("{:?}", a.source) };
    assert_eq!(init.as_ref().unwrap().as_str(), "http://h/d/a/aud/init.mp4");
    assert_eq!(media.len(), 3); // 12 s / 4 s
    assert_eq!(media[2].as_str(), "http://h/d/a/aud/seg003.m4s");
}

#[test]
fn dash_timeline_templates() {
    let mpd = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static"><Period><AdaptationSet mimeType="video/mp4">
      <SegmentTemplate timescale="90000" media="$RepresentationID$/$Time$.m4s" initialization="$RepresentationID$/i.mp4">
        <SegmentTimeline><S t="0" d="180000" r="2"/><S d="90000"/></SegmentTimeline></SegmentTemplate>
      <Representation id="r" bandwidth="1" width="10" height="10"/></AdaptationSet></Period></MPD>"#;
    let m = dash::parse(&Url::parse("http://h/m.mpd").unwrap(), mpd).unwrap();
    let dash::SegmentSource::Segments { media, .. } = &m.representations[0].source else { panic!() };
    let names: Vec<_> = media.iter().map(|u| u.path().to_string()).collect();
    assert_eq!(names, ["/r/0.m4s", "/r/180000.m4s", "/r/360000.m4s", "/r/540000.m4s"]);
}

#[test]
fn drm_protected_dash_is_refused() {
    for (scheme, name) in [
        ("urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed", "Widevine"),
        ("urn:uuid:9a04f079-828d-4c1d-ae8a-5a95a2d8b0fc", "PlayReady"),
        ("urn:uuid:94ce86fb-07ff-4f43-adb8-93d2fa968ca2", "FairPlay"),
        ("urn:mpeg:dash:mp4protection:2011", "content protection"),
    ] {
        let mpd = format!(
            r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static"><Period><AdaptationSet mimeType="video/mp4">
            <ContentProtection schemeIdUri="{scheme}" value="cenc"/>
            <Representation id="r" bandwidth="1"><BaseURL>a.mp4</BaseURL></Representation></AdaptationSet></Period></MPD>"#
        );
        match dash::parse(&Url::parse("http://h/m.mpd").unwrap(), &mpd) {
            Err(Error::Drm(m)) => assert!(m.contains(name), "{m}"),
            other => panic!("{scheme}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn dash_video_and_audio_are_downloaded_and_merged() {
    let base = server(vec![
        ("d/manifest.mpd", MPD.as_bytes().to_vec()),
        ("d/video720.mp4", bytes(5, 40_000)),
        ("d/a/aud/init.mp4", vec![1; 10]),
        ("d/a/aud/seg001.m4s", vec![2; 10]),
        ("d/a/aud/seg002.m4s", vec![3; 10]),
        ("d/a/aud/seg003.m4s", vec![4; 10]),
    ])
    .await;
    let url = Url::parse(&format!("{base}/d/manifest.mpd")).unwrap();
    let m = dash::parse(&url, MPD).unwrap();
    let out = tmp().join("dash.mp4");
    let rec = muxer();
    let mm: Arc<dyn Muxer> = rec.clone();
    let r = download_dash(&m, m.pick_video(None), m.best_audio(), &out, &mm, &FetchOptions::default()).await.unwrap();
    assert_eq!(r.segments, 4);
    let jobs = rec.jobs.lock().unwrap();
    let MuxJob::Merge { video, audio, output } = &jobs[0] else { panic!() };
    assert_eq!(output, &out);
    let a = jobs[0].args();
    assert_eq!(&a[5..], ["-i", &video.to_string_lossy(), "-i", &audio.to_string_lossy(), "-map", "0:v:0", "-map", "1:a:0", "-c", "copy", &out.to_string_lossy()]);
    assert_eq!(std::fs::read(&out).unwrap().len(), 40_000 + 40);
}

// ---------- real ffmpeg (skipped when absent) ----------

#[tokio::test]
async fn real_ffmpeg_remuxes_a_generated_stream() {
    let Some(ff) = ferry_video::FfmpegMuxer::locate() else {
        eprintln!("ffmpeg not on PATH: skipping");
        return;
    };
    let dir = tmp();
    let ts = dir.join("src.ts");
    let ok = std::process::Command::new(&ff.bin)
        .args(["-v", "error", "-f", "lavfi", "-i", "testsrc=size=64x64:rate=10:duration=1", "-c:v", "mpeg2video", "-f", "mpegts", "-y"])
        .arg(&ts)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let out = dir.join("o.mp4");
    ff.run(&MuxJob::Remux { input: ts, output: out.clone() }).unwrap();
    assert!(std::fs::metadata(out).unwrap().len() > 0);
}
