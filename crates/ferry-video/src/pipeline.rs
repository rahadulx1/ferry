//! HLS and DASH downloads: fetch, concatenate, mux.
use crate::dash::{self, SegmentSource};
use crate::fetch::{fetch_segments, get_text, FetchOptions};
use crate::hls::{self, MediaPlaylist, Playlist, Quality};
use crate::mux::{MuxJob, Muxer};
use crate::{Error, Result};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use url::Url;

fn temp_path(out: &Path, tag: &str, ext: &str) -> PathBuf {
    let name = out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "video".into());
    out.with_file_name(format!("{name}.{tag}.part.{ext}"))
}

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

async fn load_media(client: &reqwest::Client, o: &FetchOptions, url: &Url) -> Result<MediaPlaylist> {
    let text = get_text(client, &o.net, url).await?;
    match hls::parse(url, &text)? {
        Playlist::Media(m) => Ok(m),
        Playlist::Master(_) => Err(Error::Parse("expected a media playlist".into())),
    }
}

async fn run_mux(muxer: &Arc<dyn Muxer>, job: MuxJob) -> Result<()> {
    // ffmpeg blocks; keep it off the async threads
    let m = muxer.clone();
    tokio::task::spawn_blocking(move || m.run(&job)).await.map_err(|e| Error::Mux(format!("muxer task: {e}")))?
}

/// Download one media playlist into a single file (TS or fMP4 byte-concatenation).
async fn grab_media(o: &FetchOptions, m: &MediaPlaylist, out: &Path, tag: &str) -> Result<PathBuf> {
    if !m.ended {
        return Err(Error::Unsupported("live HLS streams are not supported; wait until the stream has ended".into()));
    }
    if m.segments.is_empty() {
        return Err(Error::Parse("playlist has no segments".into()));
    }
    let ext = if m.init.is_some() { "mp4" } else { "ts" };
    let part = temp_path(out, tag, ext);
    fetch_segments(o, m.init.as_ref(), &m.segments, &part).await.inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })?;
    Ok(part)
}

/// What a finished stream download produced.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub output: PathBuf,
    pub segments: usize,
}

/// Download an HLS stream (master or media playlist URL) to `out`.
/// A `.ts` output is the plain concatenation; anything else goes through `muxer`
/// (remux, no re-encoding; a separate audio rendition is merged in).
pub async fn download_hls(url: &str, out: &Path, quality: Quality, muxer: &Arc<dyn Muxer>, o: &FetchOptions) -> Result<Report> {
    let base = Url::parse(url).map_err(|e| Error::Parse(format!("bad URL: {e}")))?;
    let client = o.client()?;
    let text = get_text(&client, &o.net, &base).await?;
    let (media_url, audio_url) = match hls::parse(&base, &text)? {
        Playlist::Master(vs) => {
            let v = hls::select(&vs, quality).ok_or_else(|| Error::Parse("no variants".into()))?;
            (v.url.clone(), v.audio_url.clone())
        }
        Playlist::Media(_) => (base.clone(), None),
    };
    let media = load_media(&client, o, &media_url).await?;
    let video_part = grab_media(o, &media, out, "v").await?;
    let mut parts = vec![video_part.clone()];
    let result = async {
        if let Some(au) = &audio_url {
            let audio = load_media(&client, o, au).await?;
            let audio_part = grab_media(o, &audio, out, "a").await?;
            parts.push(audio_part.clone());
            run_mux(muxer, MuxJob::Merge { video: video_part.clone(), audio: audio_part, output: out.to_owned() }).await
        } else if ext_of(out) == if media.init.is_some() { "mp4" } else { "ts" } {
            std::fs::rename(&video_part, out)?;
            parts.clear();
            Ok(())
        } else {
            // the muxer picks input format from the extension, so name the part honestly
            run_mux(muxer, MuxJob::Remux { input: video_part.clone(), output: out.to_owned() }).await
        }
    }
    .await;
    for p in parts {
        let _ = std::fs::remove_file(p);
    }
    result?;
    Ok(Report { output: out.to_owned(), segments: media.segments.len() })
}

/// Download one DASH video and one audio representation and merge them into `out`.
/// Either side may be omitted for audio-only / video-only manifests.
pub async fn download_dash(
    manifest: &dash::Manifest,
    video: Option<&dash::Representation>,
    audio: Option<&dash::Representation>,
    out: &Path,
    muxer: &Arc<dyn Muxer>,
    o: &FetchOptions,
) -> Result<Report> {
    if video.is_none() && audio.is_none() {
        return Err(Error::Unsupported("no representation selected".into()));
    }
    if manifest.dynamic {
        return Err(Error::Unsupported("live DASH streams are not supported".into()));
    }
    let mut parts = Vec::new();
    let mut count = 0;
    let result = async {
        for (rep, tag) in [(video, "v"), (audio, "a")] {
            let Some(rep) = rep else { continue };
            let part = temp_path(out, tag, "mp4");
            parts.push(part.clone());
            match &rep.source {
                SegmentSource::Single(u) => {
                    let opts = ferry_core::DownloadOptions {
                        net: o.net.clone(),
                        client: o.client.clone(),
                        global_limiter: o.limiter.clone(),
                        cancel: o.cancel.clone(),
                        ..Default::default()
                    };
                    ferry_core::download(u.as_str(), &part, opts).await?;
                    count += 1;
                }
                SegmentSource::Segments { init, media } => {
                    let seg = |u: &Url, seq: u64| hls::Segment { url: u.clone(), duration: 0.0, byte_range: None, key: None, sequence: seq };
                    let init = init.as_ref().map(|u| seg(u, 0));
                    let segs: Vec<_> = media.iter().enumerate().map(|(i, u)| seg(u, i as u64)).collect();
                    fetch_segments(o, init.as_ref(), &segs, &part).await?;
                    count += segs.len();
                }
                SegmentSource::Unsupported(why) => return Err(Error::Unsupported(why.clone())),
            }
        }
        match (video, audio) {
            (Some(_), Some(_)) => {
                run_mux(muxer, MuxJob::Merge { video: parts[0].clone(), audio: parts[1].clone(), output: out.to_owned() }).await
            }
            _ => run_mux(muxer, MuxJob::Remux { input: parts[0].clone(), output: out.to_owned() }).await,
        }
    }
    .await;
    for p in parts {
        let _ = std::fs::remove_file(p);
    }
    result?;
    Ok(Report { output: out.to_owned(), segments: count })
}
