use ferry_ipc::DownloadInfo;

/// Parse `500K`, `2M`, `1.5G`, or plain bytes. `0` means unlimited.
pub fn parse_rate(s: &str) -> Result<u64, String> {
    let s = s.trim();
    let (num, mult) = match s.chars().last() {
        Some('k' | 'K') => (&s[..s.len() - 1], 1024.0),
        Some('m' | 'M') => (&s[..s.len() - 1], 1024.0 * 1024.0),
        Some('g' | 'G') => (&s[..s.len() - 1], 1024.0 * 1024.0 * 1024.0),
        _ => (s, 1.0),
    };
    let n: f64 = num.parse().map_err(|_| format!("invalid rate {s:?} (try 500K, 2M)"))?;
    if n < 0.0 {
        return Err("rate cannot be negative".into());
    }
    Ok((n * mult) as u64)
}

pub fn human(bytes: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{bytes} B") } else { format!("{v:.1} {}", U[i]) }
}

pub fn table(rows: &[DownloadInfo]) -> String {
    let mut out = format!("{:>4}  {:<11} {:>6}  {:>10}  {}\n", "ID", "STATUS", "DONE", "SIZE", "NAME");
    for d in rows {
        let pct = match d.size {
            Some(s) if s > 0 => format!("{}%", d.downloaded * 100 / s),
            _ => "-".into(),
        };
        let size = d.size.map(human).unwrap_or_else(|| "?".into());
        out += &format!("{:>4}  {:<11} {:>6}  {:>10}  {}\n", d.id, d.status, pct, size, d.file_name);
        if let Some(e) = &d.error {
            out += &format!("      error: {e}\n");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rates_and_sizes() {
        assert_eq!(parse_rate("500K").unwrap(), 512_000);
        assert_eq!(parse_rate("2m").unwrap(), 2 * 1024 * 1024);
        assert_eq!(parse_rate("1.5M").unwrap(), 1_572_864);
        assert_eq!(parse_rate("0").unwrap(), 0);
        assert!(parse_rate("fast").is_err());
        assert!(parse_rate("-1").is_err());
        assert_eq!(human(512), "512 B");
        assert_eq!(human(1536), "1.5 KB");
    }
}
