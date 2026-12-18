use ferry_yt::args::{build_args, info_args, Choice, Options, SubMode, Subtitles, Tools};
use ferry_yt::info::{self, parse};
use ferry_yt::progress::{parse_line, Line, Tracker};
use std::path::{Path, PathBuf};

const VIDEO_JSON: &str = r#"{
  "id": "abc123", "title": "Test Video", "uploader": "Some Channel", "duration": 212.0,
  "thumbnail": "https://i.ytimg.com/vi/abc123/maxresdefault.jpg",
  "chapters": [{"title": "Intro", "start_time": 0.0, "end_time": 30.0}, {"title": "Main", "start_time": 30.0, "end_time": 212.0}],
  "subtitles": {"en": [{"ext": "vtt"}], "bn": [{"ext": "vtt"}]},
  "automatic_captions": {"en": [{"ext": "vtt"}], "hi": [{"ext": "vtt"}]},
  "formats": [
    {"format_id": "sb0", "ext": "mhtml", "vcodec": "none", "acodec": "none", "format_note": "storyboard"},
    {"format_id": "140", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 129.5, "filesize": 3400000},
    {"format_id": "251", "ext": "webm", "vcodec": "none", "acodec": "opus", "abr": 131.2, "filesize_approx": 3300000},
    {"format_id": "18", "ext": "mp4", "vcodec": "avc1.42001E", "acodec": "mp4a.40.2", "height": 360, "width": 640, "fps": 30, "tbr": 500.0, "filesize": 9000000},
    {"format_id": "137", "ext": "mp4", "vcodec": "avc1.640028", "acodec": "none", "height": 1080, "width": 1920, "fps": 30, "tbr": 4000.0, "filesize": 50000000, "dynamic_range": "SDR"},
    {"format_id": "299", "ext": "mp4", "vcodec": "avc1.64002a", "acodec": "none", "height": 1080, "width": 1920, "fps": 60, "tbr": 6000.0, "filesize": 70000000, "dynamic_range": "SDR"},
    {"format_id": "248", "ext": "webm", "vcodec": "vp9", "acodec": "none", "height": 1080, "width": 1920, "fps": 30, "tbr": 2500.0, "filesize": 30000000},
    {"format_id": "313", "ext": "webm", "vcodec": "vp9", "acodec": "none", "height": 2160, "width": 3840, "fps": 30, "tbr": 14000.0, "filesize": 150000000},
    {"format_id": "401", "ext": "mp4", "vcodec": "av01.0.12M.08", "acodec": "none", "height": 2160, "width": 3840, "fps": 30, "tbr": 9000.0, "filesize": 100000000},
    {"format_id": "337", "ext": "webm", "vcodec": "vp09.02.51.10.01.09.16.09.00", "acodec": "none", "height": 2160, "fps": 60, "tbr": 30000.0, "dynamic_range": "HDR10"}
  ]
}"#;

#[test]
fn video_formats_become_a_quality_picker() {
    let i = parse(VIDEO_JSON).unwrap();
    assert_eq!((i.id.as_str(), i.title.as_str()), ("abc123", "Test Video"));
    assert_eq!(i.uploader.as_deref(), Some("Some Channel"));
    assert_eq!(i.duration_secs, Some(212.0));
    assert_eq!(i.chapters.len(), 2);
    assert_eq!(i.chapters[1].title, "Main");
    assert_eq!(i.subtitle_langs, ["bn", "en"]);
    assert_eq!(i.auto_caption_langs, ["en", "hi"]);
    assert!(i.playlist.is_none());

    let labels: Vec<_> = i.video.iter().map(|v| v.label.as_str()).collect();
    assert_eq!(labels, ["2160p60 HDR", "2160p", "1080p60", "1080p", "360p"]);
    let v2160 = &i.video[1];
    assert_eq!(v2160.height, 2160);
    assert!(v2160.codecs.contains(&"av01".to_string()) && v2160.codecs.contains(&"vp9".to_string()));
    assert!(!v2160.h264, "no H.264 at 2160p, picker warns about codecs");
    assert!(i.video[3].h264);
    assert!(v2160.needs_merge);
    assert!(!i.video[4].needs_merge, "360p is one muxed file");
    // approximate size: the biggest stream at that height plus the best audio
    assert_eq!(v2160.approx_size, Some(150_000_000 + 3_400_000));

    assert_eq!(i.audio.len(), 2);
    assert_eq!(i.audio[0].format_id, "251"); // 131 kbps beats 129.5
    assert_eq!((i.audio[1].ext.as_str(), i.audio[1].codec.as_str()), ("m4a", "mp4a"));
    assert!((i.audio[1].abr - 129.5).abs() < 0.01);
}

