//! Batch URL patterns (`file[001-100].zip`, `img_[a-c].png`) and URL list import/export.
use crate::{Error, Result};

/// Upper bound on one pattern's expansion, so a typo like `[0-99999999]` cannot hang the app.
pub const MAX_EXPANSION: usize = 100_000;

enum Part {
    Lit(String),
    Set(Vec<String>),
}

/// Parse the inside of `[...]`; `None` means "not a range, keep it literal".
fn parse_range(inner: &str) -> Option<Result<Vec<String>>> {
    let (body, step) = match inner.split_once(':') {
        Some((b, s)) => (b, Some(s)),
        None => (inner, None),
    };
    let (a, b) = body.split_once('-')?;
    let step = match step {
        None => 1usize,
        Some(s) => match s.parse::<usize>() {
            Ok(n) if n > 0 => n,
            _ => return Some(Err(Error::Invalid(format!("bad step in [{inner}]")))),
        },
    };
    let digits = |x: &str| !x.is_empty() && x.bytes().all(|c| c.is_ascii_digit());
    if digits(a) && digits(b) {
        let (lo, hi) = (a.parse::<u64>().ok()?, b.parse::<u64>().ok()?);
        if lo > hi {
            return Some(Err(Error::Invalid(format!("range [{inner}] runs backwards"))));
        }
        if (hi - lo) / step as u64 >= MAX_EXPANSION as u64 {
            return Some(Err(Error::Invalid(format!("range [{inner}] is too large"))));
        }
        let width = if a.starts_with('0') && a.len() > 1 { a.len() } else { 0 };
        let v = (lo..=hi).step_by(step).map(|n| format!("{n:0width$}")).collect();
        return Some(Ok(v));
    }
    let single = |x: &str| x.len() == 1 && x.as_bytes()[0].is_ascii_alphabetic();
    if single(a) && single(b) {
        let (lo, hi) = (a.as_bytes()[0], b.as_bytes()[0]);
        if lo.is_ascii_lowercase() != hi.is_ascii_lowercase() {
            return Some(Err(Error::Invalid(format!("range [{inner}] mixes upper and lower case"))));
        }
        if lo > hi {
            return Some(Err(Error::Invalid(format!("range [{inner}] runs backwards"))));
        }
        return Some(Ok((lo..=hi).step_by(step).map(|c| (c as char).to_string()).collect()));
    }
    None
}

/// Expand every `[start-end]` (numbers keep their zero padding, letters are a-z / A-Z,
/// optional `:step`) into the cartesian product. The first range varies slowest.
/// Brackets that are not ranges (an IPv6 host, say) stay literal.
pub fn expand(pattern: &str) -> Result<Vec<String>> {
    let mut parts: Vec<Part> = Vec::new();
    let mut lit = String::new();
    let mut rest = pattern;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find(']').map(|i| i + open) else { break };
        match parse_range(&rest[open + 1..close]) {
            Some(r) => {
                lit.push_str(&rest[..open]);
                if !lit.is_empty() {
                    parts.push(Part::Lit(std::mem::take(&mut lit)));
                }
                parts.push(Part::Set(r?));
            }
            None => lit.push_str(&rest[..=close]),
        }
        rest = &rest[close + 1..];
    }
    lit.push_str(rest);
    if !lit.is_empty() {
        parts.push(Part::Lit(lit));
    }
    let mut total: usize = 1;
    for p in &parts {
        if let Part::Set(v) = p {
            total = total.saturating_mul(v.len());
            if total > MAX_EXPANSION {
                return Err(Error::Invalid(format!("pattern expands to more than {MAX_EXPANSION} URLs")));
            }
        }
    }
    let mut out = vec![String::new()];
    for p in &parts {
        match p {
            Part::Lit(s) => out.iter_mut().for_each(|o| o.push_str(s)),
            Part::Set(vals) => {
                let mut next = Vec::with_capacity(out.len() * vals.len());
                for o in &out {
                    for v in vals {
                        next.push(format!("{o}{v}"));
                    }
                }
                out = next;
            }
        }
    }
    Ok(out)
}

/// One URL per line; blank lines and lines starting with `#` are ignored.
pub fn parse_list(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_owned).collect()
}

pub fn format_list<S: AsRef<str>>(urls: &[S]) -> String {
    urls.iter().map(|u| format!("{}\n", u.as_ref())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_range_keeps_zero_padding() {
        let v = expand("http://h/file[001-100].zip").unwrap();
        assert_eq!(v.len(), 100);
        assert_eq!(v[0], "http://h/file001.zip");
        assert_eq!(v[9], "http://h/file010.zip");
        assert_eq!(v[99], "http://h/file100.zip");
    }
    #[test]
    fn unpadded_range() {
        assert_eq!(expand("a[8-11]").unwrap(), vec!["a8", "a9", "a10", "a11"]);
    }
    #[test]
    fn letter_ranges() {
        assert_eq!(expand("x[a-c]").unwrap(), vec!["xa", "xb", "xc"]);
        assert_eq!(expand("x[A-B]").unwrap(), vec!["xA", "xB"]);
    }
    #[test]
    fn multiple_ranges_are_a_cartesian_product_first_varies_slowest() {
        assert_eq!(expand("[1-2]/[a-b]").unwrap(), vec!["1/a", "1/b", "2/a", "2/b"]);
    }
    #[test]
    fn step() {
        assert_eq!(expand("p[1-9:4]").unwrap(), vec!["p1", "p5", "p9"]);
    }
    #[test]
    fn no_pattern_is_identity_and_non_ranges_stay_literal() {
        assert_eq!(expand("http://h/a.zip").unwrap(), vec!["http://h/a.zip"]);
        assert_eq!(expand("http://[::1]:8080/a").unwrap(), vec!["http://[::1]:8080/a"]);
    }
    #[test]
    fn bad_ranges_are_errors() {
        assert!(expand("a[5-1]").is_err());
        assert!(expand("a[0-99999999]").is_err());
        assert!(expand("a[1-10:0]").is_err());
        assert!(expand("a[1-5][1-5][1-5][1-5][1-5][1-5][1-5]").is_ok()); // 78125 < cap
        assert!(expand("a[1-9][1-9][1-9][1-9][1-9][1-9]").is_err()); // 531441 > cap
    }
    #[test]
    fn list_parsing_skips_blanks_and_comments() {
        let t = "# my list\nhttp://a/1\n\n  http://b/2  \r\n#skip\nhttp://c/3";
        assert_eq!(parse_list(t), vec!["http://a/1", "http://b/2", "http://c/3"]);
    }
    #[test]
    fn list_format_round_trips() {
        let urls = vec!["http://a/1".to_string(), "http://b/2".to_string()];
        assert_eq!(parse_list(&format_list(&urls)), urls);
        assert!(format_list(&urls).ends_with('\n'));
    }
}
