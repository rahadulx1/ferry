use crate::{Error, Result};
use reqwest::{header, Client, RequestBuilder};

/// Per-download network settings. Headers are applied per request (not as client
/// defaults) so reqwest strips Authorization/Cookie on cross-host redirects.
#[derive(Debug, Clone, Default)]
pub struct NetOptions {
    pub headers: Vec<(String, String)>,
    pub referrer: Option<String>,
    pub user_agent: Option<String>,
    /// Raw `Cookie` header value.
    pub cookies: Option<String>,
    pub basic_auth: Option<(String, String)>,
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

    pub fn build_client(&self) -> Result<Client> {
        let mut b = Client::builder()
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