#[test]
fn playlists_list_entries_in_order() {
    let j = r#"{"_type":"playlist","id":"PL1","title":"My List","uploader":"U","entries":[
        {"id":"a1","title":"First","url":"https://www.youtube.com/watch?v=a1","duration":10},
        {"id":"b2","title":"Second","duration":20},
        null
    ]}"#;
    let i = parse(j).unwrap();
    let p = i.playlist.unwrap();
    assert_eq!(p.len(), 2);
    assert_eq!((p[0].index, p[0].title.as_str()), (1, "First"));
    assert_eq!(p[1].url, "https://www.youtube.com/watch?v=b2");
    assert_eq!(i.title, "My List");
}

#[test]
fn bad_json_is_an_error() {
    assert!(parse("not json").is_err());
    assert!(parse("{}").is_err());
}

#[test]
fn info_command_line() {
    assert_eq!(info_args("https://y/watch?v=1", None), ["-J", "--no-warnings", "--flat-playlist", "--", "https://y/watch?v=1"]);
    assert_eq!(
        info_args("u", Some("firefox")),
        ["-J", "--no-warnings", "--flat-playlist", "--cookies-from-browser", "firefox", "--", "u"]
    );
    let _ = info::info_args; // re-exported from the info module too
}

fn opts(c: Choice) -> Options {
    Options { choice: c, ..Default::default() }
}

fn tmpl() -> String {
    ferry_yt::progress::PROGRESS_TEMPLATE.to_string()
}

fn common_tail(dir: &str, url: &str) -> Vec<String> {
    [
        "--no-playlist", "--quiet", "--progress", "--newline", "--progress-template", &tmpl(),
        "--print", "after_move:ferry-file:%(filepath)s", "-o", &format!("{dir}/%(title)s.%(ext)s"), "--", url,
    ]
    .map(String::from)
    .to_vec()
}

#[test]
fn mp4_best_arguments_are_exact() {
    let a = build_args("https://y/v", Path::new("/d"), &opts(Choice::Mp4Best), &Tools::default());
    let mut want: Vec<String> = [
        "-N", "8", "-f", "bv*+ba[ext=m4a]/bv*+ba/b", "--merge-output-format", "mp4",
        "--embed-thumbnail", "--embed-metadata", "--embed-chapters",
    ]
    .map(String::from)
    .to_vec();
    want.extend(common_tail("/d", "https://y/v"));
    assert_eq!(a, want);
}

#[test]
fn every_format_choice_uses_the_plans_arguments() {
    let t = Tools::default();
    let d = Path::new("/d");
    let a = build_args("u", d, &opts(Choice::Mp4Compatible), &t);
    assert_eq!(&a[2..6], ["-S", "vcodec:h264,res,acodec:aac", "--merge-output-format", "mp4"]);
    let a = build_args("u", d, &opts(Choice::Mp4Height(1440)), &t);
    assert_eq!(a[2], "-f");
    assert!(a[3].starts_with("bv*[height<=1440]+ba[ext=m4a]"), "{}", a[3]);
    assert!(a[3].ends_with("/b[height<=1440]"), "falls back when there is no m4a audio: {}", a[3]);
    assert_eq!(&a[4..6], ["--merge-output-format", "mp4"]);
    let a = build_args("u", d, &opts(Choice::Mp3Best), &t);
    assert_eq!(&a[2..8], ["-x", "--audio-format", "mp3", "--audio-quality", "0", "--embed-thumbnail"]);
    assert!(a.contains(&"--embed-metadata".to_string()) && a.contains(&"--embed-chapters".to_string()));
    let a = build_args("u", d, &opts(Choice::Mp3_320), &t);
    assert_eq!(&a[2..7], ["-x", "--audio-format", "mp3", "--audio-quality", "320K"]);
    let a = build_args("u", d, &opts(Choice::AudioOriginal), &t);
    assert_eq!(&a[0..5], ["-N", "8", "-f", "ba", "-x"]);
    assert!(!a.contains(&"--embed-thumbnail".to_string()), "opus cannot take an embedded thumbnail");
    assert!(a.iter().all(|x| x != "--audio-format"));
}

