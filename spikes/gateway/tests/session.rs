//! End to end against a real shell (Unix: `/bin/sh` in a PTY).
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt as _, StreamExt as _};
use pd_spike_gateway::{Config, Token, serve};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

const ORIGIN: &str = "http://127.0.0.1:8080";

async fn start() -> (String, Token) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let token = Token::generate().unwrap();
    let config = Config {
        bind: addr,
        allowed_origins: vec![ORIGIN.into()],
        shell: "/bin/sh".into(),
        token: token.clone(),
    };
    tokio::spawn(serve(listener, Arc::new(config)));
    (format!("ws://{addr}/"), token)
}

async fn connect(
    url: &str,
    origin: &str,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    tokio_tungstenite::tungstenite::Error,
> {
    let mut req = url.into_client_request().unwrap();
    req.headers_mut().insert("origin", origin.parse().unwrap());
    tokio_tungstenite::connect_async(req)
        .await
        .map(|(ws, _)| ws)
}

fn auth(token: &str) -> Message {
    Message::Text(format!(r#"{{"type":"auth","token":"{token}"}}"#).into())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_runs_commands_for_an_authenticated_client() {
    let (url, token) = start().await;
    let mut ws = connect(&url, ORIGIN).await.unwrap();
    ws.send(auth(token.reveal())).await.unwrap();
    // The shell must evaluate this: the marker only appears in its output.
    ws.send(Message::Binary(b"echo pd-gw-$((40+2))\n".to_vec().into()))
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = Vec::new();
    while !String::from_utf8_lossy(&seen).contains("pd-gw-42") {
        let msg = tokio::time::timeout_at(deadline.into(), ws.next())
            .await
            .expect("output within 10 s")
            .unwrap()
            .unwrap();
        if let Message::Binary(b) = msg {
            seen.extend_from_slice(&b);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_token_is_closed_with_policy_violation() {
    let (url, _token) = start().await;
    let mut ws = connect(&url, ORIGIN).await.unwrap();
    ws.send(auth(&"0".repeat(64))).await.unwrap();
    let msg = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    match msg {
        Message::Close(Some(frame)) => assert_eq!(frame.code, CloseCode::Policy),
        other => panic!("expected a close frame, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn input_before_auth_is_refused() {
    let (url, _token) = start().await;
    let mut ws = connect(&url, ORIGIN).await.unwrap();
    ws.send(Message::Binary(b"id\n".to_vec().into()))
        .await
        .unwrap();
    let msg = ws.next().await.unwrap().unwrap();
    assert!(matches!(msg, Message::Close(Some(f)) if f.code == CloseCode::Policy));
}

#[tokio::test(flavor = "multi_thread")]
async fn another_origin_is_refused_at_the_handshake() {
    let (url, _token) = start().await;
    let err = connect(&url, "http://evil.example").await.unwrap_err();
    assert!(err.to_string().contains("403"), "{err}");
}
