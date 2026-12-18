//! Clipboard monitoring: find downloadable links in copied text.
//! The OS clipboard sits behind `ClipboardSource` (real one: `ArboardSource`, feature `clipboard`),
//! so the detection logic runs and is tested without a display.
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    /// A direct file link (archive, document, media file, installer, ...).
    File,
    /// An HLS or DASH playlist.
    Stream,
    /// A YouTube page: open the quality picker instead of downloading directly.
    YouTube,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedUrl {
    pub url: String,
    pub kind: LinkKind,
}

/// Extensions worth offering a download for.
pub const DOWNLOAD_EXTENSIONS: &[&str] = &[
    "zip", "rar", "7z", "gz", "tgz", "tar", "bz2", "xz", "zst", "iso", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "epub", "csv",
    "mp3", "flac", "wav", "aac", "m4a", "ogg", "opus", "wma", "mp4", "mkv", "avi", "mov", "webm", "flv", "wmv", "m4v", "exe", "msi", "dmg",
    "pkg", "deb", "rpm", "appimage", "apk", "bin", "img",
];

fn host_is_youtube(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    h == "youtu.be" || h == "youtube.com" || h.ends_with(".youtube.com")
}

fn classify(url: &url::Url) -> Option<LinkKind> {
    let host = url.host_str()?;
    if host_is_youtube(host) {
        // a video, short, or playlist: not the home page or a channel's static pages
        let p = url.path();
        let is_video = host.eq_ignore_ascii_case("youtu.be") && p.len() > 1
            || p == "/watch" && url.query_pairs().any(|(k, _)| k == "v")
            || p == "/playlist" && url.query_pairs().any(|(k, _)| k == "list")
            || p.starts_with("/shorts/") && p.len() > 8;
        return is_video.then_some(LinkKind::YouTube);
    }
    let name = url.path().rsplit('/').next().unwrap_or("");
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    match ext.as_str() {
        "m3u8" | "mpd" => Some(LinkKind::Stream),
        e if DOWNLOAD_EXTENSIONS.contains(&e) => Some(LinkKind::File),
        _ => None,
    }
}

