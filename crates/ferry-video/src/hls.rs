//! HLS playlists: master -> variants, media -> segments (with AES-128 keys).
use crate::{drm, Error, Result};
use m3u8_rs::{AlternativeMediaType, KeyMethod};
use url::Url;

#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub url: Url,
    pub bandwidth: u64,
    pub resolution: Option<(u32, u32)>,
    pub codecs: Option<String>,
    pub frame_rate: Option<f64>,
    /// Separate audio rendition for this variant (`EXT-X-MEDIA TYPE=AUDIO` with a URI).
    pub audio_url: Option<Url>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KeyInfo {
    pub uri: Url,
    /// Explicit IV; when absent the segment's media sequence number is the IV.
    pub iv: Option<[u8; 16]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub url: Url,
    pub duration: f32,
    /// `(length, offset)`; an absent offset continues after the previous byte range.
    pub byte_range: Option<(u64, Option<u64>)>,
    pub key: Option<KeyInfo>,
    pub sequence: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MediaPlaylist {
    pub segments: Vec<Segment>,
    /// fMP4 initialisation section (`EXT-X-MAP`).
    pub init: Option<Segment>,
    /// False for live / event playlists that are still growing.
    pub ended: bool,
}

impl MediaPlaylist {
    pub fn duration(&self) -> f32 {
        self.segments.iter().map(|s| s.duration).sum()
    }
}

#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Playlist {
    Master(Vec<Variant>),
    Media(MediaPlaylist),
}

/// Which variant to download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Best,
    Worst,
    /// The tallest variant not above this height (or the smallest one if all are taller).
    Height(u32),
}

pub fn select(variants: &[Variant], q: Quality) -> Option<&Variant> {
    let h = |v: &Variant| v.resolution.map_or(0, |r| r.1);
    let key = |v: &Variant| (h(v), v.bandwidth);
    match q {
        Quality::Best => variants.iter().max_by_key(|v| key(v)),
        Quality::Worst => variants.iter().min_by_key(|v| key(v)),
        Quality::Height(max) => variants
            .iter()
            .filter(|v| h(v) <= max)
            .max_by_key(|v| key(v))
            .or_else(|| variants.iter().min_by_key(|v| key(v))),
    }
}

fn join(base: &Url, r: &str) -> Result<Url> {
    base.join(r).map_err(|e| Error::Parse(format!("bad URI {r:?}: {e}")))
}

fn parse_iv(s: &str) -> Result<[u8; 16]> {
    let h = s.trim_start_matches("0x").trim_start_matches("0X");
    if h.is_empty() || h.len() > 32 || !h.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::Parse(format!("bad IV {s:?}")));
    }
    let h = format!("{h:0>32}");
    let mut iv = [0u8; 16];
    for (i, b) in iv.iter_mut().enumerate() {
        *b = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16).unwrap();
    }
    Ok(iv)
}

fn key_info(base: &Url, k: &m3u8_rs::Key) -> Result<Option<KeyInfo>> {
    match &k.method {
        KeyMethod::None => Ok(None),
        KeyMethod::AES128 => {
            let uri = k.uri.as_deref().ok_or_else(|| Error::Parse("AES-128 key without URI".into()))?;
            Ok(Some(KeyInfo { uri: join(base, uri)?, iv: k.iv.as_deref().map(parse_iv).transpose()? }))
        }
        other => Err(Error::Drm(format!("{other:?} encryption"))),
    }
}

/// Parse a playlist. DRM-protected playlists are refused before anything else is looked at.
pub fn parse(base: &Url, text: &str) -> Result<Playlist> {
    drm::check_hls(text)?;
    match m3u8_rs::parse_playlist_res(text.as_bytes()).map_err(|e| Error::Parse(format!("{e:?}")))? {
        m3u8_rs::Playlist::MasterPlaylist(m) => {
            let mut out = Vec::new();
            for v in m.variants.iter().filter(|v| !v.is_i_frame) {
                let audio_url = match &v.audio {
                    Some(group) => {
                        let mut alts: Vec<_> = m
                            .alternatives
                            .iter()
                            .filter(|a| a.media_type == AlternativeMediaType::Audio && &a.group_id == group && a.uri.is_some())
                            .collect();
                        alts.sort_by_key(|a| !a.default);
                        alts.first().map(|a| join(base, a.uri.as_deref().unwrap())).transpose()?
                    }
                    None => None,
                };
                out.push(Variant {
                    url: join(base, &v.uri)?,
                    bandwidth: v.bandwidth,
                    resolution: v.resolution.as_ref().map(|r| (r.width as u32, r.height as u32)),
                    codecs: v.codecs.clone(),
                    frame_rate: v.frame_rate,
                    audio_url,
                });
            }
            if out.is_empty() {
                return Err(Error::Parse("master playlist has no variants".into()));
            }
            Ok(Playlist::Master(out))
        }
        m3u8_rs::Playlist::MediaPlaylist(p) => {
            let mut segments = Vec::new();
            let mut init = None;
            let mut key: Option<KeyInfo> = None;
            for (i, s) in p.segments.iter().enumerate() {
                if let Some(k) = &s.key {
                    key = key_info(base, k)?; // a key applies to every following segment
                }
                if let Some(m) = &s.map {
                    init = Some(Segment {
                        url: join(base, &m.uri)?,
                        duration: 0.0,
                        byte_range: m.byte_range.as_ref().map(|b| (b.length, b.offset)),
                        key: key.clone(),
                        sequence: p.media_sequence,
                    });
                }
                segments.push(Segment {
                    url: join(base, &s.uri)?,
                    duration: s.duration,
                    byte_range: s.byte_range.as_ref().map(|b| (b.length, b.offset)),
                    key: key.clone(),
                    sequence: p.media_sequence + i as u64,
                });
            }
            Ok(Playlist::Media(MediaPlaylist { segments, init, ended: p.end_list }))
        }
    }
}
