//! Spike S1.3: a WebSocket gateway that gives a browser a shell.
//!
//! Browsers cannot spawn processes or open a PTY, so on the web the terminal
//! runs on a machine the user controls, through this gateway
//! (`FOUNDATION_PLAN` §1.2 #1). The spike answers: does the byte stream work
//! end to end from the wasm client, how fast is a keystroke's echo, and what
//! does the security boundary need?
//!
//! ## Protocol
//! - Binary frames carry terminal bytes, in both directions.
//! - Text frames carry JSON control messages from the client:
//!   `{"type":"auth","token":"…"}` (must be the first message, within
//!   [`AUTH_TIMEOUT`]) and `{"type":"resize","cols":80,"rows":24}`.
//!
//! ## Security (spike level; Stage 2 hardens it)
//! - Listens on loopback by default.
//! - The handshake is refused (HTTP 403) unless `Origin` is on the allow
//!   list, so another web page cannot drive the shell from the user's
//!   browser (cross-site WebSocket hijacking).
//! - A random 256-bit token, printed once at start, must be the first
//!   message; it is compared in constant time. It never travels in the URL
//!   query (the client reads it from the URL fragment, which browsers do not
//!   send).
//! - Messages are capped at [`MAX_MESSAGE`]; sessions are capped at
//!   [`MAX_SESSIONS`]; the shell is killed when the socket closes.
//! - No TLS: loopback only. A gateway reachable from a network needs TLS
//!   and real user authentication (Stage 2).

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use subtle::ConstantTimeEq as _;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

/// How long a client has to authenticate after connecting.
pub const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
/// Largest message accepted, either direction.
pub const MAX_MESSAGE: usize = 1 << 20;
/// Most shells running at once.
pub const MAX_SESSIONS: usize = 4;

/// A secret the client must present.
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

    #[cfg(test)]
    fn from_str_for_tests(s: &str) -> Self {
        Self(s.to_owned())
    }
}

/// Gateway settings.
#[derive(Debug, Clone)]
pub struct Config {
    pub bind: SocketAddr,
    /// Exact `Origin` values allowed to connect (scheme://host:port).
    pub allowed_origins: Vec<String>,
    /// Program run in the PTY.
    pub shell: String,
    pub token: Token,
}

/// A control message from the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Control {
    Auth(String),
    Resize { cols: u16, rows: u16 },
}

/// Parses a text frame. Unknown or malformed messages are `None`.
#[must_use]
pub fn parse_control(text: &str) -> Option<Control> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    match v.get("type")?.as_str()? {
        "auth" => Some(Control::Auth(v.get("token")?.as_str()?.to_owned())),
        "resize" => {
            let dim = |k: &str| {
                v.get(k)?
                    .as_u64()
                    .and_then(|n| u16::try_from(n).ok())
                    .filter(|n| (1..=1000).contains(n))
            };
            Some(Control::Resize {
                cols: dim("cols")?,
                rows: dim("rows")?,
            })
        }
        _ => None,
    }
}

/// True when the request's `Origin` header is on the allow list. A missing
/// header is refused: browsers always send one on WebSocket handshakes.
#[must_use]
pub fn origin_allowed(origin: Option<&str>, allowed: &[String]) -> bool {
    origin.is_some_and(|o| allowed.iter().any(|a| a == o))
}

/// Accepts connections until the listener fails.
///
/// # Errors
/// When the listener stops accepting.
pub async fn serve(listener: TcpListener, config: Arc<Config>) -> Result<(), String> {
    let sessions = Arc::new(Semaphore::new(MAX_SESSIONS));
    loop {
        let (stream, peer) = listener.accept().await.map_err(|e| e.to_string())?;
        let config = Arc::clone(&config);
        let Ok(permit) = Arc::clone(&sessions).try_acquire_owned() else {
            log(&format!(
                "{peer}: refused, {MAX_SESSIONS} sessions already open"
            ));
            continue;
        };
        tokio::spawn(async move {
            let outcome = session(stream, &config).await;
            log(&format!("{peer}: {}", outcome.unwrap_or_else(|e| e)));
            drop(permit);
        });
    }
}

#[allow(clippy::print_stderr)] // the gateway's log is its stderr
fn log(line: &str) {
    eprintln!("gateway: {line}");
}

fn close(code: CloseCode, reason: &str) -> Message {
    Message::Close(Some(CloseFrame {
        code,
        reason: reason.to_owned().into(),
    }))
}

