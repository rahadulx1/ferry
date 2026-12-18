//! DASH manifests (MPD): representations and where their media lives.
use crate::{drm, Error, Result};
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
    Text,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SegmentSource {
    /// The whole stream is one file (`BaseURL` only, on-demand profile).
    Single(Url),
    /// An initialisation segment plus numbered / timelined media segments.
    Segments { init: Option<Url>, media: Vec<Url> },
    Unsupported(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Representation {
    pub id: String,
    pub kind: Kind,
    pub bandwidth: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub codecs: Option<String>,
    pub mime: Option<String>,
    pub lang: Option<String>,
    pub source: SegmentSource,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub representations: Vec<Representation>,
    /// Live (`type="dynamic"`) manifests are not downloadable.
    pub dynamic: bool,
}

impl Manifest {
    pub fn video(&self) -> impl Iterator<Item = &Representation> {
        self.representations.iter().filter(|r| r.kind == Kind::Video)
    }
    pub fn audio(&self) -> impl Iterator<Item = &Representation> {
        self.representations.iter().filter(|r| r.kind == Kind::Audio)
    }
    /// Tallest video not above `max_height` (or the tallest overall when `None`).
    pub fn pick_video(&self, max_height: Option<u32>) -> Option<&Representation> {
        let h = |r: &&Representation| (r.height.unwrap_or(0), r.bandwidth);
        let all: Vec<&Representation> = self.video().collect();
        let cap = max_height.unwrap_or(u32::MAX);
        all.iter().copied().filter(|r| r.height.unwrap_or(0) <= cap).max_by_key(h).or_else(|| all.iter().copied().min_by_key(h))
    }
    pub fn best_audio(&self) -> Option<&Representation> {
        self.audio().max_by_key(|r| r.bandwidth)
    }
}

fn check_protection(cps: &[dash_mpd::ContentProtection]) -> Result<()> {
    if let Some(cp) = cps.first() {
        let name = drm::scheme_name(&cp.schemeIdUri).unwrap_or("content protection");
        return Err(Error::Drm(format!("{name} (DASH ContentProtection {})", cp.schemeIdUri)));
    }
    Ok(())
}

fn base_of(parent: &Url, b: &[dash_mpd::BaseURL]) -> Result<Url> {
    match b.first() {
        Some(b) => parent.join(&b.base).map_err(|e| Error::Parse(format!("bad BaseURL: {e}"))),
        None => Ok(parent.clone()),
    }
}

fn expand(template: &str, id: &str, bandwidth: u64, number: Option<u64>, time: Option<u64>) -> String {
    // $Name$ or $Name%05d$
    let mut out = String::new();
    let mut parts = template.split('$');
    out.push_str(parts.next().unwrap_or(""));
    let mut inside = true;
    for p in parts {
        if inside {
            let (name, fmt) = p.split_once('%').map_or((p, None), |(n, f)| (n, Some(f)));
            let val = match name {
                "" => Some("$".to_string()),
                "RepresentationID" => Some(id.to_string()),
                "Bandwidth" => Some(bandwidth.to_string()),
                "Number" => number.map(|n| n.to_string()),
                "Time" => time.map(|n| n.to_string()),
                _ => None,
            };
            match val {
                Some(v) => {
                    let width = fmt.and_then(|f| f.trim_start_matches('0').strip_suffix('d')).and_then(|w| w.parse::<usize>().ok()).unwrap_or(0);
                    out.push_str(&format!("{v:0>width$}"));
                }
                None => out.push_str(&format!("${p}$")),
            }
        } else {
            out.push_str(p);
        }
        inside = !inside;
    }
    out
}

fn template_source(
    base: &Url,
    t: &dash_mpd::SegmentTemplate,
    id: &str,
    bandwidth: u64,
    period_secs: Option<f64>,
) -> Result<SegmentSource> {
    let Some(media) = &t.media else {
        return Ok(SegmentSource::Unsupported("SegmentTemplate without media".into()));
    };
    let join = |s: &str| base.join(s).map_err(|e| Error::Parse(format!("bad segment URL: {e}")));
    let init = t.initialization.as_deref().map(|i| join(&expand(i, id, bandwidth, None, None))).transpose()?;
    let timescale = t.timescale.unwrap_or(1).max(1);
    let start = t.startNumber.unwrap_or(1);
    let mut urls = Vec::new();
    if let Some(tl) = &t.SegmentTimeline {
        let (mut time, mut number) = (0u64, start);
        for s in &tl.segments {
            if let Some(t0) = s.t {
                time = t0;
            }
            for _ in 0..=s.r.unwrap_or(0).max(0) {
                urls.push(join(&expand(media, id, bandwidth, Some(number), Some(time)))?);
                time += s.d;
                number += 1;
            }
        }
    } else if let (Some(d), Some(total)) = (t.duration, period_secs) {
        let n = (total * timescale as f64 / d).ceil() as u64;
        for i in 0..n {
            urls.push(join(&expand(media, id, bandwidth, Some(start + i), None))?);
        }
    } else {
        return Ok(SegmentSource::Unsupported("SegmentTemplate needs a SegmentTimeline or a known duration".into()));
    }
    Ok(SegmentSource::Segments { init, media: urls })
}

pub fn parse(base: &Url, text: &str) -> Result<Manifest> {
    let mpd = dash_mpd::parse(text).map_err(|e| Error::Parse(format!("{e}")))?;
    let mpd_base = base_of(base, &mpd.base_url)?;
    let mut reps = Vec::new();
    for p in &mpd.periods {
        check_protection(&p.ContentProtection)?;
        let pbase = base_of(&mpd_base, &p.BaseURL)?;
        let period_secs = p.duration.or(mpd.mediaPresentationDuration).map(|d| d.as_secs_f64());
        for a in &p.adaptations {
            check_protection(&a.ContentProtection)?;
            let abase = base_of(&pbase, &a.BaseURL)?;
            for r in &a.representations {
                check_protection(&r.ContentProtection)?;
                let rbase = base_of(&abase, &r.BaseURL)?;
                let id = r.id.clone().unwrap_or_default();
                let bandwidth = r.bandwidth.unwrap_or(0);
                let mime = r.mimeType.clone().or(a.mimeType.clone());
                let kind = match a.contentType.as_deref().or(r.contentType.as_deref()).or(mime.as_deref().and_then(|m| m.split('/').next())) {
                    Some("video") => Kind::Video,
                    Some("audio") => Kind::Audio,
                    Some("text") | Some("application") => Kind::Text,
                    _ => Kind::Other,
                };
                let template = r.SegmentTemplate.as_ref().or(a.SegmentTemplate.as_ref()).or(p.SegmentTemplate.as_ref());
                let source = if let Some(t) = template {
                    template_source(&rbase, t, &id, bandwidth, period_secs)?
                } else if let Some(sl) = &r.SegmentList {
                    let join = |s: &str| rbase.join(s).map_err(|e| Error::Parse(format!("bad segment URL: {e}")));
                    let init = sl.Initialization.as_ref().and_then(|i| i.sourceURL.as_deref()).map(join).transpose()?;
                    let media = sl.segment_urls.iter().filter_map(|u| u.media.as_deref()).map(join).collect::<Result<Vec<_>>>()?;
                    SegmentSource::Segments { init, media }
                } else if r.SegmentBase.is_some() || r.BaseURL.first().is_some() {
                    SegmentSource::Single(rbase.clone())
                } else {
                    SegmentSource::Unsupported("representation has no BaseURL or segment info".into())
                };
                reps.push(Representation {
                    id,
                    kind,
                    bandwidth,
                    width: r.width.or(a.width).map(|w| w as u32),
                    height: r.height.or(a.height).map(|h| h as u32),
                    codecs: r.codecs.clone().or(a.codecs.clone()),
                    mime,
                    lang: a.lang.clone(),
                    source,
                });
            }
        }
    }
    if reps.is_empty() {
        return Err(Error::Parse("manifest has no representations".into()));
    }
    Ok(Manifest { representations: reps, dynamic: mpd.mpdtype.as_deref() == Some("dynamic") })
}
