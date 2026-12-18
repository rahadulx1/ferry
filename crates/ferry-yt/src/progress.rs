//! yt-dlp's machine-readable progress and result lines.
use std::path::PathBuf;

/// `--progress-template`: colon-separated so a line is trivial to split.
pub const PROGRESS_TEMPLATE: &str = "download:ferry-progress:%(progress.downloaded_bytes)s:%(progress.total_bytes)s:%(progress.total_bytes_estimate)s:%(progress.speed)s:%(progress.eta)s";

#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Progress { downloaded: u64, total: Option<u64>, speed_bps: u64, eta_secs: Option<u64> },
    /// The finished file (`--print after_move:ferry-file:%(filepath)s`).
    File(PathBuf),
    Error(String),
    Other,
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)
}

pub fn parse_line(line: &str) -> Line {
    let line = line.trim_end_matches(['\r', '\n']);
    if let Some(rest) = line.strip_prefix("ferry-progress:") {
        let p: Vec<&str> = rest.split(':').collect();
        if p.len() >= 5 {
            if let Some(done) = num(p[0]) {
                return Line::Progress {
                    downloaded: done as u64,
                    total: num(p[1]).or_else(|| num(p[2])).map(|t| t as u64),
                    speed_bps: num(p[3]).unwrap_or(0.0) as u64,
                    eta_secs: num(p[4]).map(|e| e as u64),
                };
            }
        }
        return Line::Other;
    }
    if let Some(path) = line.strip_prefix("ferry-file:") {
        return Line::File(PathBuf::from(path));
    }
    if let Some(msg) = line.strip_prefix("ERROR: ") {
        return Line::Error(msg.to_owned());
    }
    Line::Other
}

/// yt-dlp downloads video and audio as separate streams, each counting from zero.
/// The tracker stitches them into one monotonic count so Ferry's bar never jumps back.
#[derive(Debug, Default)]
pub struct Tracker {
    base: u64,
    base_total: u64,
    last: u64,
    last_total: Option<u64>,
}

impl Tracker {
    /// Returns (downloaded so far, total known so far).
    pub fn update(&mut self, downloaded: u64, total: Option<u64>) -> (u64, Option<u64>) {
        if downloaded < self.last {
            // a new stream started: bank the previous one
            self.base += self.last;
            self.base_total += self.last_total.unwrap_or(self.last);
        }
        self.last = downloaded;
        self.last_total = total;
        (self.base + downloaded, total.map(|t| self.base_total + t))
    }
}