async fn session(stream: TcpStream, config: &Config) -> Result<String, String> {
    let allowed = config.allowed_origins.clone();
    // The refused origin, for the log (the handshake error itself is vague).
    let refused = Arc::new(std::sync::Mutex::new(None::<String>));
    let refused_in_check = Arc::clone(&refused);
    #[allow(clippy::result_large_err)] // the callback's type is tungstenite's
    let check = move |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        let origin = req.headers().get("origin").and_then(|v| v.to_str().ok());
        if origin_allowed(origin, &allowed) {
            Ok(resp)
        } else {
            if let Ok(mut slot) = refused_in_check.lock() {
                *slot = Some(origin.unwrap_or("(none)").to_owned());
            }
            let mut refusal = ErrorResponse::new(Some("origin not allowed".into()));
            *refusal.status_mut() = StatusCode::FORBIDDEN;
            Err(refusal)
        }
    };
    let ws_config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE));
    let ws = tokio_tungstenite::accept_hdr_async_with_config(stream, check, Some(ws_config))
        .await
        .map_err(|e| match refused.lock().ok().and_then(|mut s| s.take()) {
            Some(origin) => format!("refused (HTTP 403): origin {origin} is not allowed"),
            None => format!("handshake failed: {e}"),
        })?;
    let (mut tx, mut rx) = ws.split();
    let first = tokio::time::timeout(AUTH_TIMEOUT, rx.next()).await;
    let authed = matches!(
        &first,
        Ok(Some(Ok(Message::Text(t)))) if matches!(parse_control(t), Some(Control::Auth(tok)) if config.token.matches(&tok))
    );
    if !authed {
        let _ = tx
            .send(close(CloseCode::Policy, "authentication required"))
            .await;
        return Err("closed: no valid token".into());
    }
    bridge(tx, rx, &config.shell).await
}

type WsStream = tokio_tungstenite::WebSocketStream<TcpStream>;

/// Runs `shell` in a PTY and copies bytes between it and the socket until
/// either side ends.
async fn bridge(
    mut tx: futures_util::stream::SplitSink<WsStream, Message>,
    mut rx: futures_util::stream::SplitStream<WsStream>,
    shell: &str,
) -> Result<String, String> {
    let pty = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("cannot open a PTY: {e}"))?;
    let mut cmd = CommandBuilder::new(shell);
    cmd.env("TERM", "xterm-256color");
    let mut child = pty
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("cannot start {shell}: {e}"))?;
    drop(pty.slave);
    let mut reader = pty
        .master
        .try_clone_reader()
        .map_err(|e| format!("PTY reader: {e}"))?;
    let mut writer = pty
        .master
        .take_writer()
        .map_err(|e| format!("PTY writer: {e}"))?;

    // PTY output → socket. The PTY API is blocking, so a thread reads it.
    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(64);
    std::thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        while let Ok(n) = std::io::Read::read(&mut reader, &mut buf) {
            if n == 0 || out_tx.blocking_send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    // Socket → PTY input, also on its own thread.
    let (in_tx, in_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        while let Ok(bytes) = in_rx.recv() {
            if std::io::Write::write_all(&mut writer, &bytes).is_err() {
                break;
            }
        }
    });

    let reason = loop {
        tokio::select! {
            out = out_rx.recv() => {
                let Some(bytes) = out else {
                    let _ = tx.send(close(CloseCode::Normal, "shell exited")).await;
                    break "shell exited";
                };
                if tx.send(Message::Binary(bytes.into())).await.is_err() {
                    break "client went away";
                }
            },
            msg = rx.next() => match msg {
                Some(Ok(Message::Binary(bytes))) => {
                    if in_tx.send(bytes.to_vec()).is_err() {
                        break "shell input closed";
                    }
                }
                Some(Ok(Message::Text(t))) => {
                    if let Some(Control::Resize { cols, rows }) = parse_control(&t) {
                        let _ = pty.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 });
                    }
                }
                Some(Ok(Message::Close(_))) | None => break "client closed",
                Some(Ok(_)) => {}
                Some(Err(e)) => {
                    log(&format!("socket error: {e}"));
                    break "socket error";
                }
            },
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    Ok(format!("session ended: {reason}"))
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
        assert!(Token::from_str_for_tests("x").matches("x"));
    }

    #[test]
    fn control_messages() {
        assert_eq!(
            parse_control(r#"{"type":"auth","token":"abc"}"#),
            Some(Control::Auth("abc".into()))
        );
        assert_eq!(
            parse_control(r#"{"type":"resize","cols":120,"rows":40}"#),
            Some(Control::Resize {
                cols: 120,
                rows: 40
            })
        );
        for bad in [
            "",
            "{}",
            r#"{"type":"auth"}"#,
            r#"{"type":"resize","cols":0,"rows":40}"#,
            r#"{"type":"resize","cols":70000,"rows":40}"#,
            r#"{"type":"exec","cmd":"rm"}"#,
        ] {
            assert_eq!(parse_control(bad), None, "{bad}");
        }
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
}
