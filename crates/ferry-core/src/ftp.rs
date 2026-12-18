//! Plain FTP downloads over one connection, with `REST` resume. (FTPS is not supported yet.)
use crate::download::{ensure_space, DownloadOptions, Progress};
use crate::limiter::Limiter;
use crate::net::NetOptions;
use crate::probe::ProbeInfo;
use crate::{Error, Result};
use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use suppaftp::tokio::AsyncFtpStream;
use suppaftp::types::FileType;
use tokio::io::AsyncReadExt;

pub fn is_ftp(url: &str) -> bool {
    url.len() > 6 && url[..6].eq_ignore_ascii_case("ftp://")
}

pub fn is_ftps(url: &str) -> bool {
    url.len() > 7 && url[..7].eq_ignore_ascii_case("ftps://")
}

pub fn unsupported_ftps() -> Error {
    Error::Invalid("FTPS (ftps://) is not supported yet; use ftp://".into())
}

struct Target {
    host: String,
    port: u16,
    user: String,
    pass: String,
    /// Relative to the login directory, as RFC 1738 specifies.
    path: String,
}

fn parse(url: &str, net: &NetOptions) -> Result<Target> {
    let u = url::Url::parse(url).map_err(|e| Error::Invalid(format!("bad FTP URL: {e}")))?;
    let host = u.host_str().ok_or_else(|| Error::Invalid("FTP URL has no host".into()))?.to_owned();
    let dec = |s: &str| percent_decode(s);
    let (user, pass) = if !u.username().is_empty() {
        (dec(u.username()), dec(u.password().unwrap_or("")))
    } else if let Some((u, p)) = &net.basic_auth {
        (u.clone(), p.clone())
    } else {
        ("anonymous".into(), "anonymous@".into())
    };
    let path = dec(u.path().strip_prefix('/').unwrap_or(u.path()));
    if path.is_empty() || path.ends_with('/') {
        return Err(Error::Invalid("FTP URL must point at a file".into()));
    }
    Ok(Target { host, port: u.port().unwrap_or(21), user, pass, path })
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn ftp_err(e: suppaftp::FtpError) -> Error {
    Error::External(format!("ftp: {e}"))
}

async fn connect(t: &Target) -> Result<AsyncFtpStream> {
    let addr = format!("{}:{}", t.host, t.port);
    let mut ftp = tokio::time::timeout(Duration::from_secs(30), AsyncFtpStream::connect(addr))
        .await
        .map_err(|_| Error::Timeout("connecting to the FTP server"))?
        .map_err(ftp_err)?;
    ftp.login(t.user.as_str(), t.pass.as_str()).await.map_err(|e| Error::External(format!("ftp login failed: {e}")))?;
    ftp.transfer_type(FileType::Binary).await.map_err(ftp_err)?;
    Ok(ftp)
}

fn file_name(path: &str) -> String {
    path.rsplit('/').find(|s| !s.is_empty()).unwrap_or("download").to_owned()
}

/// Size (via `SIZE`) and file name.
pub async fn probe(url: &str, net: &NetOptions) -> Result<ProbeInfo> {
    let t = parse(url, net)?;
    let mut ftp = connect(&t).await?;
    let size = ftp.size(&t.path).await.map_err(ftp_err)? as u64;
    let _ = ftp.quit().await;
    Ok(ProbeInfo { size: Some(size), accepts_ranges: true, etag: None, last_modified: None, file_name: file_name(&t.path) })
}

fn sidecar(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".ferry");
    PathBuf::from(s)
}

/// One attempt: connect, resume from the partial file's length, stream to the end.
async fn attempt(t: &Target, dest: &Path, part: &Path, opts: &DownloadOptions, started: &mut Instant) -> Result<()> {
    let mut ftp = connect(t).await?;
    let size = ftp.size(&t.path).await.ok().map(|s| s as u64);
    let mut offset = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    if let Some(sz) = size {
        if offset > sz {
            offset = 0; // the file shrank: start over
        }
        ensure_space(dest, sz - offset)?;
    }
    if offset > 0 {
        ftp.resume_transfer(offset as usize).await.map_err(ftp_err)?; // REST goes out with RETR
    }
    let mut file = OpenOptions::new().create(true).truncate(false).write(true).open(part)?;
    file.set_len(offset)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut stream = match ftp.retr_as_stream(&t.path).await {
        Ok(s) => s,
        // the server refused REST: drop the partial file so the next attempt starts clean
        Err(suppaftp::FtpError::UnexpectedResponse(r)) if offset > 0 && matches!(r.status.code(), 500..=502 | 504) => {
            tracing::info!("FTP server refused REST; restarting");
            drop(file);
            let _ = std::fs::remove_file(part);
            return Err(Error::ShortRead);
        }
        Err(e) => return Err(ftp_err(e)),
    };
    let mut local: Option<Limiter> = None;
    let mut buf = vec![0u8; 64 * 1024];
    let mut got = offset;
    let (mut last_t, mut last_bytes) = (Instant::now(), got);
    loop {
        if opts.cancel.load(Ordering::SeqCst) {
            file.sync_data()?;
            return Err(Error::Cancelled); // partial file stays for the next resume
        }
        let n = tokio::time::timeout(Duration::from_secs(60), stream.read(&mut buf))
            .await
            .map_err(|_| Error::Timeout("reading from the FTP server"))??;
        if n == 0 {
            break;
        }
        if let Some(l) = &opts.global_limiter {
            l.acquire(n as u64).await;
        }
        if let Some(r) = opts.speed_limit.filter(|r| *r > 0) {
            local.get_or_insert_with(|| Limiter::new(r)).acquire(n as u64).await;
        }
        file.write_all(&buf[..n])?;
        got += n as u64;
        if let Some(cb) = &opts.on_progress {
            let dt = last_t.elapsed();
            if dt >= Duration::from_millis(250) || Some(got) == size {
                cb(Progress { downloaded: got, total: size, speed_bps: ((got - last_bytes) as f64 / dt.as_secs_f64().max(0.001)) as u64, segments: vec![], connections: 1 });
                last_t = Instant::now();
                last_bytes = got;
            }
        }
    }
    file.sync_data()?;
    *started = Instant::now();
    let finished = stream.finish().await;
    if let Some(sz) = size {
        if got != sz {
            return Err(Error::ShortRead); // dropped early: the partial file is kept and resumed
        }
    }
    finished.map_err(ftp_err)?;
    let _ = ftp.quit().await;
    Ok(())
}

pub async fn download(url: &str, dest: &Path, opts: &DownloadOptions) -> Result<PathBuf> {
    let t = parse(url, &opts.net)?;
    let part = sidecar(dest);
    let mut tries = 0u32;
    let mut delay = opts.backoff_base;
    let mut started = Instant::now();
    loop {
        match attempt(&t, dest, &part, opts, &mut started).await {
            Ok(()) => break,
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            // credentials and missing files will not fix themselves
            Err(e @ (Error::Invalid(_) | Error::DiskFull { .. })) => return Err(e),
            Err(Error::External(m)) if m.contains("login failed") || m.contains("550") => return Err(Error::External(m)),
            Err(e) => {
                tries += 1;
                if tries > opts.max_retries {
                    return Err(e);
                }
                tracing::warn!("FTP transfer interrupted ({e}); retry {tries}");
                tokio::time::sleep(delay).await;
                delay = delay.saturating_mul(2);
            }
        }
    }
    if let Some(c) = &opts.checksum {
        if let Err(e) = c.verify(&part) {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    }
    std::fs::rename(&part, dest)?;
    Ok(dest.to_owned())
}