#[test]
fn extras_subtitles_cookies_tools_and_prefix() {
    let t = Tools { ffmpeg: Some(PathBuf::from("/bin/ff")), deno: Some(PathBuf::from("/bin/deno")) };
    let o = Options {
        choice: Choice::Mp4Best,
        subtitles: Some(Subtitles { langs: vec!["en".into(), "bn".into()], mode: SubMode::Embed }),
        cookies_from_browser: Some("chrome".into()),
        filename_prefix: Some("003 - ".into()),
        connections: 16,
    };
    let a = build_args("u", Path::new("/d"), &o, &t);
    let has = |w: &[&str]| a.windows(w.len()).any(|x| x == w);
    assert!(has(&["-N", "16"]));
    assert!(has(&["--write-subs", "--sub-langs", "en,bn", "--embed-subs"]));
    assert!(has(&["--cookies-from-browser", "chrome"]));
    assert!(has(&["--ffmpeg-location", "/bin/ff"]));
    assert!(has(&["--js-runtimes", "deno:/bin/deno"]));
    assert!(has(&["-o", "/d/003 - %(title)s.%(ext)s"]));
    assert_eq!(a.last().unwrap(), "u");
    assert_eq!(a[a.len() - 2], "--");

    let srt = Options { subtitles: Some(Subtitles { langs: vec!["en".into()], mode: SubMode::Srt }), ..opts(Choice::Mp4Best) };
    let a = build_args("u", Path::new("/d"), &srt, &Tools::default());
    let has = |w: &[&str]| a.windows(w.len()).any(|x| x == w);
    assert!(has(&["--write-subs", "--sub-langs", "en", "--convert-subs", "srt"]));
    assert!(!a.contains(&"--embed-subs".to_string()));

    let mp3 = Options { subtitles: srt.subtitles.clone(), ..opts(Choice::Mp3Best) };
    assert!(!build_args("u", Path::new("/d"), &mp3, &Tools::default()).contains(&"--write-subs".to_string()));
}

#[test]
fn choices_round_trip_through_strings() {
    for c in [Choice::Mp4Best, Choice::Mp4Compatible, Choice::Mp4Height(720), Choice::Mp3Best, Choice::Mp3_320, Choice::AudioOriginal] {
        assert_eq!(Choice::parse(&c.as_str()).unwrap(), c);
    }
    assert!(Choice::parse("mp4-fast").is_err());
    assert_eq!(Choice::parse("mp4-1080").unwrap(), Choice::Mp4Height(1080));
}

#[test]
fn progress_lines_are_parsed() {
    assert_eq!(
        parse_line("ferry-progress:1048576:5242880:NA:524288.5:8"),
        Line::Progress { downloaded: 1048576, total: Some(5242880), speed_bps: 524288, eta_secs: Some(8) }
    );
    // falls back to the estimated total, tolerates missing speed
    assert_eq!(
        parse_line("ferry-progress:100:NA:2000.0:NA:NA"),
        Line::Progress { downloaded: 100, total: Some(2000), speed_bps: 0, eta_secs: None }
    );
    assert_eq!(parse_line("ferry-progress:100:None:None:None:None"), Line::Progress { downloaded: 100, total: None, speed_bps: 0, eta_secs: None });
    assert_eq!(parse_line("ferry-file:/tmp/x/My Video.mp4"), Line::File(PathBuf::from("/tmp/x/My Video.mp4")));
    assert_eq!(parse_line("ERROR: [youtube] abc: Sign in to confirm"), Line::Error("[youtube] abc: Sign in to confirm".into()));
    assert_eq!(parse_line("[info] whatever"), Line::Other);
    assert_eq!(parse_line(""), Line::Other);
}

#[test]
fn tracker_keeps_progress_monotonic_across_streams() {
    let mut t = Tracker::default();
    assert_eq!(t.update(100, Some(1000)).0, 100);
    assert_eq!(t.update(1000, Some(1000)).0, 1000);
    // the audio stream starts over at a low byte count
    let (done, total) = t.update(50, Some(200));
    assert_eq!(done, 1050);
    assert_eq!(total, Some(1200));
}

#[test]
fn error_messages_get_actionable_hints() {
    use ferry_yt::explain_error;
    assert!(explain_error("ERROR: [youtube] x: Sign in to confirm you're not a bot").contains("cookies"));
    assert!(explain_error("ERROR: Requested format is not available").contains("Update YouTube components"));
    assert!(explain_error("WARNING: n challenge solving failed\nERROR: no JavaScript runtime").contains("Deno"));
    assert!(explain_error("ERROR: Video unavailable").contains("Video unavailable"));
}

#[test]
fn terms_notice_mentions_rights() {
    let t = ferry_yt::TERMS_NOTICE;
    assert!(t.contains("Creative Commons") && t.contains("rights") && t.contains("terms"));
}
