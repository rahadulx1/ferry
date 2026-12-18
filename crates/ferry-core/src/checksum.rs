use crate::{Error, Result};
use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algo {
    Md5,
    Sha1,
    Sha256,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checksum {
    pub algo: Algo,
    pub hex: String,
}

impl Checksum {
    /// Parse `sha256:<hex>`, `sha1:<hex>` or `md5:<hex>`.
    pub fn parse(s: &str) -> Result<Self> {
        let (a, h) = s.split_once(':').ok_or_else(|| Error::Invalid("checksum must be algo:hex".into()))?;
        let algo = match a.to_ascii_lowercase().as_str() {
            "md5" => Algo::Md5,
            "sha1" | "sha-1" => Algo::Sha1,
            "sha256" | "sha-256" => Algo::Sha256,
            other => return Err(Error::Invalid(format!("unknown checksum algorithm {other}"))),
        };
        Ok(Self { algo, hex: h.trim().to_ascii_lowercase() })
    }

    /// Read a `.sha256` sidecar: a bare 64-digit hash, or `sha256sum` lines (`<hash>  <name>`).
    /// With several lines, the one naming `file_name` is used.
    pub fn from_sidecar_text(text: &str, file_name: &str) -> Option<Self> {
        let valid = |h: &str| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit());
        let mk = |h: &str| Some(Self { algo: Algo::Sha256, hex: h.to_ascii_lowercase() });
        let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        for l in &lines {
            let mut it = l.splitn(2, char::is_whitespace);
            let (hash, rest) = (it.next()?, it.next().map(|r| r.trim().trim_start_matches('*')));
            if !valid(hash) {
                continue;
            }
            match rest {
                None if lines.len() == 1 => return mk(hash),
                Some(name) if name == file_name || name.rsplit('/').next() == Some(file_name) => return mk(hash),
                _ => {}
            }
        }
        None
    }

    pub fn compute(algo: Algo, path: &Path) -> Result<String> {
        fn run<D: Digest>(path: &Path) -> Result<String> {
            let mut f = std::fs::File::open(path)?;
            let mut d = D::new();
            let mut buf = vec![0u8; 1 << 20];
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                d.update(&buf[..n]);
            }
            Ok(d.finalize().iter().map(|b| format!("{b:02x}")).collect())
        }
        match algo {
            Algo::Md5 => run::<Md5>(path),
            Algo::Sha1 => run::<Sha1>(path),
            Algo::Sha256 => run::<Sha256>(path),
        }
    }

    pub fn verify(&self, path: &Path) -> Result<()> {
        let actual = Self::compute(self.algo, path)?;
        if actual == self.hex {
            Ok(())
        } else {
            Err(Error::ChecksumMismatch { expected: self.hex.clone(), actual })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_vectors() {
        let p = std::env::temp_dir().join(format!("ferry-ck-{}", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        let c = |s: &str| Checksum::parse(s).unwrap().verify(&p);
        assert!(c("md5:900150983cd24fb0d6963f7d28e17f72").is_ok());
        assert!(c("sha1:a9993e364706816aba3e25717850c26c9cd0d89d").is_ok());
        assert!(c("sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").is_ok());
        assert!(matches!(c("md5:00"), Err(Error::ChecksumMismatch { .. })));
        assert!(Checksum::parse("crc32:1").is_err());
        let _ = std::fs::remove_file(p);
    }
}
