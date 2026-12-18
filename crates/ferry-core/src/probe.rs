use crate::net::NetOptions;
use crate::{Error, Result};
use reqwest::{header, Client, StatusCode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeInfo {
    pub size: Option<u64>,
    pub accepts_ranges: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub file_name: String,
}

fn hdr(r: &reqwest::Response, name: header::HeaderName) -> Option<String> {
    r.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned)
}

/// `Response::content_length()` is 0 for HEAD, so read the header itself.
fn header_len(r: &reqwest::Response) -> Option<u64> {
    hdr(r, header::CONTENT_LENGTH).and_then(|v| v.parse().ok())
}

fn name_from_disposition(cd: &str) -> Option<String> {
    let part = cd.split(';').map(str::trim).find_map(|p| p.strip_prefix("filename="))?;
    let n = part.trim_matches('"');
    (!n.is_empty()).then(|| n.replace(['/', '\\'], "_"))
}

fn name_from_url(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit('/').find(|s| !s.is_empty() && !s.contains(':')).unwrap_or("download").to_owned()
}

/// Probe with HEAD, falling back to `GET Range: bytes=0-0`.
pub async fn probe(client: &Client, url: &str, net: &NetOptions) -> Result<ProbeInfo> {
    if crate::ftp::is_ftp(url) {
        return crate::ftp::probe(url, net).await;
    }
    if crate::ftp::is_ftps(url) {
        return Err(crate::ftp::unsupported_ftps());
    }
    let head = net.send(client.head(url)).await?;
    let usable = head.status().is_success() && header_len(&head).is_some();
    let (resp, from_range) = if usable {
        (head, false)
    } else {
        let r = net.send(client.get(url).header(header::RANGE, "bytes=0-0")).await?;
        if !r.status().is_success() {
            return Err(Error::Status(r.status().as_u16()));
        }
        (r, true)
    };
    let (size, accepts_ranges) = if from_range && resp.status() == StatusCode::PARTIAL_CONTENT {
        let total = hdr(&resp, header::CONTENT_RANGE)
            .and_then(|v| v.rsplit('/').next().and_then(|t| t.parse().ok()));
        (total, true)
    } else {
        let ranges = hdr(&resp, header::ACCEPT_RANGES).is_some_and(|v| v.eq_ignore_ascii_case("bytes"));
        (header_len(&resp), ranges && !from_range)
    };
    let file_name = hdr(&resp, header::CONTENT_DISPOSITION)
        .and_then(|cd| name_from_disposition(&cd))
        .unwrap_or_else(|| name_from_url(url));
    Ok(ProbeInfo {
        size,
        accepts_ranges: accepts_ranges && size.is_some(),
        etag: hdr(&resp, header::ETAG),
        last_modified: hdr(&resp, header::LAST_MODIFIED),
        file_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(name_from_disposition("attachment; filename=\"a b.zip\""), Some("a b.zip".into()));
        assert_eq!(name_from_disposition("attachment; filename=../x"), Some(".._x".into()));
        assert_eq!(name_from_url("https://h/p/file.zip?x=1"), "file.zip");
        assert_eq!(name_from_url("https://h/"), "h");
    }
}
