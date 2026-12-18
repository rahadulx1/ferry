//! Browser native messaging framing: a 32-bit length in *native* byte order, then JSON.
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Browsers accept at most 1 MB from a host; they may send far more, but we cap input too.
pub const MAX_TO_BROWSER: usize = 1024 * 1024;
pub const MAX_FROM_BROWSER: usize = 8 * 1024 * 1024;

pub async fn read_message<R: AsyncRead + Unpin>(r: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_ne_bytes(len) as usize;
    if n > MAX_FROM_BROWSER {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "message too large"));
    }
    let mut body = vec![0u8; n];
    r.read_exact(&mut body).await?;
    Ok(Some(body))
}

pub async fn write_message<W: AsyncWrite + Unpin>(w: &mut W, body: &[u8]) -> std::io::Result<()> {
    if body.len() > MAX_TO_BROWSER {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "reply exceeds 1 MB"));
    }
    w.write_all(&(body.len() as u32).to_ne_bytes()).await?;
    w.write_all(body).await?;
    w.flush().await
}
