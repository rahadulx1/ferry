//! `yt-dlp -J` output -> the data the quality picker needs.
use crate::{Error, Result};
use serde::Serialize;
use serde_json::Value;

pub use crate::args::info_args;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Chapter {
    pub title: String,
    pub start: f64,
    pub end: f64,
}

/// One row of the Video (MP4) tab: a real resolution the upload offers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VideoOption {
    pub height: u32,
    /// 60 for anything above 30 fps, else the frame rate when known.
    pub fps: Option<u32>,
    pub hdr: bool,
    /// e.g. `2160p60 HDR`
    pub label: String,
    /// Codec families on offer: `av01`, `vp9`, `avc1`.
    pub codecs: Vec<String>,
    /// H.264 is available at this height (plays everywhere).
    pub h264: bool,
    /// Video-only streams: audio has to be merged in.
    pub needs_merge: bool,
    /// Largest stream at this height plus the best audio, when sizes are known.
    pub approx_size: Option<u64>,
}

/// One row of the Audio (MP3) tab.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AudioOption {
    pub format_id: String,
    pub abr: f64,
    pub codec: String,
    pub ext: String,
    pub approx_size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlaylistEntry {
    /// 1-based position in the playlist.
    pub index: usize,
    pub id: String,
    pub title: String,
    pub url: String,
    pub duration_secs: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VideoInfo {
    pub id: String,
    pub title: String,
    pub uploader: Option<String>,
    pub duration_secs: Option<f64>,
    pub thumbnail: Option<String>,
    pub chapters: Vec<Chapter>,
    pub subtitle_langs: Vec<String>,
    pub auto_caption_langs: Vec<String>,
    pub video: Vec<VideoOption>,
    pub audio: Vec<AudioOption>,
    /// Present for playlists and channels.
    pub playlist: Option<Vec<PlaylistEntry>>,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}
fn f(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(Value::as_f64)
}
fn size(v: &Value) -> Option<u64> {
    f(v, "filesize").or_else(|| f(v, "filesize_approx")).map(|x| x as u64)
}
fn present(v: &Value, k: &str) -> bool {
    matches!(v.get(k).and_then(Value::as_str), Some(c) if c != "none")
}
fn family(codec: &str) -> &'static str {
    let c = codec.to_ascii_lowercase();
    if c.starts_with("av01") || c.starts_with("av1") {
        "av01"
    } else if c.starts_with("vp9") || c.starts_with("vp09") {
        "vp9"
    } else if c.starts_with("avc") || c.starts_with("h264") {
        "avc1"
    } else {
        "other"
    }
}
fn keys(v: &Value, k: &str) -> Vec<String> {
    let mut out: Vec<String> = v.get(k).and_then(Value::as_object).map(|o| o.keys().cloned().collect()).unwrap_or_default();
    out.sort();
    out
}

pub fn parse(json: &str) -> Result<VideoInfo> {
    let v: Value = serde_json::from_str(json).map_err(|e| Error::Parse(e.to_string()))?;
    let id = s(&v, "id").ok_or_else(|| Error::Parse("no id in yt-dlp output".into()))?;
    let title = s(&v, "title").unwrap_or_else(|| id.clone());

    let playlist = (v.get("_type").and_then(Value::as_str) == Some("playlist")).then(|| {
        v.get("entries")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter(|e| e.is_object())
                    .enumerate()
                    .filter_map(|(i, e)| {
                        let eid = s(e, "id")?;
                        Some(PlaylistEntry {
                            index: i + 1,
                            title: s(e, "title").unwrap_or_else(|| eid.clone()),
                            url: s(e, "url").unwrap_or_else(|| format!("https://www.youtube.com/watch?v={eid}")),
                            id: eid,
                            duration_secs: f(e, "duration"),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    });

    let formats: Vec<&Value> = v.get("formats").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default();

    // audio
    let mut audio: Vec<AudioOption> = formats
        .iter()
        .filter(|x| present(x, "acodec") && !present(x, "vcodec"))
        .map(|x| AudioOption {
            format_id: s(x, "format_id").unwrap_or_default(),
            abr: f(x, "abr").or_else(|| f(x, "tbr")).unwrap_or(0.0),
            codec: s(x, "acodec").map(|c| c.split('.').next().unwrap_or("").to_owned()).unwrap_or_default(),
            ext: s(x, "ext").unwrap_or_default(),
            approx_size: size(x),
        })
        .collect();
    audio.sort_by(|a, b| b.abr.total_cmp(&a.abr));
    let best_audio_size = audio.iter().filter_map(|a| a.approx_size).max();

    // video, grouped by (height, fps bucket, hdr)
    #[derive(Default)]
    struct Group {
        codecs: Vec<String>,
        h264: bool,
        merge: bool,
        biggest: Option<u64>,
    }
    let mut groups: Vec<((u32, u32, bool), Group)> = Vec::new();
    for x in formats.iter().filter(|x| present(x, "vcodec")) {
        let Some(h) = f(x, "height").map(|h| h as u32).filter(|h| *h > 0) else { continue };
        let fps = f(x, "fps").map(|r| if r > 30.5 { 60 } else { 30 }).unwrap_or(30);
        let hdr = s(x, "dynamic_range").map(|d| d != "SDR").unwrap_or(false);
        let key = (h, fps, hdr);
        let idx = match groups.iter().position(|(k, _)| *k == key) {
            Some(i) => i,
            None => {
                groups.push((key, Group::default()));
                groups.len() - 1
            }
        };
        let g = &mut groups[idx].1;
        let fam = family(&s(x, "vcodec").unwrap_or_default());
        if fam != "other" && !g.codecs.iter().any(|c| c == fam) {
            g.codecs.push(fam.to_owned());
        }
        g.h264 |= fam == "avc1";
        g.merge |= !present(x, "acodec");
        g.biggest = g.biggest.max(size(x));
    }
    groups.sort_by(|a, b| b.0.cmp(&a.0));
    // a plain-30 row is only worth listing separately from a 60 row; keep both, 60 first
    groups.sort_by(|a, b| (b.0 .0, b.0 .2, b.0 .1).cmp(&(a.0 .0, a.0 .2, a.0 .1)));
    let video = groups
        .into_iter()
        .map(|((height, fps, hdr), g)| {
            let mut label = format!("{height}p");
            if fps > 30 {
                label.push_str(&fps.to_string());
            }
            if hdr {
                label.push_str(" HDR");
            }
            VideoOption {
                height,
                fps: Some(fps),
                hdr,
                label,
                codecs: g.codecs,
                h264: g.h264,
                needs_merge: g.merge,
                approx_size: g.biggest.map(|b| b + if g.merge { best_audio_size.unwrap_or(0) } else { 0 }),
            }
        })
        .collect();

    let chapters = v
        .get("chapters")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|c| Some(Chapter { title: s(c, "title")?, start: f(c, "start_time")?, end: f(c, "end_time").unwrap_or(0.0) }))
                .collect()
        })
        .unwrap_or_default();

    Ok(VideoInfo {
        id,
        title,
        uploader: s(&v, "uploader").or_else(|| s(&v, "channel")),
        duration_secs: f(&v, "duration"),
        thumbnail: s(&v, "thumbnail"),
        chapters,
        subtitle_langs: keys(&v, "subtitles"),
        auto_caption_langs: keys(&v, "automatic_captions"),
        video,
        audio,
        playlist,
    })
}
