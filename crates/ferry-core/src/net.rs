use crate::{Error, Result};
use crate::digest::{Challenge, DigestState};
use reqwest::{header, Client, RequestBuilder, Response};
use std::sync::Arc;

/// Per-download network settings. Headers are applied per request (not as client
/// defaults) so reqwest strips Authorization/Cookie on cross-host redirects.
#[derive(Debug, Clone, Default)]
pub struct NetOptions {
    pub headers: Vec<(String, String)>,
    pub referrer: Option<String>,
    pub user_agent: Option<String>,
    /// Raw `Cookie` header value.
    pub cookies: Option<String>,
    /// Site login. Sent as Basic up front; if the server answers 401 with a Digest
    /// challenge (MD5 or SHA-256) the request is repeated with a Digest response.
    pub basic_auth: Option<(String, String)>,
    /// Digest challenge and nonce counter, shared by clones so one download answers it once.
    pub digest: Arc<DigestState>,
    /// `http://`, `https://` or `socks5://` proxy URL. `None` = system proxy settings.
    pub proxy: Option<String>,
}

impl NetOptions {
    pub fn apply(&self, mut rb: RequestBuilder) -> RequestBuilder {
        for (k, v) in &self.headers {
            rb = rb.header(k, v);
        }
        if let Some(r) = &self.referrer {
            rb = rb.header(header::REFERER, r);
        }
        if let Some(c) = &self.cookies {
            rb = rb.header(header::COOKIE, c);
        }
        if let Some((u, p)) = &self.basic_auth {
            rb = rb.basic_auth(u, Some(p));
        }
        rb
    }

    /// Apply these options, send, and answer a Digest challenge if the server issues one.
    pub async fn send(&self, rb: RequestBuilder) -> reqwest::Result<Response> {
        let (client, req) = self.apply(rb).build_split();
        let mut req = req?;
        let creds = self.basic_auth.as_ref();
        let uri = |r: &reqwest::Request| match r.url().query() {
            Some(q) => format!("{}?{q}", r.url().path()),
            None => r.url().path().to_owned(),
        };
        let sign = |r: &mut reqwest::Request| {
            if let Some((u, p)) = creds {
                if let Some(h) = self.digest.header(u, p, r.method().as_str(), &uri(r)) {
                    if let Ok(v) = header::HeaderValue::from_str(&h) {
                        r.headers_mut().insert(header::AUTHORIZATION, v);
                    }
                }
            }
        };
        sign(&mut req);
        let retry = creds.and_then(|_| req.try_clone());
        let resp = client.execute(req).await?;
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            if let Some(mut retry) = retry {
                let offers: Vec<String> =
                    resp.headers().get_all(header::WWW_AUTHENTICATE).iter().filter_map(|v| v.to_str().ok()).map(str::to_owned).collect();
                if let Some(c) = Challenge::from_headers(&offers) {
                    self.digest.set(c);
                    sign(&mut retry);
                    return client.execute(retry).await;
                }
            }
        }
        Ok(resp)
    }

    pub fn build_client(&self) -> Result<Client> {
        // HTTP/1.1 only: with HTTP/2 reqwest multiplexes every range request to a host
        // over ONE TCP connection, so "8 connections" would share one congestion window
        // and segmenting would gain nothing. Separate connections are the whole point.
        let mut b = Client::builder()
            .http1_only()
            .tcp_nodelay(true)
            .pool_max_idle_per_host(32)
            .connect_timeout(std::time::Duration::from_secs(30))
            .read_timeout(std::time::Duration::from_secs(60)); // stalled servers fail and get retried
        if let Some(ua) = &self.user_agent {
            b = b.user_agent(ua);
        }
        if let Some(p) = &self.proxy {
            let proxy = reqwest::Proxy::all(p).map_err(|e| Error::Invalid(format!("proxy: {e}")))?;
            b = b.proxy(proxy);
        }
        Ok(b.build()?)
    }
}
