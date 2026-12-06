//! Who may connect, and how.

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::Arc;

use rustls_pki_types::pem::PemObject as _;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use subtle::ConstantTimeEq as _;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls;

/// Shortest token accepted from the operator.
pub const MIN_TOKEN: usize = 32;
/// Longest token (the web client's limit).
pub const MAX_TOKEN: usize = 256;

/// The secret a client must present.
#[derive(Clone)]
pub struct Token(String);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(***)")
    }
}

impl Token {
    /// 256 random bits from the OS, as 64 hex digits.
    ///
    /// # Errors
    /// When the OS has no randomness to give.
    pub fn generate() -> Result<Self, String> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|e| format!("no OS randomness: {e}"))?;
        Ok(Self(bytes.iter().fold(
            String::with_capacity(64),
            |mut s, b| {
                let _ = write!(s, "{b:02x}");
                s
            },
        )))
    }

    /// A token chosen by the operator (from a file, so it survives
    /// restarts): [`MIN_TOKEN`] to [`MAX_TOKEN`] letters, digits or `-_.~`,
    /// surrounding whitespace ignored.
    ///
    /// # Errors
    /// When it is too short, too long or has other characters.
    pub fn from_secret(text: &str) -> Result<Self, String> {
        let t = text.trim();
        if !(MIN_TOKEN..=MAX_TOKEN).contains(&t.len()) {
            return Err(format!(
                "a token must be {MIN_TOKEN} to {MAX_TOKEN} characters long"
            ));
        }
        if !t
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~'))
        {
            return Err("a token may contain only letters, digits and -_.~".into());
        }
        Ok(Self(t.to_owned()))
    }

    /// The token's text, for showing to the operator once.
    #[must_use]
    pub fn reveal(&self) -> &str {
        &self.0
    }

    /// Constant-time comparison.
    #[must_use]
    pub fn matches(&self, candidate: &str) -> bool {
        self.0.len() == candidate.len() && bool::from(self.0.as_bytes().ct_eq(candidate.as_bytes()))
    }
}

/// Gateway settings.
#[derive(Clone)]
pub struct Config {
    /// Exact `Origin` values allowed to connect (`scheme://host:port`).
    pub allowed_origins: Vec<String>,
    pub token: Token,
    /// `None`: plain WebSocket (loopback only, see [`check_exposure`]).
    pub tls: Option<TlsAcceptor>,
    /// Most connections served at once.
    pub max_connections: usize,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("allowed_origins", &self.allowed_origins)
            .field("token", &self.token)
            .field("tls", &self.tls.is_some())
            .field("max_connections", &self.max_connections)
            .finish()
    }
}

/// Default for [`Config::max_connections`]: a full set of terminal tabs
/// plus a few command runs.
pub const MAX_CONNECTIONS: usize = 12;

impl Config {
    /// Loopback-friendly defaults: no TLS, [`MAX_CONNECTIONS`].
    #[must_use]
    pub fn new(token: Token, allowed_origins: Vec<String>) -> Self {
        Self {
            allowed_origins,
            token,
            tls: None,
            max_connections: MAX_CONNECTIONS,
        }
    }
}

/// True when the request's `Origin` header is on the allow list. A missing
/// header is refused: browsers always send one on WebSocket handshakes, so
/// another web page cannot drive the gateway from the user's browser.
#[must_use]
pub fn origin_allowed(origin: Option<&str>, allowed: &[String]) -> bool {
    origin.is_some_and(|o| allowed.iter().any(|a| a == o))
}

/// Refuses to listen beyond this machine without TLS: the token and every
/// keystroke would cross the network in the clear.
///
/// # Errors
/// When `bind` is not a loopback address and `tls` is off.
pub fn check_exposure(bind: SocketAddr, tls: bool) -> Result<(), String> {
    if tls || bind.ip().is_loopback() {
        Ok(())
    } else {
        Err(format!(
            "{bind} is reachable from the network; give a TLS certificate and key \
             (--tls-cert, --tls-key) or listen on 127.0.0.1"
        ))
    }
}

/// A TLS acceptor from PEM text: the certificate chain (leaf first) and its
/// private key (PKCS#8, PKCS#1 or SEC1). TLS 1.2 and 1.3 only.
///
/// # Errors
/// When either cannot be read or they do not belong together.
pub fn tls_acceptor(cert_pem: &[u8], key_pem: &[u8]) -> Result<TlsAcceptor, String> {
    let certs = CertificateDer::pem_slice_iter(cert_pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("the certificate cannot be read: {e}"))?;
    if certs.is_empty() {
        return Err("the certificate file has no certificate".into());
    }
    let key = PrivateKeyDer::from_pem_slice(key_pem)
        .map_err(|e| format!("the private key cannot be read: {e}"))?;
    // `ring`: the alternative (`aws-lc-rs`) needs a C toolchain with CMake
    // on every desktop and carries the OpenSSL licence. rustls deprecates
    // `ring`'s provider only for lacking post-quantum key exchange.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| format!("the certificate and key do not work together: {e}"))?;
    Ok(TlsAcceptor::from(Arc::new(config)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_random_hex_and_compare_exactly() {
        let a = Token::generate().unwrap();
        let b = Token::generate().unwrap();
        assert_eq!(a.reveal().len(), 64);
        assert!(a.reveal().chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a.reveal(), b.reveal());
        assert!(a.matches(a.reveal()));
        assert!(!a.matches(b.reveal()));
        assert!(!a.matches(&a.reveal()[..63]));
        assert!(!a.matches(""));
        assert_eq!(format!("{a:?}"), "Token(***)");
    }

    #[test]
    fn operator_tokens_are_checked() {
        let t = Token::from_secret(&format!("  {}\n", "a".repeat(40))).unwrap();
        assert_eq!(t.reveal().len(), 40);
        assert!(Token::from_secret("short").is_err());
        assert!(Token::from_secret(&"a".repeat(MAX_TOKEN + 1)).is_err());
        assert!(Token::from_secret(&format!("{}\"", "a".repeat(40))).is_err());
        assert!(Token::from_secret(&format!("{} b", "a".repeat(40))).is_err());
    }

    #[test]
    fn origins_must_match_exactly() {
        let allowed = vec!["http://127.0.0.1:8080".to_owned()];
        assert!(origin_allowed(Some("http://127.0.0.1:8080"), &allowed));
        assert!(!origin_allowed(Some("http://127.0.0.1:8081"), &allowed));
        assert!(!origin_allowed(Some("http://evil.example"), &allowed));
        assert!(!origin_allowed(
            Some("http://127.0.0.1:8080.evil.example"),
            &allowed
        ));
        assert!(!origin_allowed(None, &allowed));
    }

    #[test]
    fn the_network_needs_tls() {
        let lo = "127.0.0.1:7681".parse().unwrap();
        let lo6 = "[::1]:7681".parse().unwrap();
        let any = "0.0.0.0:7681".parse().unwrap();
        assert!(check_exposure(lo, false).is_ok());
        assert!(check_exposure(lo6, false).is_ok());
        assert!(check_exposure(any, false).is_err());
        assert!(check_exposure(any, true).is_ok());
    }

    #[test]
    fn bad_tls_material_is_refused() {
        assert!(tls_acceptor(b"", b"").is_err());
        assert!(
            tls_acceptor(
                b"-----BEGIN CERTIFICATE-----\nnope\n-----END CERTIFICATE-----\n",
                b""
            )
            .is_err()
        );
    }
}