/// Every downloadable link in `text`, in order, without duplicates. Plain web pages are ignored.
pub fn detect_urls(text: &str) -> Vec<DetectedUrl> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for token in text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`')) {
        let Some(start) = ["http://", "https://", "ftp://"].iter().filter_map(|p| token.to_ascii_lowercase().find(p)).min() else { continue };
        let candidate = token[start..].trim_end_matches(['.', ',', ';', ':', ')', ']', '}', '!', '?']);
        let Ok(url) = url::Url::parse(candidate) else { continue };
        let Some(kind) = classify(&url).or_else(|| (url.scheme() == "ftp" && !url.path().ends_with('/') && url.path().len() > 1).then_some(LinkKind::File))
        else {
            continue;
        };
        if seen.insert(url.to_string()) {
            out.push(DetectedUrl { url: url.to_string(), kind });
        }
    }
    out
}

pub trait ClipboardSource: Send + Sync {
    /// Current clipboard text, if it holds any.
    fn text(&self) -> Option<String>;
}

/// Reports only links that appeared since the last poll: copying the same text twice, or leaving
/// it on the clipboard, does not fire again.
pub struct ClipboardMonitor<S: ClipboardSource> {
    source: S,
    last: Mutex<Option<String>>,
}

impl<S: ClipboardSource> ClipboardMonitor<S> {
    pub fn new(source: S) -> Self {
        Self { source, last: Mutex::new(None) }
    }

    pub fn poll(&self) -> Vec<DetectedUrl> {
        let Some(text) = self.source.text() else { return vec![] };
        let mut last = self.last.lock().unwrap();
        if last.as_deref() == Some(text.as_str()) {
            return vec![];
        }
        *last = Some(text.clone());
        detect_urls(&text)
    }
}

impl<S: ClipboardSource + 'static> ClipboardMonitor<S> {
    /// Poll every `every` and hand new links to `on_links`.
    pub fn spawn(self: Arc<Self>, every: Duration, on_links: impl Fn(Vec<DetectedUrl>) + Send + 'static) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                let found = {
                    let m = self.clone();
                    tokio::task::spawn_blocking(move || m.poll()).await.unwrap_or_default()
                };
                if !found.is_empty() {
                    on_links(found);
                }
                tokio::time::sleep(every).await;
            }
        })
    }
}

/// The system clipboard (needs a display on Linux).
#[cfg(feature = "clipboard")]
pub struct ArboardSource;

#[cfg(feature = "clipboard")]
impl ClipboardSource for ArboardSource {
    fn text(&self) -> Option<String> {
        arboard::Clipboard::new().ok()?.get_text().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(t: &str) -> Vec<String> {
        detect_urls(t).into_iter().map(|d| d.url).collect()
    }

    #[test]
    fn finds_file_links_in_free_text() {
        let t = "grab https://example.com/files/Setup.EXE, and (http://h/a.zip). Also see https://example.com/blog/post and mailto:x@y.z";
        assert_eq!(urls(t), ["https://example.com/files/Setup.EXE", "http://h/a.zip"]);
    }

    #[test]
    fn classifies_streams_and_youtube() {
        let d = detect_urls("https://cdn/x/master.m3u8 https://cdn/y/manifest.mpd?token=1 https://www.youtube.com/watch?v=abc https://youtu.be/xyz");
        let kinds: Vec<_> = d.iter().map(|d| d.kind).collect();
        assert_eq!(kinds, [LinkKind::Stream, LinkKind::Stream, LinkKind::YouTube, LinkKind::YouTube]);
    }

    #[test]
    fn youtube_pages_that_are_not_videos_are_ignored() {
        assert!(urls("https://www.youtube.com/ https://www.youtube.com/feed/subscriptions https://youtu.be/").is_empty());
        assert_eq!(urls("https://www.youtube.com/playlist?list=PL1 https://m.youtube.com/shorts/abc"), ["https://www.youtube.com/playlist?list=PL1", "https://m.youtube.com/shorts/abc"]);
    }

    #[test]
    fn dedupes_handles_queries_and_ftp() {
        assert_eq!(urls("http://h/a.zip http://h/a.zip http://h/b.pdf?dl=1#frag ftp://f.example/pub/c.iso ftp://f.example/dir/"), ["http://h/a.zip", "http://h/b.pdf?dl=1#frag", "ftp://f.example/pub/c.iso"]);
    }

    #[test]
    fn junk_is_ignored() {
        assert!(urls("").is_empty());
        assert!(urls("hello world http:// https://.zip not-a-url.zip file.zip").is_empty());
        assert!(urls("javascript:alert(1) data:text/plain,a.zip").is_empty());
    }

    struct Fake(Mutex<Option<String>>);
    impl ClipboardSource for Fake {
        fn text(&self) -> Option<String> {
            self.0.lock().unwrap().clone()
        }
    }

    #[test]
    fn monitor_reports_only_new_clipboard_content() {
        let m = ClipboardMonitor::new(Fake(Mutex::new(None)));
        assert!(m.poll().is_empty());
        *m.source.0.lock().unwrap() = Some("http://h/a.zip".into());
        assert_eq!(m.poll().len(), 1);
        assert!(m.poll().is_empty(), "same content, no repeat");
        *m.source.0.lock().unwrap() = Some("just text".into());
        assert!(m.poll().is_empty());
        *m.source.0.lock().unwrap() = Some("http://h/a.zip".into()); // copied again after other text
        assert_eq!(m.poll().len(), 1);
    }

    #[tokio::test]
    async fn spawned_monitor_delivers_links() {
        let m = Arc::new(ClipboardMonitor::new(Fake(Mutex::new(Some("get http://h/x.mp4".into())))));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let h = m.spawn(Duration::from_millis(10), move |l| {
            let _ = tx.send(l);
        });
        let got = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
        assert_eq!(got[0].url, "http://h/x.mp4");
        h.abort();
    }
}
