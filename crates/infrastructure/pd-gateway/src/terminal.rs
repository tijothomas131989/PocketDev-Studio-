//! A terminal over the connection: output paced by the client's
//! acknowledgements, input on its own thread.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use pd_gateway_protocol::{CHUNK, ClientMessage, Credit, ErrorKind, ServerMessage, check_size};
use pd_ports::{ExecutionEnvironment, PtyOutput, PtySession, SpawnRequest};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use crate::server::{Sink, Source, close, fail, shut, text};

/// Input waiting for the program to read it, at most. A program that stops
/// reading while the client keeps sending is disconnected rather than
/// buffered without bound.
pub const MAX_QUEUED_INPUT: usize = 1 << 20;
/// A ping this often keeps proxies from closing an idle terminal.
const KEEPALIVE: Duration = Duration::from_secs(30);

enum Event {
    Bytes(Vec<u8>),
    Exit(Option<i32>),
}

/// Receives the program's output on the PTY's reader thread and blocks it
/// while the client is a full window behind.
struct Outbound {
    events: mpsc::Sender<Event>,
    credit: Mutex<Credit>,
    space: Condvar,
    closed: AtomicBool,
}

impl Outbound {
    fn lock(&self) -> std::sync::MutexGuard<'_, Credit> {
        self.credit.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn acked(&self, n: u64) -> Result<(), String> {
        self.lock().acked(n).map_err(|e| e.0)?;
        self.space.notify_all();
        Ok(())
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.space.notify_all();
    }
}

impl PtyOutput for Outbound {
    fn output(&self, bytes: Vec<u8>) {
        {
            let mut credit = self.lock();
            while !credit.may_send() && !self.closed.load(Ordering::SeqCst) {
                credit = self
                    .space
                    .wait_timeout(credit, Duration::from_millis(250))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
            if self.closed.load(Ordering::SeqCst) {
                return;
            }
            credit.sent(bytes.len());
        }
        let _ = self.events.blocking_send(Event::Bytes(bytes));
    }

    fn exited(&self, code: Option<i32>) {
        let _ = self.events.blocking_send(Event::Exit(code));
    }
}

enum Input {
    Write(Vec<u8>),
    Resize(u16, u16),
}

/// Owns the session; writes to a PTY can block, so they happen here and
/// not on the connection's task. Ends (and so ends the program) when the
/// connection drops its sender.
fn input_thread(
    mut session: Box<dyn PtySession>,
    queued: Arc<AtomicUsize>,
) -> std::io::Result<std::sync::mpsc::Sender<Input>> {
    let (tx, rx) = std::sync::mpsc::channel::<Input>();
    std::thread::Builder::new()
        .name("pd-gateway-input".into())
        .spawn(move || {
            while let Ok(input) = rx.recv() {
                match input {
                    Input::Write(bytes) => {
                        let n = bytes.len();
                        let ok = session.write(&bytes).is_ok();
                        queued.fetch_sub(n, Ordering::SeqCst);
                        if !ok {
                            break;
                        }
                    }
                    Input::Resize(cols, rows) => {
                        let _ = session.resize(cols, rows);
                    }
                }
            }
            session.kill();
        })?;
    Ok(tx)
}

/// Runs `request` in `env`'s terminal and joins it to the connection until
/// either ends. Returns the line for the log.
pub(crate) async fn bridge<S>(
    mut tx: Sink<S>,
    mut rx: Source<S>,
    request: SpawnRequest,
    env: &dyn ExecutionEnvironment,
) -> String
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (events_tx, mut events) = mpsc::channel(4);
    let outbound = Arc::new(Outbound {
        events: events_tx,
        credit: Mutex::new(Credit::default()),
        space: Condvar::new(),
        closed: AtomicBool::new(false),
    });
    let session = match env.open_terminal(request, Arc::clone(&outbound) as Arc<dyn PtyOutput>) {
        Ok(s) => s,
        Err(e) => return fail(&mut tx, &mut rx, ErrorKind::Spawn, &e.to_string()).await,
    };
    let queued = Arc::new(AtomicUsize::new(0));
    let input = match input_thread(session, Arc::clone(&queued)) {
        Ok(i) => i,
        Err(e) => return fail(&mut tx, &mut rx, ErrorKind::Environment, &e.to_string()).await,
    };
    let mut keepalive = tokio::time::interval(KEEPALIVE);
    keepalive.tick().await;

    let outcome = loop {
        tokio::select! {
            event = events.recv() => match event {
                Some(Event::Bytes(bytes)) => {
                    let mut gone = false;
                    for chunk in bytes.chunks(CHUNK) {
                        if tx.send(Message::Binary(chunk.to_vec().into())).await.is_err() {
                            gone = true;
                            break;
                        }
                    }
                    if gone {
                        break "client went away".to_owned();
                    }
                }
                Some(Event::Exit(code)) => {
                    let _ = tx.send(text(&ServerMessage::Exit { code })).await;
                    shut(&mut tx, &mut rx, close(CloseCode::Normal, "program ended")).await;
                    break format!("program ended ({code:?})");
                }
                None => break "output ended".to_owned(),
            },
            msg = rx.next() => match msg {
                Some(Ok(Message::Binary(bytes))) => {
                    let n = bytes.len();
                    if queued.fetch_add(n, Ordering::SeqCst) + n > MAX_QUEUED_INPUT {
                        break fail(&mut tx, &mut rx, ErrorKind::Protocol, "the program is not reading its input").await;
                    }
                    if input.send(Input::Write(bytes.to_vec())).is_err() {
                        break "the program's input closed".to_owned();
                    }
                }
                Some(Ok(Message::Text(t))) => match serde_json::from_str::<ClientMessage>(&t) {
                    Ok(ClientMessage::Resize { cols, rows }) if check_size(cols, rows).is_ok() => {
                        let _ = input.send(Input::Resize(cols, rows));
                    }
                    Ok(ClientMessage::Ack { bytes }) => {
                        if let Err(e) = outbound.acked(bytes) {
                            break fail(&mut tx, &mut rx, ErrorKind::Protocol, &e).await;
                        }
                    }
                    _ => break fail(&mut tx, &mut rx, ErrorKind::Protocol, "unexpected message on a terminal").await,
                },
                Some(Ok(Message::Close(_))) | None => break "client closed".to_owned(),
                Some(Ok(_)) => {} // ping, pong
                Some(Err(e)) => break format!("socket error: {e}"),
            },
            _ = keepalive.tick() => {
                if tx.send(Message::Ping(Vec::new().into())).await.is_err() {
                    break "client went away".to_owned();
                }
            }
        }
    };
    // Unblock the reader and end the program (the input thread drops the
    // session when its sender goes).
    outbound.close();
    drop(input);
    format!("terminal: {outcome}")
}
