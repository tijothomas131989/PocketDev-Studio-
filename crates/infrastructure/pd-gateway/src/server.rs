//! Accepting connections: TLS, the WebSocket handshake, authentication,
//! then a terminal or a run.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt as _, StreamExt as _};
use pd_gateway_protocol::{ClientMessage, ErrorKind, MAX_MESSAGE, ServerMessage, VERSION};
use pd_ports::ExecutionEnvironment;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::{Instant, timeout_at};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};

use crate::config::{Config, origin_allowed};

/// How long a client has, from connecting, to finish the TLS and WebSocket
/// handshakes, authenticate and say what it wants.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) type Sink<S> = SplitSink<WebSocketStream<S>, Message>;
pub(crate) type Source<S> = SplitStream<WebSocketStream<S>>;

pub(crate) fn text(msg: &ServerMessage) -> Message {
    // These types always serialize.
    Message::Text(serde_json::to_string(msg).unwrap_or_default().into())
}

pub(crate) fn close(code: CloseCode, reason: &str) -> Message {
    Message::Close(Some(CloseFrame {
        code,
        reason: reason.to_owned().into(),
    }))
}

/// How long to wait for the client's reply to our close.
const LINGER: Duration = Duration::from_secs(2);

/// Closes the connection properly: sends `frame`, then reads until the
/// client answers with its own close (or [`LINGER`] passes). Dropping the
/// socket with the client's messages unread would reset the connection,
/// and the client would see an abnormal closure instead of our reason.
pub(crate) async fn shut<S>(tx: &mut Sink<S>, rx: &mut Source<S>, frame: Message)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    if tx.send(frame).await.is_err() {
        return;
    }
    let _ = tokio::time::timeout(LINGER, async {
        while let Some(Ok(msg)) = rx.next().await {
            if msg.is_close() {
                break;
            }
        }
    })
    .await;
}

/// Sends an error and closes; returns the line for the log.
pub(crate) async fn fail<S>(
    tx: &mut Sink<S>,
    rx: &mut Source<S>,
    kind: ErrorKind,
    message: &str,
) -> String
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let code = match kind {
        ErrorKind::Protocol | ErrorKind::Version => CloseCode::Protocol,
        _ => CloseCode::Normal,
    };
    let _ = tx.send(text(&ServerMessage::error(kind, message))).await;
    shut(tx, rx, close(code, "request failed")).await;
    format!("{kind:?}: {message}")
}

/// Accepts connections forever. Each runs on its own task; past
/// [`Config::max_connections`] new ones are dropped.
pub async fn serve(listener: TcpListener, config: Arc<Config>, env: Arc<dyn ExecutionEnvironment>) {
    let slots = Arc::new(Semaphore::new(config.max_connections));
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(c) => c,
            Err(e) => {
                // Out of file descriptors and the like: pause, do not spin.
                tracing::warn!(target: "pd::gateway", "accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
            tracing::warn!(
                target: "pd::gateway",
                "{peer}: refused, {} connections already open",
                config.max_connections
            );
            continue;
        };
        let config = Arc::clone(&config);
        let env = Arc::clone(&env);
        tokio::spawn(async move {
            let outcome = connection(stream, &config, env).await;
            tracing::info!(target: "pd::gateway", "{peer}: {outcome}");
            drop(slot);
        });
    }
}

async fn connection(
    stream: TcpStream,
    config: &Config,
    env: Arc<dyn ExecutionEnvironment>,
) -> String {
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let _ = stream.set_nodelay(true); // keystrokes, not throughput
    match &config.tls {
        Some(tls) => match timeout_at(deadline, tls.accept(stream)).await {
            Ok(Ok(s)) => session(s, config, env, deadline).await,
            Ok(Err(e)) => format!("TLS handshake failed: {e}"),
            Err(_) => "TLS handshake timed out".into(),
        },
        None => session(stream, config, env, deadline).await,
    }
}

