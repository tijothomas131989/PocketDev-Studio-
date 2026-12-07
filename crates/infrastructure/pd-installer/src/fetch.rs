//! Fetching bytes over HTTP(S), from an offset.

use std::io::{self, Read};
use std::sync::Arc;
use std::time::Duration;

/// A response body, and where in the file it starts.
pub struct Body {
    /// The file offset of the body's first byte: the requested offset if
    /// the server honoured it, else 0 (it sent the whole file).
    pub start: u64,
    /// The complete file's size, when the server said.
    pub total: Option<u64>,
    pub reader: Box<dyn Read + Send>,
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Body")
            .field("start", &self.start)
            .field("total", &self.total)
            .finish_non_exhaustive()
    }
}

/// Where bytes come from. [`HttpFetch`] in the app; tests may use others.
pub trait Fetch: Send + Sync {
    /// Starts fetching `url` at byte `offset` (0: from the start).
    ///
    /// # Errors
    /// Network failures and unexpected responses, with a reason for the
    /// user.
    fn open(&self, url: &str, offset: u64) -> io::Result<Body>;
}

/// No byte for this long: the transfer has stalled.
pub const READ_TIMEOUT: Duration = Duration::from_mins(1);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// HTTPS with rustls (ring), Mozilla's root certificates and any extra PEM
/// roots named by `SSL_CERT_FILE` (for networks that inspect TLS). Proxies
/// come from the usual environment variables (`HTTPS_PROXY`, `NO_PROXY`).
/// Responses are never decompressed: the bytes are checked as they are.
#[derive(Debug)]
pub struct HttpFetch {
    agent: ureq::Agent,
    agent_local: ureq::Agent,
}

fn roots() -> Vec<ureq::tls::Certificate<'static>> {
    let mut roots: Vec<_> = webpki_root_certs::TLS_SERVER_ROOT_CERTS
        .iter()
        .map(|c| ureq::tls::Certificate::from_der(c.as_ref()).to_owned())
        .collect();
    if let Some(file) = std::env::var_os("SSL_CERT_FILE") {
        match std::fs::read(&file) {
            Ok(pem) => {
                let before = roots.len();
                roots.extend(ureq::tls::parse_pem(&pem).filter_map(|item| match item {
                    Ok(ureq::tls::PemItem::Certificate(c)) => Some(c),
                    _ => None,
                }));
                tracing::info!(
                    target: "pd::install",
                    "trusting {} extra root certificates from SSL_CERT_FILE",
                    roots.len() - before
                );
            }
            Err(e) => tracing::warn!(target: "pd::install", "SSL_CERT_FILE unreadable: {e}"),
        }
    }
    roots
}

impl HttpFetch {
    #[must_use]
    pub fn new() -> Self {
        // `ring`: the alternative (`aws-lc-rs`) needs a C toolchain with
        // CMake on every desktop and carries the OpenSSL licence. rustls
        // deprecates `ring`'s provider only for lacking post-quantum key
        // exchange (as in pd-gateway).
        #[allow(deprecated)]
        let crypto = Arc::new(rustls::crypto::ring::default_provider());
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .root_certs(ureq::tls::RootCerts::from(roots()))
            .unversioned_rustls_crypto_provider(crypto)
            .build();
        let build = |https_only: bool| {
            ureq::Agent::config_builder()
                .tls_config(tls.clone())
                .https_only(https_only)
                .http_status_as_error(false)
                .max_redirects(10)
                .timeout_connect(Some(CONNECT_TIMEOUT))
                .timeout_recv_response(Some(READ_TIMEOUT))
                .timeout_per_read(Some(READ_TIMEOUT))
                .user_agent(concat!("PocketDev-Studio/", env!("CARGO_PKG_VERSION")))
                .build()
                .new_agent()
        };
        Self {
            // A redirect may never lead from https to plain http.
            agent: build(true),
            // `http://127.0.0.1` (tests, a local mirror): validated by the
            // request, never reached from an https URL.
            agent_local: build(false),
        }
    }
}

impl Default for HttpFetch {
    fn default() -> Self {
        Self::new()
    }
}

/// `bytes 100-199/1000` → (100, Some(1000)).
fn content_range(value: &str) -> Option<(u64, Option<u64>)> {
    let rest = value.trim().strip_prefix("bytes ")?;
    let (range, total) = rest.split_once('/')?;
    let (first, _) = range.split_once('-')?;
    let total = if total == "*" {
        None
    } else {
        Some(total.parse().ok()?)
    };
    Some((first.parse().ok()?, total))
}

fn other(msg: String) -> io::Error {
    io::Error::other(msg)
}

impl Fetch for HttpFetch {
    fn open(&self, url: &str, offset: u64) -> io::Result<Body> {
        let agent = if url.starts_with("https://") {
            &self.agent
        } else {
            &self.agent_local
        };
        let mut req = agent.get(url).header("Accept-Encoding", "identity");
        if offset > 0 {
            req = req.header("Range", format!("bytes={offset}-"));
        }
        let response = req.call().map_err(|e| other(format!("{e}")))?;
        let status = response.status().as_u16();
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let length: Option<u64> = header("content-length").and_then(|v| v.parse().ok());
        let (start, total) = match status {
            200 => (0, length),
            206 => {
                let (first, total) = header("content-range")
                    .as_deref()
                    .and_then(content_range)
                    .ok_or_else(|| {
                        other("partial response without a usable Content-Range".into())
                    })?;
                if first != offset {
                    return Err(other(format!(
                        "asked to resume at byte {offset}, the server sent from {first}"
                    )));
                }
                (first, total)
            }
            // The range starts at or past the end: the file is complete, or
            // changed. Either way, fetch it whole and let the digest decide.
            416 if offset > 0 => return self.open(url, 0),
            s => {
                return Err(other(format!(
                    "the server answered {s} {}",
                    response.status().canonical_reason().unwrap_or("")
                )));
            }
        };
        let reader = response.into_body().into_reader();
        Ok(Body {
            start,
            total,
            reader: Box::new(reader),
        })
    }
}

impl pd_ports::TextFetch for HttpFetch {
    fn fetch_text(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
        if !url.starts_with("https://") {
            return Err("only https:// addresses can be fetched".into());
        }
        let body = self.open(url, 0).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        let limit = u64::try_from(max_bytes)
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        body.reader
            .take(limit)
            .read_to_end(&mut out)
            .map_err(|e| e.to_string())?;
        if out.len() > max_bytes {
            return Err(format!("the file is larger than {} KB", max_bytes / 1024));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::content_range;

    #[test]
    fn content_ranges() {
        assert_eq!(content_range("bytes 100-199/1000"), Some((100, Some(1000))));
        assert_eq!(content_range("bytes 0-0/*"), Some((0, None)));
        assert_eq!(content_range("bytes */1000"), None);
        assert_eq!(content_range("items 1-2/3"), None);
    }
}
