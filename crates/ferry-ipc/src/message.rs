use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;

/// Parameters for adding a download (what the browser extension, CLI or UI sends).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AddParams {
    pub url: String,
    pub referrer: Option<String>,
    pub file_name: Option<String>,
    pub dir: Option<String>,
    pub queue_id: Option<i64>,
    pub connections: Option<u32>,
    pub speed_limit: Option<u64>,
    pub checksum: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    pub headers: Vec<(String, String)>,
    /// Start immediately (default false = add paused / "download later").
    pub start: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    Ping,
    Add(AddParams),
    List,
    Pause { id: i64 },
    PauseAll,
    Resume { id: i64 },
    Remove { id: i64, delete_files: bool },
    RefreshUrl { id: i64, url: String },
    /// Global speed limit in bytes/sec, 0 = unlimited.
    SetSpeedLimit { bps: u64 },
    /// Turn this connection into a stream of `Response::Event`.
    Subscribe,
    /// Ask the running app/daemon to quit.
    Shutdown,
    /// Expand a `file[001-100].zip` pattern and add every URL (`params.url` is ignored).
    AddBatch { pattern: String, params: AddParams },
    /// Add every URL of a text list (one per line, `#` comments).
    Import { text: String, params: AddParams },
    /// All download URLs as an importable text list.
    Export,
    /// Read a YouTube (yt-dlp) page: title, chapters, real resolutions and bitrates.
    YtInfo { url: String, cookies_from_browser: Option<String> },
    /// Add a YouTube download (one per selected playlist item).
    AddYoutube(YtParams),
    /// Crawl a page and list (and optionally add) the files it links to.
    Grab(GrabParams),
    /// Check for a newer yt-dlp now (the service also checks daily) and install it.
    YtUpdate { force: bool },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GrabParams {
    pub url: String,
    pub depth: u32,
    pub extensions: Vec<String>,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    /// Follow links to other hosts too (default: stay on the start page's host).
    pub other_hosts: bool,
    pub max_pages: Option<usize>,
    pub max_files: Option<usize>,
    /// Add every file found (otherwise this is only a preview).
    pub add: bool,
    /// Options for the added downloads (`add` only; `params.url` is ignored).
    pub params: AddParams,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GrabFile {
    pub url: String,
    pub file_name: String,
    pub found_on: String,
}

/// `format` is one of `mp4-best`, `mp4-compatible`, `mp4-<height>`, `mp3-best`, `mp3-320`, `audio-original`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct YtParams {
    pub url: String,
    pub format: String,
    pub subtitle_langs: Vec<String>,
    /// Save subtitles as `.srt` instead of embedding them.
    pub subtitles_srt: bool,
    pub cookies_from_browser: Option<String>,
    /// Playlist positions (1-based); `None` = everything.
    pub items: Option<Vec<usize>>,
    pub dir: Option<String>,
    pub queue_id: Option<i64>,
    pub start: bool,
}

/// A URL a batch could not add, with the reason.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FailedAdd {
    pub url: String,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownloadInfo {
    pub id: i64,
    pub url: String,
    pub file_name: String,
    pub save_path: String,
    pub size: Option<u64>,
    pub downloaded: u64,
    /// `queued`, `downloading`, `paused`, `completed` or `failed`.
    pub status: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventMsg {
    Added { id: i64 },
    Status { id: i64, status: String, error: Option<String> },
    Progress {
        id: i64,
        downloaded: u64,
        total: Option<u64>,
        speed_bps: u64,
        #[serde(default)]
        connections: u32,
    },
    Removed { id: i64 },
    QueueFinished { queue_id: i64, after_finish: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Ok,
    Pong { version: u32, app_version: String },
    Added { id: i64 },
    AddedMany { ids: Vec<i64>, failed: Vec<FailedAdd> },
    Text { text: String },
    Grabbed { files: Vec<GrabFile>, pages_crawled: usize, truncated: bool, added: Vec<i64>, failed: Vec<FailedAdd> },
    /// `yt-dlp -J` digest for the quality picker (see ferry-yt `VideoInfo`).
    YtInfo { info: serde_json::Value },
    Downloads { downloads: Vec<DownloadInfo> },
    Event { event: EventMsg },
    Error { message: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format_is_stable() {
        let j = serde_json::to_string(&Request::Pause { id: 3 }).unwrap();
        assert_eq!(j, r#"{"cmd":"pause","id":3}"#);
        let r: Request = serde_json::from_str(r#"{"cmd":"add","url":"http://x/y"}"#).unwrap();
        assert_eq!(r, Request::Add(AddParams { url: "http://x/y".into(), ..Default::default() }));
        let j = serde_json::to_string(&Response::Added { id: 1 }).unwrap();
        assert_eq!(j, r#"{"type":"added","id":1}"#);
    }

    #[test]
    fn batch_messages_round_trip_and_old_ones_still_parse() {
        let r = Request::AddBatch { pattern: "http://h/f[1-3]".into(), params: AddParams { start: true, ..Default::default() } };
        let j = serde_json::to_string(&r).unwrap();
        assert!(j.starts_with(r#"{"cmd":"add_batch","pattern":"http://h/f[1-3]""#), "{j}");
        assert_eq!(serde_json::from_str::<Request>(&j).unwrap(), r);
        assert_eq!(serde_json::to_string(&Request::Export).unwrap(), r#"{"cmd":"export"}"#);
        let m = Response::AddedMany { ids: vec![1, 2], failed: vec![FailedAdd { url: "u".into(), error: "e".into() }] };
        assert_eq!(serde_json::from_str::<Response>(&serde_json::to_string(&m).unwrap()).unwrap(), m);
        // a v1 client message is unchanged
        assert_eq!(serde_json::from_str::<Request>(r#"{"cmd":"pause_all"}"#).unwrap(), Request::PauseAll);
    }
}