/// The WebSocket handshake, refused (HTTP 403) for a foreign `Origin`.
async fn accept_ws<S>(
    stream: S,
    config: &Config,
    deadline: Instant,
) -> Result<WebSocketStream<S>, String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let allowed = config.allowed_origins.clone();
    // The refused origin, for the log (the handshake error itself is vague).
    let refused = Arc::new(Mutex::new(None::<String>));
    let refused_in_check = Arc::clone(&refused);
    #[allow(clippy::result_large_err)] // the callback's type is tungstenite's
    let check = move |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        let origin = req.headers().get("origin").and_then(|v| v.to_str().ok());
        if origin_allowed(origin, &allowed) {
            Ok(resp)
        } else {
            *refused_in_check
                .lock()
                .unwrap_or_else(PoisonError::into_inner) =
                Some(origin.unwrap_or("(none)").to_owned());
            let mut refusal = ErrorResponse::new(Some("origin not allowed".into()));
            *refusal.status_mut() = StatusCode::FORBIDDEN;
            Err(refusal)
        }
    };
    let ws_config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE));
    match timeout_at(
        deadline,
        tokio_tungstenite::accept_hdr_async_with_config(stream, check, Some(ws_config)),
    )
    .await
    {
        Ok(Ok(ws)) => Ok(ws),
        Ok(Err(e)) => Err(
            match refused
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
            {
                Some(origin) => format!("refused (HTTP 403): origin {origin} is not allowed"),
                None => format!("WebSocket handshake failed: {e}"),
            },
        ),
        Err(_) => Err("WebSocket handshake timed out".into()),
    }
}

async fn session<S>(
    stream: S,
    config: &Config,
    env: Arc<dyn ExecutionEnvironment>,
    deadline: Instant,
) -> String
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let ws = match accept_ws(stream, config, deadline).await {
        Ok(ws) => ws,
        Err(why) => return why,
    };
    let (mut tx, mut rx) = ws.split();

    // Authentication.
    let hello = match timeout_at(deadline, rx.next()).await {
        Ok(Some(Ok(Message::Text(t)))) => serde_json::from_str::<ClientMessage>(&t).ok(),
        _ => None,
    };
    match hello {
        Some(ClientMessage::Hello { version, token }) if config.token.matches(&token) => {
            if version != VERSION {
                return fail(
                    &mut tx,
                    &mut rx,
                    ErrorKind::Version,
                    &format!("this gateway speaks protocol version {VERSION}, not {version}"),
                )
                .await;
            }
        }
        _ => {
            shut(
                &mut tx,
                &mut rx,
                close(CloseCode::Policy, "authentication required"),
            )
            .await;
            return "closed: no valid token".into();
        }
    }
    let described = env.describe();
    let caps = env.capabilities();
    if tx
        .send(text(&ServerMessage::welcome(described.name, caps)))
        .await
        .is_err()
    {
        return "client went away".into();
    }

    // What the connection is for.
    let request = match timeout_at(deadline, rx.next()).await {
        Ok(Some(Ok(Message::Text(t)))) => serde_json::from_str::<ClientMessage>(&t).ok(),
        Ok(Some(Ok(Message::Close(_))) | None) => return "client closed before a request".into(),
        Err(_) => return fail(&mut tx, &mut rx, ErrorKind::Protocol, "no request in time").await,
        _ => None,
    };
    match request {
        Some(ClientMessage::OpenTerminal(req)) if caps.terminals => match req.into_spawn() {
            Ok(spawn) => crate::terminal::bridge(tx, rx, spawn, env.as_ref()).await,
            Err(e) => fail(&mut tx, &mut rx, ErrorKind::Protocol, &e.0).await,
        },
        Some(ClientMessage::Run(req)) if caps.commands => {
            crate::run::serve_run(tx, rx, req, env.as_ref()).await
        }
        Some(ClientMessage::OpenTerminal(_) | ClientMessage::Run(_)) => {
            fail(
                &mut tx,
                &mut rx,
                ErrorKind::Unsupported,
                "this environment cannot do that",
            )
            .await
        }
        _ => {
            fail(
                &mut tx,
                &mut rx,
                ErrorKind::Protocol,
                "expected open_terminal or run after hello",
            )
            .await
        }
    }
}
