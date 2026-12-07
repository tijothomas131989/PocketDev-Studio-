//! The gateway end to end: a real listener, real programs (Unix shell),
//! and a WebSocket client speaking the protocol.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use pd_exec::LocalEnvironment;
use pd_gateway::{Config, Token, serve, tls_acceptor};
use pd_gateway_protocol::{
    ClientMessage, ErrorKind, RunRequest, STDERR, STDOUT, ServerMessage, TerminalRequest, VERSION,
    WINDOW,
};
use pd_ports::CommandSpec;
use pd_pty::NativePty;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

const ORIGIN: &str = "http://127.0.0.1:8080";
const TOKEN: &str = "test-token-0123456789-0123456789-abcdef";

struct Gateway {
    port: u16,
    _rt: (),
}

async fn start(tls: bool) -> (Gateway, Option<Vec<u8>>) {
    let mut config = Config::new(Token::from_secret(TOKEN).unwrap(), vec![ORIGIN.into()]);
    let mut cert_der = None;
    if tls {
        let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        config.tls = Some(
            tls_acceptor(
                cert.cert.pem().as_bytes(),
                cert.signing_key.serialize_pem().as_bytes(),
            )
            .unwrap(),
        );
        cert_der = Some(cert.cert.der().to_vec());
    }
    let env = Arc::new(LocalEnvironment::new(NativePty {
        shell: Some("/bin/sh".into()),
        home: None,
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(serve(listener, Arc::new(config), env));
    (Gateway { port, _rt: () }, cert_der)
}

async fn connect_plain(
    g: &Gateway,
    origin: Option<&str>,
) -> Result<WebSocketStream<TcpStream>, tokio_tungstenite::tungstenite::Error> {
    let mut req = format!("ws://127.0.0.1:{}/", g.port)
        .into_client_request()
        .unwrap();
    if let Some(o) = origin {
        req.headers_mut().insert("origin", o.parse().unwrap());
    }
    let stream = TcpStream::connect(("127.0.0.1", g.port)).await.unwrap();
    tokio_tungstenite::client_async(req, stream)
        .await
        .map(|(ws, _)| ws)
}

fn json(msg: &ClientMessage) -> Message {
    Message::Text(serde_json::to_string(msg).unwrap().into())
}

fn hello() -> Message {
    json(&ClientMessage::Hello {
        version: VERSION,
        token: TOKEN.into(),
    })
}

/// The next text message, skipping pings.
async fn next_text<S: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<S>,
) -> Option<ServerMessage> {
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .ok()??
        {
            Ok(Message::Text(t)) => return Some(serde_json::from_str(&t).unwrap()),
            Ok(Message::Binary(_) | Message::Ping(_) | Message::Pong(_)) => {}
            _ => return None,
        }
    }
}

async fn welcomed<S: AsyncRead + AsyncWrite + Unpin>(ws: &mut WebSocketStream<S>) {
    ws.send(hello()).await.unwrap();
    assert!(matches!(
        next_text(ws).await,
        Some(ServerMessage::Welcome {
            version: VERSION,
            terminals: true,
            commands: true,
            ..
        })
    ));
}

fn sh_terminal(script: &str) -> Message {
    json(&ClientMessage::OpenTerminal(TerminalRequest {
        cols: 80,
        rows: 24,
        program: Some("/bin/sh".into()),
        args: vec!["-c".into(), script.into()],
    }))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_foreign_origin_is_refused_at_the_handshake() {
    let (g, _) = start(false).await;
    for origin in [Some("http://evil.example"), None] {
        let err = connect_plain(&g, origin).await.unwrap_err();
        assert!(err.to_string().contains("403"), "{err}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_token_is_refused() {
    let (g, _) = start(false).await;
    let mut ws = connect_plain(&g, Some(ORIGIN)).await.unwrap();
    ws.send(json(&ClientMessage::Hello {
        version: VERSION,
        token: "wrong".into(),
    }))
    .await
    .unwrap();
    match ws.next().await {
        Some(Ok(Message::Close(Some(frame)))) => assert_eq!(frame.code, CloseCode::Policy),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn another_protocol_version_is_told_so() {
    let (g, _) = start(false).await;
    let mut ws = connect_plain(&g, Some(ORIGIN)).await.unwrap();
    ws.send(json(&ClientMessage::Hello {
        version: VERSION + 1,
        token: TOKEN.into(),
    }))
    .await
    .unwrap();
    assert!(matches!(
        next_text(&mut ws).await,
        Some(ServerMessage::Error {
            kind: ErrorKind::Version,
            ..
        })
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_carries_bytes_and_its_exit_code() {
    let (g, _) = start(false).await;
    let mut ws = connect_plain(&g, Some(ORIGIN)).await.unwrap();
    welcomed(&mut ws).await;
    // The program reads a line we type, echoes it changed, and exits 3.
    ws.send(sh_terminal("read l; echo \"got-$l\"; exit 3"))
        .await
        .unwrap();
    ws.send(Message::Binary(b"ping\r".to_vec().into()))
        .await
        .unwrap();
    let mut seen = Vec::new();
    let code = loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .unwrap()
        {
            Some(Ok(Message::Binary(b))) => seen.extend_from_slice(&b),
            Some(Ok(Message::Text(t))) => match serde_json::from_str(&t).unwrap() {
                ServerMessage::Exit { code } => break code,
                other => panic!("{other:?}"),
            },
            Some(Ok(_)) => {}
            other => panic!("{other:?}"),
        }
    };
    assert!(
        String::from_utf8_lossy(&seen).contains("got-ping"),
        "{seen:?}"
    );
    assert_eq!(code, Some(3));
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_output_waits_for_acknowledgements() {
    const TOTAL: u64 = 2_000_000;
    let (g, _) = start(false).await;
    let mut ws = connect_plain(&g, Some(ORIGIN)).await.unwrap();
    welcomed(&mut ws).await;
    ws.send(sh_terminal(&format!(
        "head -c {TOTAL} /dev/zero; sleep 0.2"
    )))
    .await
    .unwrap();

    // Without acknowledgements the server stops near one window.
    let mut got = 0u64;
    while let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_millis(1500), ws.next()).await
    {
        if let Message::Binary(b) = msg {
            got += b.len() as u64;
        }
    }
    assert!(got >= WINDOW / 2, "some output arrived: {got}");
    assert!(got <= WINDOW + 64 * 1024, "held to the window: {got}");

    // Acknowledging lets the rest through, to the end.
    ws.send(json(&ClientMessage::Ack { bytes: got }))
        .await
        .unwrap();
    let mut unacked = 0u64;
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .unwrap()
        {
            Some(Ok(Message::Binary(b))) => {
                got += b.len() as u64;
                unacked += b.len() as u64;
                if unacked >= 32 * 1024 {
                    ws.send(json(&ClientMessage::Ack { bytes: unacked }))
                        .await
                        .unwrap();
                    unacked = 0;
                }
            }
            Some(Ok(Message::Text(t))) => {
                assert!(matches!(
                    serde_json::from_str(&t).unwrap(),
                    ServerMessage::Exit { code: Some(0) }
                ));
                break;
            }
            Some(Ok(_)) => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(got, TOTAL);
}

#[tokio::test(flavor = "multi_thread")]
async fn acknowledging_more_than_was_sent_is_a_protocol_error() {
    let (g, _) = start(false).await;
    let mut ws = connect_plain(&g, Some(ORIGIN)).await.unwrap();
    welcomed(&mut ws).await;
    ws.send(sh_terminal("sleep 5")).await.unwrap();
    ws.send(json(&ClientMessage::Ack { bytes: 1 }))
        .await
        .unwrap();
    assert!(matches!(
        next_text(&mut ws).await,
        Some(ServerMessage::Error {
            kind: ErrorKind::Protocol,
            ..
        })
    ));
}

/// Runs `spec` with `stdin`; returns stdout, stderr and the final message.
async fn run<S: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<S>,
    spec: &CommandSpec,
) -> (Vec<u8>, Vec<u8>, ServerMessage) {
    welcomed(ws).await;
    ws.send(json(&ClientMessage::Run(RunRequest::from_spec(spec))))
        .await
        .unwrap();
    if let Some(input) = &spec.stdin {
        for part in input.chunks(3) {
            ws.send(Message::Binary(part.to_vec().into()))
                .await
                .unwrap();
        }
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    loop {
        match tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .unwrap()
        {
            Some(Ok(Message::Binary(b))) => match b[0] {
                STDOUT => out.extend_from_slice(&b[1..]),
                STDERR => err.extend_from_slice(&b[1..]),
                t => panic!("tag {t}"),
            },
            Some(Ok(Message::Text(t))) => return (out, err, serde_json::from_str(&t).unwrap()),
            Some(Ok(_)) => {}
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_runs_to_completion() {
    let (g, _) = start(false).await;
    let mut ws = connect_plain(&g, Some(ORIGIN)).await.unwrap();
    let mut spec = CommandSpec::new("/bin/sh", &["-c", "tr a-z A-Z; echo oops >&2; exit 4"]);
    spec.stdin = Some(b"hello gateway\n".to_vec());
    let (out, err, end) = run(&mut ws, &spec).await;
    assert_eq!(out, b"HELLO GATEWAY\n");
    assert_eq!(err, b"oops\n");
    assert!(matches!(
        end,
        ServerMessage::Result {
            code: Some(4),
            truncated: false,
            ..
        }
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_start_and_a_timeout_are_reported() {
    let (g, _) = start(false).await;
    let mut ws = connect_plain(&g, Some(ORIGIN)).await.unwrap();
    let (_, _, end) = run(&mut ws, &CommandSpec::new("/nonexistent/pd-x", &[])).await;
    assert!(
        matches!(
            end,
            ServerMessage::Error {
                kind: ErrorKind::Spawn,
                ..
            }
        ),
        "{end:?}"
    );

    let mut ws = connect_plain(&g, Some(ORIGIN)).await.unwrap();
    let mut slow = CommandSpec::new("/bin/sh", &["-c", "sleep 30"]);
    slow.timeout = Duration::from_millis(200);
    let (_, _, end) = run(&mut ws, &slow).await;
    assert!(
        matches!(
            end,
            ServerMessage::Error {
                kind: ErrorKind::TimedOut,
                ..
            }
        ),
        "{end:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_can_be_cancelled() {
    let (g, _) = start(false).await;
    let mut ws = connect_plain(&g, Some(ORIGIN)).await.unwrap();
    welcomed(&mut ws).await;
    // A shell waiting on a child: cancelling stops both.
    let file = std::env::temp_dir().join(format!("pd-gateway-cancel-{}", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let script = format!("sleep 30 & echo $! > '{}'; wait", file.display());
    let spec = CommandSpec::new("/bin/sh", &["-c", &script]);
    ws.send(json(&ClientMessage::Run(RunRequest::from_spec(&spec))))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let t = std::time::Instant::now();
    ws.send(json(&ClientMessage::Cancel)).await.unwrap();
    assert!(matches!(
        next_text(&mut ws).await,
        Some(ServerMessage::Error {
            kind: ErrorKind::Cancelled,
            ..
        })
    ));
    assert!(t.elapsed() < Duration::from_secs(5));
    let pid = std::fs::read_to_string(&file).unwrap();
    let _ = std::fs::remove_file(&file);
    let gone = || {
        let out = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", pid.trim()])
            .output()
            .unwrap();
        let stat = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        stat.is_empty() || stat.starts_with('Z')
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !gone() {
        assert!(
            std::time::Instant::now() < deadline,
            "the command's child outlived the cancel"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn over_tls() {
    use tokio_rustls::rustls;
    let (g, cert) = start(true).await;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert.unwrap().into()).unwrap();
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let client = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let tcp = TcpStream::connect(("127.0.0.1", g.port)).await.unwrap();
    let tls = tokio_rustls::TlsConnector::from(Arc::new(client))
        .connect("localhost".try_into().unwrap(), tcp)
        .await
        .unwrap();
    let mut req = format!("wss://localhost:{}/", g.port)
        .into_client_request()
        .unwrap();
    req.headers_mut().insert("origin", ORIGIN.parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::client_async(req, tls).await.unwrap();
    let (out, _, end) = run(
        &mut ws,
        &CommandSpec::new("/bin/sh", &["-c", "echo over-tls"]),
    )
    .await;
    assert_eq!(out, b"over-tls\n");
    assert!(matches!(end, ServerMessage::Result { code: Some(0), .. }));

    // A plain client gets nowhere.
    assert!(connect_plain(&g, Some(ORIGIN)).await.is_err());
}
