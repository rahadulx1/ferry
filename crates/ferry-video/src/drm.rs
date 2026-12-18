//! DRM detection. Ferry refuses protected streams instead of trying to download them.

const SCHEMES: &[(&str, &str)] = &[
    ("edef8ba9-79d6-4ace-a3c8-27dcd51d21ed", "Widevine"),
    ("9a04f079-828d-4c1d-ae8a-5a95a2d8b0fc", "PlayReady"),
    ("94ce86fb-07ff-4f43-adb8-93d2fa968ca2", "FairPlay"),
    ("1077efec-c0b2-4d02-ace3-3c1e52e2fb4b", "CENC common encryption"),
    ("e2719d58-a985-b3c9-781a-b030af78d30e", "ClearKey"),
    ("5e629af5-38da-4063-8977-97ffbd9902d4", "Marlin"),
];

/// Name of the DRM system a scheme URI (DASH `schemeIdUri`, HLS `KEYFORMAT`) refers to.
pub fn scheme_name(uri: &str) -> Option<&'static str> {
    let u = uri.to_ascii_lowercase();
    if u.contains("streamingkeydelivery") || u.contains("fairplay") {
        return Some("FairPlay");
    }
    if u.contains("widevine") {
        return Some("Widevine");
    }
    if u.contains("playready") {
        return Some("PlayReady");
    }
    SCHEMES.iter().find(|(id, _)| u.contains(id)).map(|(_, n)| *n)
}

/// Value of `NAME=value` in an HLS attribute list (quotes stripped).
fn attr<'a>(list: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = list;
    while !rest.is_empty() {
        let (key, after) = rest.split_once('=')?;
        let (val, next) = if let Some(q) = after.strip_prefix('"') {
            let end = q.find('"')?;
            (&q[..end], q[end + 1..].trim_start_matches(','))
        } else {
            match after.split_once(',') {
                Some((v, n)) => (v, n),
                None => (after, ""),
            }
        };
        if key.trim().eq_ignore_ascii_case(name) {
            return Some(val);
        }
        rest = next;
    }
    None
}

/// Scan an HLS playlist (master or media) for encryption Ferry cannot handle.
/// Only `METHOD=NONE` and `METHOD=AES-128` with the identity key format are accepted.
pub fn check_hls(text: &str) -> crate::Result<()> {
    for line in text.lines() {
        let line = line.trim();
        let attrs = line
            .strip_prefix("#EXT-X-KEY:")
            .or_else(|| line.strip_prefix("#EXT-X-SESSION-KEY:"))
            .or_else(|| line.strip_prefix("#EXT-X-FAXS-CM:"));
        let Some(attrs) = attrs else { continue };
        let method = attr(attrs, "METHOD").unwrap_or("NONE");
        let format = attr(attrs, "KEYFORMAT");
        if let Some(f) = format {
            if let Some(n) = scheme_name(f) {
                return Err(crate::Error::Drm(format!("{n} key format")));
            }
        }
        match method {
            "NONE" | "AES-128" if format.map_or(true, |f| f.eq_ignore_ascii_case("identity")) => {}
            "NONE" | "AES-128" => return Err(crate::Error::Drm(format!("unknown key format {:?}", format.unwrap()))),
            m => return Err(crate::Error::Drm(format!("EXT-X-KEY METHOD={m}"))),
        }
    }
    Ok(())
}
