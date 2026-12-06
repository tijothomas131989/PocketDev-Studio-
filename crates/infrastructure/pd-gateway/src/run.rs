//! A command run over the connection.

use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use pd_gateway_protocol::{
    ClientMessage, ErrorKind, RunRequest, STDERR, STDOUT, ServerMessage, output_frames,
};
use pd_ports::{CancellationToken, ExecutionEnvironment};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use crate::server::{Sink, Source, close, fail, shut, text};

/// How long the client has to send the standard input it announced.
const INPUT_TIMEOUT: Duration = Duration::from_secs(30);

enum Gathered {
    Input(Vec<u8>),
    Stop(String),
}

/// Reads exactly `n` bytes of standard input from binary frames.
async fn gather<S>(tx: &mut Sink<S>, rx: &mut Source<S>, n: usize) -> Gathered
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut buf = Vec::with_capacity(n);
    let deadline = tokio::time::Instant::now() + INPUT_TIMEOUT;
    while buf.len() < n {
        match tokio::time::timeout_at(deadline, rx.next()).await {
            Err(_) => {
                return Gathered::Stop(
                    fail(
                        tx,
                        rx,
                        ErrorKind::Protocol,
                        "standard input did not arrive in time",
                    )
                    .await,
                );
            }
            Ok(Some(Ok(Message::Binary(b)))) => {
                if buf.len() + b.len() > n {
                    return Gathered::Stop(
                        fail(tx, rx, ErrorKind::Protocol, "more input than announced").await,
                    );
                }
                buf.extend_from_slice(&b);
            }
            Ok(Some(Ok(Message::Text(t)))) => {
                let msg = serde_json::from_str::<ClientMessage>(&t).ok();
                return Gathered::Stop(if msg == Some(ClientMessage::Cancel) {
                    fail(tx, rx, ErrorKind::Cancelled, "cancelled before it started").await
                } else {
                    fail(tx, rx, ErrorKind::Protocol, "expected standard input").await
                });
            }
            Ok(Some(Ok(Message::Close(_))) | None) => {
                return Gathered::Stop("client closed".into());
            }
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(e))) => return Gathered::Stop(format!("socket error: {e}")),
        }
    }
    Gathered::Input(buf)
}

pub(crate) async fn serve_run<S>(
    mut tx: Sink<S>,
    mut rx: Source<S>,
    request: RunRequest,
    env: &dyn ExecutionEnvironment,
) -> String
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let stdin_len = match request.validate() {
        Ok(n) => n,
        Err(e) => return fail(&mut tx, &mut rx, ErrorKind::Protocol, &e.0).await,
    };
    let stdin = match stdin_len {
        Some(n) => match gather(&mut tx, &mut rx, n).await {
            Gathered::Input(bytes) => Some(bytes),
            Gathered::Stop(why) => return format!("run: {why}"),
        },
        None => None,
    };
    let spec = request.into_spec(stdin);
    let program = spec.program.clone();
    let cancel = CancellationToken::new();
    let mut running = env.run(spec, cancel.clone());

    let result = loop {
        tokio::select! {
            r = &mut running => break r,
            msg = rx.next() => match msg {
                Some(Ok(Message::Text(t))) => {
                    if serde_json::from_str::<ClientMessage>(&t).ok() == Some(ClientMessage::Cancel) {
                        cancel.cancel();
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => {
                    // Nobody is waiting for the result: stop the command.
                    cancel.cancel();
                    return format!("run {program}: client left, cancelled");
                }
                Some(Ok(_)) => {}
            },
        }
    };
    match result {
        Ok(out) => {
            let frames =
                output_frames(STDOUT, &out.stdout).chain(output_frames(STDERR, &out.stderr));
            for frame in frames {
                if tx.send(Message::Binary(frame.into())).await.is_err() {
                    return format!("run {program}: client went away before the output was sent");
                }
            }
            let done = ServerMessage::Result {
                code: out.code,
                truncated: out.truncated,
                elapsed_ms: u64::try_from(out.elapsed.as_millis()).unwrap_or(u64::MAX),
            };
            let _ = tx.send(text(&done)).await;
            shut(&mut tx, &mut rx, close(CloseCode::Normal, "done")).await;
            format!("run {program}: ended {:?}", out.code)
        }
        Err(e) => format!(
            "run {program}: {}",
            fail(&mut tx, &mut rx, ErrorKind::from(&e), &e.to_string()).await
        ),
    }
}
