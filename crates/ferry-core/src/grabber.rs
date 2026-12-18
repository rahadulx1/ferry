//! Site grabber: crawl a start page and list the files it links to.
//! The result is a preview; the caller adds the files it wants (`Manager::add_many`).
use crate::net::NetOptions;
use crate::{Error, Result};
use reqwest::header;
use scraper::{Html, Selector};
use std::collections::{HashSet, VecDeque};
use url::Url;

#[derive(Debug, Clone)]
pub struct GrabOptions {
    /// Page hops to follow from the start page (0 = only the start page).
    pub depth: u32,
    /// Only crawl pages and take files on the start page's host.
    pub same_host: bool,
    /// Keep only these extensions (`zip`, `.pdf`; case-insensitive). Empty = any file.
    pub extensions: Vec<String>,
    /// Keep only file URLs matching one of these globs (`*` and `?`). Empty = all.
    pub include: Vec<String>,
    /// Drop URLs (pages and files) matching any of these globs; wins over `include`.
    pub exclude: Vec<String>,
    pub max_pages: usize,
    pub max_files: usize,
    pub net: NetOptions,
}

impl Default for GrabOptions {
    fn default() -> Self {
        Self {
            depth: 1,
            same_host: true,
            extensions: vec![],
            include: vec![],
            exclude: vec![],
            max_pages: 200,
            max_files: 10_000,
            net: NetOptions::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FoundFile {
    pub url: String,
    pub file_name: String,
    /// Lowercase, without the dot.
    pub ext: String,
    /// The page that linked to it.
    pub found_on: String,
}

#[derive(Debug, Clone, Default)]
pub struct GrabResult {
    pub files: Vec<FoundFile>,
    pub pages_crawled: usize,
    /// A page or file limit stopped the crawl early.
    pub truncated: bool,
}

/// Case-insensitive glob: `*` matches any run of characters, `?` exactly one.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Extensions of links that are pages to crawl rather than files to download.
const PAGE_EXTS: &[&str] = &["html", "htm", "xhtml", "shtml", "php", "asp", "aspx", "jsp", "cgi"];

fn ext_of(u: &Url) -> String {
    let seg = u.path().rsplit('/').next().unwrap_or("");
    match seg.rsplit_once('.') {
        Some((stem, e)) if !stem.is_empty() && (1..=8).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()) => e.to_ascii_lowercase(),
        _ => String::new(),
    }
}

struct Link {
    url: Url,
    /// From an `<a href>`: may be a page. Other tags (img, video, ...) are files only.
    anchor: bool,
}

/// Pull links out of a page. Parsing happens here, synchronously, because `Html` is not `Send`.
fn extract(page_url: &Url, html: &str) -> Vec<Link> {
    let doc = Html::parse_document(html);
    let sel = |s: &str| Selector::parse(s).expect("static selector");
    let base = doc
        .select(&sel("base[href]"))
        .next()
        .and_then(|b| b.value().attr("href"))
        .and_then(|h| page_url.join(h).ok())
        .unwrap_or_else(|| page_url.clone());
    let mut out = Vec::new();
    for el in doc.select(&sel("a[href], img[src], source[src], video[src], audio[src], embed[src]")) {
        let v = el.value();
        let anchor = v.name() == "a";
        let Some(raw) = v.attr(if anchor { "href" } else { "src" }) else { continue };
        let Ok(mut u) = base.join(raw.trim()) else { continue };
        if !matches!(u.scheme(), "http" | "https") {
            continue; // mailto:, javascript:, data:, ...
        }
        u.set_fragment(None);
        out.push(Link { url: u, anchor });
    }
    out
}

fn norm_ext(e: &str) -> String {
    e.trim().trim_start_matches('.').to_ascii_lowercase()
}

pub async fn grab(start: &str, opts: &GrabOptions) -> Result<GrabResult> {
    let start_url = Url::parse(start).map_err(|e| Error::Invalid(format!("bad start URL: {e}")))?;
    if !matches!(start_url.scheme(), "http" | "https") {
        return Err(Error::Invalid("the site grabber needs an http(s) address".into()));
    }
    let client = opts.net.build_client()?;
    let exts: HashSet<String> = opts.extensions.iter().map(|e| norm_ext(e)).filter(|e| !e.is_empty()).collect();
    let host = start_url.host_str().map(str::to_ascii_lowercase);
    let excluded = |u: &str| opts.exclude.iter().any(|g| glob_match(g, u));
    let allowed_host = |u: &Url| !opts.same_host || u.host_str().map(str::to_ascii_lowercase) == host;

    let mut result = GrabResult::default();
    let mut seen_pages: HashSet<String> = HashSet::from([start_url.to_string()]);
    let mut seen_files: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<(Url, u32)> = VecDeque::from([(start_url.clone(), 0)]);

    while let Some((page, level)) = queue.pop_front() {
        if result.pages_crawled >= opts.max_pages {
            result.truncated = true;
            break;
        }
        let is_start = result.pages_crawled == 0;
        result.pages_crawled += 1;
        let resp = match opts.net.send(client.get(page.clone())).await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) if is_start => return Err(Error::Status(r.status().as_u16())),
            Err(e) if is_start => return Err(e.into()),
            _ => continue, // a broken inner page does not sink the crawl
        };
        let is_html = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.to_ascii_lowercase())
            .is_none_or(|v| v.contains("html"));
        if !is_html {
            if is_start {
                return Err(Error::Invalid("the start address is not an HTML page".into()));
            }
            continue;
        }
        let bytes = match resp.bytes().await {
            Ok(b) => b,
            Err(_) if !is_start => continue,
            Err(e) => return Err(e.into()),
        };
        let text = String::from_utf8_lossy(&bytes[..bytes.len().min(5 * 1024 * 1024)]).into_owned();
        for link in extract(&page, &text) {
            let u = link.url;
            if !allowed_host(&u) || excluded(u.as_str()) {
                continue;
            }
            let ext = ext_of(&u);
            let wanted_file = if exts.is_empty() { !ext.is_empty() && !(link.anchor && PAGE_EXTS.contains(&ext.as_str())) } else { exts.contains(&ext) };
            if wanted_file {
                let s = u.to_string();
                if !opts.include.is_empty() && !opts.include.iter().any(|g| glob_match(g, &s)) {
                    continue;
                }
                if !seen_files.insert(s.clone()) {
                    continue;
                }
                if result.files.len() >= opts.max_files {
                    result.truncated = true;
                    continue;
                }
                result.files.push(FoundFile {
                    file_name: u.path().rsplit('/').next().unwrap_or("").to_owned(),
                    url: s,
                    ext,
                    found_on: page.to_string(),
                });
            } else if link.anchor && level < opts.depth && (ext.is_empty() || PAGE_EXTS.contains(&ext.as_str())) && seen_pages.insert(u.to_string()) {
                queue.push_back((u, level + 1));
            }
        }
    }
    Ok(result)
}
