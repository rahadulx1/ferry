//! Shared download plumbing: ordered, limited, optionally decrypted segment fetching.
use crate::hls::{KeyInfo, Segment};
use crate::{Error, Result};
use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use ferry_core::{Limiter, NetOptions};
use futures_util::{stream, StreamExt};
use reqwest::{header, Client};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use url::Url;

#[derive(Debug, Clone)]
pub struct VideoProgress {
    pub segments_done: usize,
    pub segments_total: usize,
    pub bytes: u64,
}

/// Settings shared by every stream download.
#[derive(Clone)]
pub struct FetchOptions {
    pub net: NetOptions,
    pub client: Option<Client>,
    pub limiter: Option<Arc<Limiter>>,
    /// Segments fetched at once (default 6).
    pub concurrency: usize,
    pub retries: u32,
    pub backoff: Duration,
    pub cancel: Arc<AtomicBool>,
    pub on_progress: Option<Arc<dyn Fn(VideoProgress) + Send + Sync>>,
}

impl Default for FetchOptions {
    fn default() -> Self {
        Self {
            net: NetOptions::default(),
            client: None,
            limiter: None,
            concurrency: 6,
            retries: 3,
            backoff: Duration::from_millis(500),
            cancel: Arc::new(AtomicBool::new(false)),
            on_progress: None,
        }
    }
}

impl FetchOptions {
    pub fn client(&self) -> Result<Client> {
        match &self.client {
            Some(c) => Ok(c.clone()),
            None => Ok(self.net.build_client()?),
        }
    }
}

pub async fn get_text(client: &Client, net: &NetOptions, url: &Url) -> Result<String> {
    let r = net.apply(client.get(url.clone())).send().await?;
    if !r.status().is_success() {
        return Err(Error::Status(r.status().as_u16(), url.to_string()));
    }
    Ok(r.text().await?)
}

async fn get_bytes(client: &Client, o: &FetchOptions, url: &Url, range: Option<String>) -> Result<Vec<u8>> {
    let mut rb = o.net.apply(client.get(url.clone()));
    if let Some(r) = &range {
        rb = rb.header(header::RANGE, r);
    }
    let resp = rb.send().await?;
    let st = resp.status().as_u16();
    if !(200..300).contains(&st) {
        return Err(Error::Status(st, url.to_string()));
    }
    let mut s = resp.bytes_stream();
    let mut out = Vec::new();
    while let Some(chunk) = s.next().await {
        let chunk = chunk?;
        if let Some(l) = &o.limiter {
            l.acquire(chunk.len() as u64).await;
        }
        out.extend_from_slice(&chunk);
        if o.cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
    }
    Ok(out)
}

async fn get_retrying(client: &Client, o: &FetchOptions, url: &Url, range: Option<String>) -> Result<Vec<u8>> {
    let mut delay = o.backoff;
    for attempt in 0..=o.retries {
        match get_bytes(client, o, url, range.clone()).await {
            Ok(b) => return Ok(b),
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            // client errors will not get better by asking again
            Err(Error::Status(s, u)) if (400..500).contains(&s) && s != 429 => return Err(Error::Status(s, u)),
            Err(e) if attempt == o.retries => return Err(e),
            Err(_) => {
                tokio::time::sleep(delay).await;
                delay *= 2;
            }
        }
    }
    unreachable!()
}

type Aes128Cbc = cbc::Decryptor<aes::Aes128>;

pub fn decrypt(data: &[u8], key: &[u8; 16], iv: &[u8; 16]) -> Result<Vec<u8>> {
    Aes128Cbc::new(key.into(), iv.into())
        .decrypt_padded_vec_mut::<Pkcs7>(data)
        .map_err(|e| Error::Decrypt(e.to_string()))
}

/// Fetch `segments` in order and append them to `dest`, decrypting AES-128 ones.
/// Segments download concurrently but are written strictly in playlist order.
pub async fn fetch_segments(o: &FetchOptions, init: Option<&Segment>, segments: &[Segment], dest: &Path) -> Result<u64> {
    let client = o.client()?;
    // fetch each distinct key once, up front
    let mut keys: HashMap<Url, [u8; 16]> = HashMap::new();
    for k in init.into_iter().chain(segments.iter()).filter_map(|s| s.key.as_ref()) {
        if !keys.contains_key(&k.uri) {
            let b = get_retrying(&client, o, &k.uri, None).await?;
            let b: [u8; 16] = b.try_into().map_err(|_| Error::Decrypt("AES-128 key is not 16 bytes".into()))?;
            keys.insert(k.uri.clone(), b);
        }
    }
    let keys = Arc::new(keys);
    let mut file = tokio::fs::File::create(dest).await?;
    let total = segments.len();
    let bytes = Arc::new(AtomicU64::new(0));
    let mut all: Vec<&Segment> = Vec::with_capacity(total + 1);
    all.extend(init);
    all.extend(segments);
    let mut done = 0usize;
    let mut results = stream::iter(all.into_iter().map(|seg| {
        let (client, keys, bytes) = (client.clone(), keys.clone(), bytes.clone());
        async move {
            let range = seg.byte_range.map(|(len, off)| {
                let start = off.unwrap_or(0);
                format!("bytes={start}-{}", start + len - 1)
            });
            let mut data = get_retrying(&client, o, &seg.url, range).await?;
            if let Some(KeyInfo { uri, iv }) = &seg.key {
                let iv = iv.unwrap_or_else(|| {
                    let mut b = [0u8; 16];
                    b[8..].copy_from_slice(&seg.sequence.to_be_bytes());
                    b
                });
                data = decrypt(&data, &keys[uri], &iv)?;
            }
            bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
            Ok::<_, Error>(data)
        }
    }))
    .buffered(o.concurrency.max(1));
    let has_init = init.is_some();
    let mut idx = 0usize;
    while let Some(r) = results.next().await {
        let data = r?;
        file.write_all(&data).await?;
        idx += 1;
        if !(has_init && idx == 1) {
            done += 1;
        }
        if let Some(p) = &o.on_progress {
            p(VideoProgress { segments_done: done, segments_total: total, bytes: bytes.load(Ordering::Relaxed) });
        }
    }
    file.flush().await?;
    Ok(bytes.load(Ordering::Relaxed))
}
