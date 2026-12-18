//! yt-dlp command lines, built from plan.md's format-choices table.
use crate::progress::PROGRESS_TEMPLATE;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// What the user picks in the quality picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Choice {
    /// MP4, best streams (AV1/VP9 above 1080p) remuxed.
    #[default]
    Mp4Best,
    /// MP4, H.264 + AAC, plays on anything.
    Mp4Compatible,
    /// MP4 no taller than this.
    Mp4Height(u32),
    /// MP3, best VBR.
    Mp3Best,
    /// MP3, 320 kbps.
    Mp3_320,
    /// Best audio as YouTube serves it (M4A or Opus), no conversion.
    AudioOriginal,
}

impl Choice {
    pub fn as_str(&self) -> String {
        match self {
            Choice::Mp4Best => "mp4-best".into(),
            Choice::Mp4Compatible => "mp4-compatible".into(),
            Choice::Mp4Height(h) => format!("mp4-{h}"),
            Choice::Mp3Best => "mp3-best".into(),
            Choice::Mp3_320 => "mp3-320".into(),
            Choice::AudioOriginal => "audio-original".into(),
        }
    }

    pub fn parse(s: &str) -> Result<Choice> {
        Ok(match s {
            "mp4-best" | "mp4" => Choice::Mp4Best,
            "mp4-compatible" => Choice::Mp4Compatible,
            "mp3-best" | "mp3" => Choice::Mp3Best,
            "mp3-320" => Choice::Mp3_320,
            "audio-original" | "audio" => Choice::AudioOriginal,
            other => match other.strip_prefix("mp4-").and_then(|h| h.trim_end_matches('p').parse::<u32>().ok()).filter(|h| *h > 0) {
                Some(h) => Choice::Mp4Height(h),
                None => {
                    return Err(Error::Invalid(format!(
                        "unknown format {other:?}; use mp4-best, mp4-compatible, mp4-<height>, mp3-best, mp3-320 or audio-original"
                    )))
                }
            },
        })
    }

    pub fn is_audio(&self) -> bool {
        matches!(self, Choice::Mp3Best | Choice::Mp3_320 | Choice::AudioOriginal)
    }

    /// Extension of the finished file (used for the placeholder name and category).
    pub fn extension(&self) -> &'static str {
        match self {
            Choice::Mp3Best | Choice::Mp3_320 => "mp3",
            Choice::AudioOriginal => "m4a",
            _ => "mp4",
        }
    }
}

impl Serialize for Choice {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.as_str())
    }
}
impl<'de> Deserialize<'de> for Choice {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Choice::parse(&s).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubMode {
    /// Embed in the MP4.
    Embed,
    /// Save next to the video as `.srt`.
    Srt,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subtitles {
    pub langs: Vec<String>,
    pub mode: SubMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub choice: Choice,
    pub subtitles: Option<Subtitles>,
    /// Browser name for `--cookies-from-browser` (age-restricted / members-only videos).
    pub cookies_from_browser: Option<String>,
    /// Put in front of the file name, e.g. `03 - ` for playlist order.
    pub filename_prefix: Option<String>,
    /// Parallel fragments (`-N`).
    pub connections: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self { choice: Choice::default(), subtitles: None, cookies_from_browser: None, filename_prefix: None, connections: 8 }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tools {
    pub ffmpeg: Option<PathBuf>,
    pub deno: Option<PathBuf>,
}

/// Arguments for `yt-dlp -J`: title, thumbnail, chapters and the full format list
/// (playlists come back flat, so listing them is fast).
pub fn info_args(url: &str, cookies_from_browser: Option<&str>) -> Vec<String> {
    let mut a: Vec<String> = ["-J", "--no-warnings", "--flat-playlist"].map(String::from).to_vec();
    if let Some(b) = cookies_from_browser {
        a.extend(["--cookies-from-browser".into(), b.into()]);
    }
    a.extend(["--".into(), url.into()]);
    a
}

/// Arguments to download one video (playlists are expanded into one job per item).
pub fn build_args(url: &str, dir: &Path, o: &Options, tools: &Tools) -> Vec<String> {
    let s = |x: &str| x.to_owned();
    let mut a = vec![s("-N"), o.connections.max(1).to_string()];
    match o.choice {
        Choice::Mp4Best => a.extend([s("-f"), s("bv*+ba[ext=m4a]/bv*+ba/b"), s("--merge-output-format"), s("mp4")]),
        Choice::Mp4Compatible => a.extend([s("-S"), s("vcodec:h264,res,acodec:aac"), s("--merge-output-format"), s("mp4")]),
        Choice::Mp4Height(h) => a.extend([
            s("-f"),
            format!("bv*[height<={h}]+ba[ext=m4a]/bv*[height<={h}]+ba/b[height<={h}]"),
            s("--merge-output-format"),
            s("mp4"),
        ]),
        Choice::Mp3Best => a.extend([s("-x"), s("--audio-format"), s("mp3"), s("--audio-quality"), s("0")]),
        Choice::Mp3_320 => a.extend([s("-x"), s("--audio-format"), s("mp3"), s("--audio-quality"), s("320K")]),
        Choice::AudioOriginal => a.extend([s("-f"), s("ba"), s("-x")]),
    }
    // original audio may be Opus, which cannot carry an embedded thumbnail
    if o.choice != Choice::AudioOriginal {
        a.extend([s("--embed-thumbnail"), s("--embed-metadata"), s("--embed-chapters")]);
    }
    if let (Some(sub), false) = (&o.subtitles, o.choice.is_audio()) {
        a.extend([s("--write-subs"), s("--sub-langs"), sub.langs.join(",")]);
        match sub.mode {
            SubMode::Embed => a.push(s("--embed-subs")),
            SubMode::Srt => a.extend([s("--convert-subs"), s("srt")]),
        }
    }
    if let Some(b) = &o.cookies_from_browser {
        a.extend([s("--cookies-from-browser"), b.clone()]);
    }
    if let Some(f) = &tools.ffmpeg {
        a.extend([s("--ffmpeg-location"), f.to_string_lossy().into_owned()]);
    }
    if let Some(d) = &tools.deno {
        a.extend([s("--js-runtimes"), format!("deno:{}", d.display())]);
    }
    let template = format!("{}/{}%(title)s.%(ext)s", dir.display(), o.filename_prefix.as_deref().unwrap_or(""));
    a.extend(
        ["--no-playlist", "--quiet", "--progress", "--newline", "--progress-template", PROGRESS_TEMPLATE, "--print", "after_move:ferry-file:%(filepath)s", "-o"]
            .map(String::from),
    );
    a.extend([template, s("--"), url.to_owned()]);
    a
}
