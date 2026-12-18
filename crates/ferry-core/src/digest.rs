//! HTTP Digest authentication (RFC 2617 / RFC 7616) with MD5 and SHA-256.
use md5::Md5;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alg {
    Md5,
    Md5Sess,
    Sha256,
    Sha256Sess,
}

impl Alg {
    fn name(self) -> &'static str {
        match self {
            Alg::Md5 => "MD5",
            Alg::Md5Sess => "MD5-sess",
            Alg::Sha256 => "SHA-256",
            Alg::Sha256Sess => "SHA-256-sess",
        }
    }
    fn parse(s: &str) -> Option<Alg> {
        match s.to_ascii_uppercase().as_str() {
            "MD5" => Some(Alg::Md5),
            "MD5-SESS" => Some(Alg::Md5Sess),
            "SHA-256" => Some(Alg::Sha256),
            "SHA-256-SESS" => Some(Alg::Sha256Sess),
            _ => None,
        }
    }
    fn strength(self) -> u8 {
        match self {
            Alg::Md5 | Alg::Md5Sess => 0,
            Alg::Sha256 | Alg::Sha256Sess => 1,
        }
    }
    fn hash(self, s: &str) -> String {
        let bytes: Vec<u8> = match self {
            Alg::Md5 | Alg::Md5Sess => Md5::digest(s.as_bytes()).to_vec(),
            Alg::Sha256 | Alg::Sha256Sess => Sha256::digest(s.as_bytes()).to_vec(),
        };
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }
    fn sess(self) -> bool {
        matches!(self, Alg::Md5Sess | Alg::Sha256Sess)
    }
}

/// A parsed `WWW-Authenticate: Digest ...` challenge.
#[derive(Debug, Clone, PartialEq)]
pub struct Challenge {
    realm: String,
    nonce: String,
    opaque: Option<String>,
    alg: Alg,
    qop_auth: bool,
}

/// Split `a=b, c="d,e"` into pairs, honouring quotes.
fn params(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let Some((k, after)) = rest.split_once('=') else { break };
        let after = after.trim_start();
        let (v, next) = if let Some(q) = after.strip_prefix('"') {
            let mut val = String::new();
            let mut chars = q.char_indices();
            let mut end = q.len();
            while let Some((i, c)) = chars.next() {
                match c {
                    '\\' => {
                        if let Some((_, n)) = chars.next() {
                            val.push(n);
                        }
                    }
                    '"' => {
                        end = i + 1;
                        break;
                    }
                    c => val.push(c),
                }
            }
            (val, &q[end..])
        } else {
            let end = after.find(',').unwrap_or(after.len());
            (after[..end].trim().to_owned(), &after[end..])
        };
        out.push((k.trim().to_ascii_lowercase(), v));
        rest = next.trim_start_matches([',', ' ']);
    }
    out
}

impl Challenge {
    pub fn parse(header: &str) -> Option<Challenge> {
        let h = header.trim();
        let (scheme, rest) = h.split_once(char::is_whitespace)?;
        if !scheme.eq_ignore_ascii_case("digest") {
            return None;
        }
        let p = params(rest);
        let get = |k: &str| p.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        let alg = match get("algorithm") {
            Some(a) => Alg::parse(&a)?, // SHA-512-256 and friends: unsupported
            None => Alg::Md5,
        };
        // "auth-int" needs the body hash; only plain "auth" is offered by us
        let qop_auth = get("qop").is_some_and(|q| q.split(',').any(|x| x.trim() == "auth"));
        if get("qop").is_some() && !qop_auth {
            return None;
        }
        Some(Challenge { realm: get("realm")?, nonce: get("nonce")?, opaque: get("opaque"), alg, qop_auth })
    }

    /// The best usable challenge among several `WWW-Authenticate` headers (SHA-256 over MD5).
    pub fn from_headers<S: AsRef<str>>(values: &[S]) -> Option<Challenge> {
        values.iter().filter_map(|v| Challenge::parse(v.as_ref())).max_by_key(|c| c.alg.strength())
    }

    pub fn algorithm_name(&self) -> &'static str {
        self.alg.name()
    }

    /// The `Authorization` header value for one request.
    pub fn authorization(&self, user: &str, pass: &str, method: &str, uri: &str, nc: u32, cnonce: &str) -> String {
        let a = self.alg;
        let mut ha1 = a.hash(&format!("{user}:{}:{pass}", self.realm));
        if a.sess() {
            ha1 = a.hash(&format!("{ha1}:{}:{cnonce}", self.nonce));
        }
        let ha2 = a.hash(&format!("{method}:{uri}"));
        let nc_s = format!("{nc:08x}");
        let response = if self.qop_auth {
            a.hash(&format!("{ha1}:{}:{nc_s}:{cnonce}:auth:{ha2}", self.nonce))
        } else {
            a.hash(&format!("{ha1}:{}:{ha2}", self.nonce))
        };
        let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let mut h = format!(
            "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{}\", algorithm={}, response=\"{response}\"",
            q(user),
            q(&self.realm),
            q(&self.nonce),
            q(uri),
            a.name()
        );
        if let Some(o) = &self.opaque {
            h.push_str(&format!(", opaque=\"{}\"", q(o)));
        }
        if self.qop_auth {
            h.push_str(&format!(", qop=auth, nc={nc_s}, cnonce=\"{cnonce}\""));
        }
        h
    }
}

/// The challenge a server gave us plus the request counter, shared by every request of a download.
#[derive(Debug, Default)]
pub struct DigestState {
    challenge: Mutex<Option<Challenge>>,
    nc: AtomicU32,
}

fn cnonce() -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let seed = format!("{t}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    Sha256::digest(seed.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

impl DigestState {
    pub fn set(&self, c: Challenge) {
        *self.challenge.lock().unwrap() = Some(c);
        self.nc.store(0, Ordering::SeqCst);
    }

    /// Header for the next request, if a challenge is known.
    pub fn header(&self, user: &str, pass: &str, method: &str, uri: &str) -> Option<String> {
        let c = self.challenge.lock().unwrap().clone()?;
        let nc = self.nc.fetch_add(1, Ordering::SeqCst) + 1;
        Some(c.authorization(user, pass, method, uri, nc, &cnonce()))
    }
}
