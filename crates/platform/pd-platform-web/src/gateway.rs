//! The web's execution environment: [`RemoteGateway`], a machine the user
//! controls, reached through the gateway (`pd-gateway`). Browsers cannot
//! start programs, so terminals and command runs both happen there.
//!
//! The protocol is `pd-gateway-protocol`'s: one WebSocket per terminal or
//! per run; `hello` with the token first; terminal output acknowledged as
//! it reaches the terminal, so a flood is paced to the browser.
//!
//! ## Where the settings come from
//! The page is opened as `…/#token=<token>&gw=wss://host:port`. A fragment
//! is never sent with HTTP requests; the app removes it from the address bar
//! once read, so the token does not stay in the history.
//!
//! [`RemoteGateway`]: crate::RemoteGateway

use std::time::Duration;

use pd_gateway_protocol::{
    ClientMessage, ErrorKind, STDERR, STDOUT, ServerMessage, VERSION, exec_error,
};
use pd_ports::{CommandOutput, CommandSpec, ExecError};

/// Where the gateway is and the secret it expects.
#[derive(Clone, PartialEq, Eq)]
pub struct GatewayConfig {
    /// `ws://` or `wss://` URL.
    pub url: String,
    token: String,
}

impl std::fmt::Debug for GatewayConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewayConfig")
            .field("url", &self.url)
            .field("token", &"***")
            .finish()
    }
}

/// Where `pd-gateway` listens by default.
pub const DEFAULT_GATEWAY: &str = "ws://127.0.0.1:7681";

/// Longest token accepted.
const MAX_TOKEN: usize = 256;

fn token_ok(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= MAX_TOKEN
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~'))
}

fn url_ok(u: &str) -> bool {
    (u.starts_with("ws://") || u.starts_with("wss://"))
        && !u.bytes().any(|b| b.is_ascii_control() || b == b' ')
}

/// A message as it goes on the wire.
#[must_use]
pub fn encode(msg: &ClientMessage) -> String {
    // These types always serialize.
    serde_json::to_string(msg).unwrap_or_default()
}

impl GatewayConfig {
    /// A gateway at `url` (`ws://` or `wss://`) with `token` (letters,
    /// digits, `-_.~`, at most 256). `None` when either is not acceptable.
    #[must_use]
    pub fn new(url: &str, token: &str) -> Option<Self> {
        (url_ok(url) && token_ok(token)).then(|| Self {
            url: url.to_owned(),
            token: token.to_owned(),
        })
    }

    /// Reads `#token=…&gw=…` (the `#` is optional; `gw` defaults to
    /// [`DEFAULT_GATEWAY`]). `None` without an acceptable token; a gateway
    /// that is not a WebSocket URL is refused rather than replaced.
    #[must_use]
    pub fn from_fragment(hash: &str) -> Option<Self> {
        let mut token = None;
        let mut url = DEFAULT_GATEWAY;
        for pair in hash.trim_start_matches('#').split('&') {
            match pair.split_once('=') {
                Some(("token", v)) => token = Some(v),
                Some(("gw", v)) => url = v,
                _ => {}
            }
        }
        Self::new(url, token?)
    }

    /// The first message on every connection.
    #[must_use]
    pub fn hello(&self) -> String {
        encode(&ClientMessage::Hello {
            version: VERSION,
            token: self.token.clone(),
        })
    }

    /// A short name for the UI: the gateway's host and port.
    #[must_use]
    pub fn host(&self) -> &str {
        let rest = self.url.split_once("://").map_or(&*self.url, |(_, r)| r);
        rest.split(['/', '?', '#']).next().unwrap_or(rest)
    }
}

/// Collects a run's output frames and its final message.
#[derive(Debug)]
pub struct RunCollector {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    truncated: bool,
    max: usize,
    timeout: Duration,
}

impl RunCollector {
    #[must_use]
    pub fn new(spec: &CommandSpec) -> Self {
        Self {
            stdout: Vec::new(),
            stderr: Vec::new(),
            truncated: false,
            max: spec.max_output,
            timeout: spec.timeout,
        }
    }

    /// A binary frame: a stream tag, then bytes. Output past the limit is
    /// dropped and marked (the gateway applies the limit too).
    ///
    /// # Errors
    /// On a frame without a known tag.
    pub fn frame(&mut self, frame: &[u8]) -> Result<(), ExecError> {
        let into = match frame.first() {
            Some(&STDOUT) => &mut self.stdout,
            Some(&STDERR) => &mut self.stderr,
            _ => {
                return Err(ExecError::Environment(
                    "the gateway sent output for no stream".into(),
                ));
            }
        };
        let bytes = &frame[1..];
        let room = self.max.saturating_sub(into.len());
        if bytes.len() > room {
            self.truncated = true;
        }
        into.extend_from_slice(&bytes[..bytes.len().min(room)]);
        Ok(())
    }

    /// A text message: the run's outcome, or `None` while it is still
    /// going.
    pub fn message(&mut self, msg: ServerMessage) -> Option<Result<CommandOutput, ExecError>> {
        match msg {
            ServerMessage::Result {
                code,
                truncated,
                elapsed_ms,
            } => Some(Ok(CommandOutput {
                code,
                stdout: std::mem::take(&mut self.stdout),
                stderr: std::mem::take(&mut self.stderr),
                truncated: truncated || self.truncated,
                elapsed: Duration::from_millis(elapsed_ms),
            })),
            ServerMessage::Error { kind, message } => {
                Some(Err(exec_error(kind, message, self.timeout)))
            }
            ServerMessage::Welcome {
                commands: false, ..
            } => Some(Err(exec_error(
                ErrorKind::Unsupported,
                "the gateway's environment cannot run commands".into(),
                self.timeout,
            ))),
            ServerMessage::Welcome { .. } | ServerMessage::Exit { .. } => None,
        }
    }

    /// The connection closed before an outcome.
    #[must_use]
    pub fn closed(why: &str) -> ExecError {
        ExecError::Environment(format!("the gateway connection closed: {why}"))
    }
}

#[cfg(target_arch = "wasm32")]
pub use web::{RemoteGateway, take_from_location};

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::future::Future;
    use std::pin::Pin;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::task::{Context, Poll, Waker};

    use pd_gateway_protocol::{
        Acks, CHUNK, ClientMessage, RunRequest, ServerMessage, TerminalRequest,
    };
    use pd_ports::{
        CancellationToken, Capabilities, CommandOutput, CommandSpec, ExecError,
        ExecutionEnvironment, PtyError, PtyOutput, PtySession, SpawnRequest, storage::BoxFuture,
    };
    use pd_session::{EnvironmentKind, EnvironmentRef};
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::prelude::*;
    use web_sys::{BinaryType, CloseEvent, MessageEvent, WebSocket};

    use super::{GatewayConfig, RunCollector, encode};

    /// Bytes queued while the socket is still connecting.
    const MAX_PENDING: usize = 1 << 16;

    #[allow(clippy::struct_field_names)]
    struct Handlers {
        _on_open: Closure<dyn FnMut()>,
        _on_message: Closure<dyn FnMut(MessageEvent)>,
        _on_close: Closure<dyn FnMut(CloseEvent)>,
    }

    fn detach(ws: &WebSocket) {
        ws.set_onopen(None);
        ws.set_onmessage(None);
        ws.set_onclose(None);
    }

    fn log(line: &str) {
        web_sys::console::log_1(&JsValue::from_str(line));
    }

    fn close_reason(e: &CloseEvent) -> String {
        if e.reason().is_empty() {
            format!("closed ({})", e.code())
        } else {
            format!("{} ({})", e.reason(), e.code())
        }
    }

    fn open_socket(config: &GatewayConfig) -> Result<WebSocket, String> {
        let ws = WebSocket::new(&config.url)
            .map_err(|e| format!("cannot open {}: {e:?}", config.url))?;
        ws.set_binary_type(BinaryType::Arraybuffer);
        Ok(ws)
    }

    /// A message event's text or bytes.
    enum Data {
        Text(String),
        Bytes(Vec<u8>),
    }

    fn data(e: &MessageEvent) -> Option<Data> {
        let d = e.data();
        if let Some(t) = d.as_string() {
            return Some(Data::Text(t));
        }
        let buf = d.dyn_into::<js_sys::ArrayBuffer>().ok()?;
        Some(Data::Bytes(js_sys::Uint8Array::new(&buf).to_vec()))
    }

    // ── Terminals ────────────────────────────────────────────────────────

    struct Conn {
        ws: WebSocket,
        output: Arc<dyn PtyOutput>,
        size: (u16, u16),
        /// Input typed before the socket opened.
        pending: Vec<u8>,
        acks: Acks,
        /// The program's exit code, once the gateway said.
        #[allow(clippy::option_option)]
        exit: Option<Option<i32>>,
        ended: bool,
        _handlers: Option<Handlers>,
    }

    thread_local! {
        // Browser objects are not `Send`; sessions hold only an id. The
        // browser runs this module on one thread, so the map is never shared.
        static CONNS: RefCell<HashMap<u32, Conn>> = RefCell::new(HashMap::new());
        static NEXT_ID: Cell<u32> = const { Cell::new(1) };
    }

    fn with_conn<R>(id: u32, f: impl FnOnce(&mut Conn) -> R) -> Option<R> {
        CONNS.with(|c| c.borrow_mut().get_mut(&id).map(f))
    }

    /// Ends the session once: the console then offers to reconnect.
    fn finish(id: u32, why: &str) {
        let ended = with_conn(id, |c| {
            (!std::mem::replace(&mut c.ended, true))
                .then(|| (Arc::clone(&c.output), c.exit.flatten()))
        })
        .flatten();
        if let Some((output, code)) = ended {
            log(&format!("pd::gateway session ended: {why}"));
            output.exited(code);
        }
    }

    fn on_terminal_message(id: u32, e: &MessageEvent) {
        match data(e) {
            Some(Data::Bytes(bytes)) => {
                let n = bytes.len();
                // Not called under the map's borrow: the output may wake the UI.
                if let Some(output) = with_conn(id, |c| Arc::clone(&c.output)) {
                    output.output(bytes);
                }
                with_conn(id, |c| {
                    if let Some(ack) = c.acks.delivered(n) {
                        let _ = c.ws.send_with_str(&encode(&ack));
                    }
                });
            }
            Some(Data::Text(t)) => match serde_json::from_str::<ServerMessage>(&t) {
                Ok(ServerMessage::Welcome { environment, .. }) => {
                    log(&format!("pd::gateway connected: {environment}"));
                }
                Ok(ServerMessage::Exit { code }) => {
                    with_conn(id, |c| c.exit = Some(code));
                }
                Ok(ServerMessage::Error { kind, message }) => {
                    log(&format!("pd::gateway refused: {kind:?}: {message}"));
                }
                _ => {}
            },
            None => {}
        }
    }

    /// Reads the gateway from the page's URL fragment and removes the
    /// fragment from the address bar and history, so the token is not kept
    /// there. `None` when the page was opened without one.
    #[must_use]
    pub fn take_from_location() -> Option<GatewayConfig> {
        let window = web_sys::window()?;
        let location = window.location();
        let hash = location.hash().ok()?;
        if hash.len() <= 1 {
            return None;
        }
        let config = GatewayConfig::from_fragment(&hash);
        let clean = format!(
            "{}{}",
            location.pathname().unwrap_or_default(),
            location.search().unwrap_or_default()
        );
        if let Ok(history) = window.history() {
            let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&clean));
        }
        if config.is_none() {
            log("pd::gateway the address has no usable #token=…&gw=… fragment");
        }
        config
    }

    /// A machine the user controls, through the gateway: terminals and
    /// command runs.
    #[derive(Debug, Clone)]
    pub struct RemoteGateway {
        config: GatewayConfig,
    }

    impl RemoteGateway {
        #[must_use]
        pub fn new(config: GatewayConfig) -> Self {
            Self { config }
        }
    }

    impl ExecutionEnvironment for RemoteGateway {
        fn describe(&self) -> EnvironmentRef {
            EnvironmentRef {
                key: format!("gateway:{}", self.config.host()),
                kind: EnvironmentKind::RemoteGateway,
                // Where it is: "localhost:7681, remote (gateway)".
                name: self.config.host().to_owned(),
            }
        }

        fn capabilities(&self) -> Capabilities {
            // What the gateway's own environment allows comes in its
            // `welcome`; a request it cannot serve then fails.
            Capabilities {
                terminals: true,
                commands: true,
            }
        }

        fn open_terminal(
            &self,
            request: SpawnRequest,
            output: Arc<dyn PtyOutput>,
        ) -> Result<Box<dyn PtySession>, PtyError> {
            let ws = open_socket(&self.config).map_err(PtyError::Spawn)?;
            let id = NEXT_ID.with(|n| {
                let id = n.get();
                n.set(id.wrapping_add(1).max(1));
                id
            });
            let size = (request.cols.max(1), request.rows.max(1));
            let hello = self.config.hello();
            let on_open = Closure::<dyn FnMut()>::new(move || {
                with_conn(id, |c| {
                    let _ = c.ws.send_with_str(&hello);
                    let open = TerminalRequest::from_spawn(&SpawnRequest {
                        cols: c.size.0,
                        rows: c.size.1,
                        ..request.clone()
                    });
                    let _ =
                        c.ws.send_with_str(&encode(&ClientMessage::OpenTerminal(open)));
                    if !c.pending.is_empty() {
                        let _ = c.ws.send_with_u8_array(&std::mem::take(&mut c.pending));
                    }
                });
            });
            let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
                on_terminal_message(id, &e);
            });
            let on_close = Closure::<dyn FnMut(CloseEvent)>::new(move |e: CloseEvent| {
                finish(id, &close_reason(&e));
            });
            ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
            ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
            ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));

            CONNS.with(|c| {
                c.borrow_mut().insert(
                    id,
                    Conn {
                        ws,
                        output,
                        size,
                        pending: Vec::new(),
                        acks: Acks::default(),
                        exit: None,
                        ended: false,
                        _handlers: Some(Handlers {
                            _on_open: on_open,
                            _on_message: on_message,
                            _on_close: on_close,
                        }),
                    },
                );
            });
            log(&format!("pd::gateway connecting to {}", self.config.host()));
            Ok(Box::new(GatewaySession { id }))
        }

        fn run(
            &self,
            spec: CommandSpec,
            cancel: CancellationToken,
        ) -> BoxFuture<'static, Result<CommandOutput, ExecError>> {
            if cancel.is_cancelled() {
                return Box::pin(std::future::ready(Err(ExecError::Cancelled)));
            }
            match start_run(&self.config, spec) {
                Ok(state) => Box::pin(RunFuture {
                    state,
                    cancelled: Box::pin(cancel.cancelled()),
                }),
                Err(e) => Box::pin(std::future::ready(Err(ExecError::Environment(e)))),
            }
        }
    }

    struct GatewaySession {
        id: u32,
    }

    impl PtySession for GatewaySession {
        fn write(&mut self, bytes: &[u8]) -> Result<(), PtyError> {
            with_conn(self.id, |c| match c.ws.ready_state() {
                WebSocket::OPEN => {
                    c.ws.send_with_u8_array(bytes)
                        .map_err(|e| PtyError::Closed(format!("{e:?}")))
                }
                WebSocket::CONNECTING if c.pending.len() + bytes.len() <= MAX_PENDING => {
                    c.pending.extend_from_slice(bytes);
                    Ok(())
                }
                WebSocket::CONNECTING => Err(PtyError::Closed("still connecting".into())),
                _ => Err(PtyError::Closed("the gateway connection is closed".into())),
            })
            .unwrap_or_else(|| Err(PtyError::Closed("no such session".into())))
        }

        fn resize(&mut self, cols: u16, rows: u16) -> Result<(), PtyError> {
            with_conn(self.id, |c| {
                c.size = (cols.max(1), rows.max(1));
                if c.ws.ready_state() == WebSocket::OPEN {
                    let msg = ClientMessage::Resize {
                        cols: c.size.0,
                        rows: c.size.1,
                    };
                    let _ = c.ws.send_with_str(&encode(&msg));
                }
            });
            Ok(())
        }

        fn kill(&mut self) {
            let conn = CONNS.with(|c| c.borrow_mut().remove(&self.id));
            if let Some(c) = conn {
                detach(&c.ws);
                let _ = c.ws.close();
            }
        }
    }

    impl Drop for GatewaySession {
        fn drop(&mut self) {
            self.kill();
        }
    }

    // ── Command runs ─────────────────────────────────────────────────────

    struct RunState {
        ws: WebSocket,
        collector: RunCollector,
        outcome: Option<Result<CommandOutput, ExecError>>,
        cancel_sent: bool,
        waker: Option<Waker>,
        /// Dropped by the future, never inside one of the handlers.
        handlers: Option<Handlers>,
    }

    type Shared = Rc<RefCell<RunState>>;

    fn settle(state: &Shared, outcome: Result<CommandOutput, ExecError>) {
        let mut s = state.borrow_mut();
        if s.outcome.is_none() {
            s.outcome = Some(outcome);
            detach(&s.ws);
            let _ = s.ws.close();
            if let Some(w) = s.waker.take() {
                w.wake();
            }
        }
    }

    fn start_run(config: &GatewayConfig, spec: CommandSpec) -> Result<Shared, String> {
        let ws = open_socket(config)?;
        let state: Shared = Rc::new(RefCell::new(RunState {
            ws: ws.clone(),
            collector: RunCollector::new(&spec),
            outcome: None,
            cancel_sent: false,
            waker: None,
            handlers: None,
        }));
        let hello = config.hello();
        let request = encode(&ClientMessage::Run(RunRequest::from_spec(&spec)));
        let stdin = spec.stdin;

        let s = Rc::clone(&state);
        let on_open = Closure::<dyn FnMut()>::new(move || {
            let st = s.borrow();
            let _ = st.ws.send_with_str(&hello);
            let _ = st.ws.send_with_str(&request);
            for part in stdin.as_deref().unwrap_or_default().chunks(CHUNK) {
                let _ = st.ws.send_with_u8_array(part);
            }
        });
        let s = Rc::clone(&state);
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
            let outcome = match data(&e) {
                Some(Data::Bytes(b)) => s.borrow_mut().collector.frame(&b).err().map(Err),
                Some(Data::Text(t)) => match serde_json::from_str::<ServerMessage>(&t) {
                    Ok(msg) => s.borrow_mut().collector.message(msg),
                    Err(_) => Some(Err(ExecError::Environment(
                        "the gateway sent a message this app does not understand".into(),
                    ))),
                },
                None => None,
            };
            if let Some(o) = outcome {
                settle(&s, o);
            }
        });
        let s = Rc::clone(&state);
        let on_close = Closure::<dyn FnMut(CloseEvent)>::new(move |e: CloseEvent| {
            settle(&s, Err(RunCollector::closed(&close_reason(&e))));
        });
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
        state.borrow_mut().handlers = Some(Handlers {
            _on_open: on_open,
            _on_message: on_message,
            _on_close: on_close,
        });
        Ok(state)
    }

    struct RunFuture {
        state: Shared,
        cancelled: Pin<Box<pd_ports::Cancelled>>,
    }

    impl Future for RunFuture {
        type Output = Result<CommandOutput, ExecError>;

        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            if self.cancelled.as_mut().poll(cx).is_ready() {
                let mut s = self.state.borrow_mut();
                if s.outcome.is_none() && !s.cancel_sent {
                    s.cancel_sent = true;
                    if s.ws.ready_state() == WebSocket::OPEN {
                        // The gateway stops the command and answers.
                        let _ = s.ws.send_with_str(&encode(&ClientMessage::Cancel));
                    } else {
                        drop(s);
                        settle(&self.state, Err(ExecError::Cancelled));
                    }
                }
            }
            let mut s = self.state.borrow_mut();
            if let Some(outcome) = s.outcome.take() {
                // Breaks the cycle between the state and its handlers.
                s.handlers = None;
                return Poll::Ready(outcome);
            }
            s.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }

    impl Drop for RunFuture {
        fn drop(&mut self) {
            // Finished or given up on: close, and free the handlers.
            if let Ok(mut s) = self.state.try_borrow_mut() {
                detach(&s.ws);
                let _ = s.ws.close();
                s.handlers = None;
                s.waker = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pd_ports::Capabilities;

    use super::*;

    #[test]
    fn fragment_needs_an_acceptable_token() {
        let c = GatewayConfig::from_fragment("#token=abc123").unwrap();
        assert_eq!(c.url, DEFAULT_GATEWAY);
        assert_eq!(
            c.hello(),
            r#"{"type":"hello","version":1,"token":"abc123"}"#
        );
        assert_eq!(GatewayConfig::from_fragment(""), None);
        assert_eq!(GatewayConfig::from_fragment("#gw=ws://x:1"), None);
        assert_eq!(GatewayConfig::from_fragment("#token="), None);
        // Characters that have no place in a token.
        assert_eq!(GatewayConfig::from_fragment(r#"#token=a","x":"y"#), None);
        assert_eq!(GatewayConfig::from_fragment("#token=a%22b"), None);
        assert_eq!(
            GatewayConfig::from_fragment(&format!("#token={}", "a".repeat(257))),
            None
        );
    }

    #[test]
    fn only_websocket_gateways_are_accepted() {
        let c = GatewayConfig::from_fragment("token=t&gw=wss://dev.example:9/term").unwrap();
        assert_eq!(c.url, "wss://dev.example:9/term");
        assert_eq!(c.host(), "dev.example:9");
        // Refused, not silently replaced by the default.
        assert_eq!(
            GatewayConfig::from_fragment("#token=t&gw=javascript:alert(1)"),
            None
        );
        assert_eq!(GatewayConfig::from_fragment("#token=t&gw=https://x"), None);
        assert_eq!(GatewayConfig::from_fragment("#token=t&gw=ws://a b"), None);
    }

    #[test]
    fn the_token_is_not_in_debug_output() {
        let c = GatewayConfig::new("ws://h:1", "secret").unwrap();
        assert!(!format!("{c:?}").contains("secret"));
    }

    fn spec(max: usize) -> CommandSpec {
        let mut s = CommandSpec::new("x", &[]);
        s.max_output = max;
        s
    }

    fn welcome(commands: bool) -> ServerMessage {
        ServerMessage::welcome(
            "sh".into(),
            Capabilities {
                terminals: true,
                commands,
            },
        )
    }

    #[test]
    fn a_run_collects_its_streams() {
        let mut c = RunCollector::new(&spec(100));
        c.frame(&[STDOUT, b'a', b'b']).unwrap();
        c.frame(&[STDERR, b'e']).unwrap();
        c.frame(&[STDOUT, b'c']).unwrap();
        assert!(c.frame(&[7, 1]).is_err());
        assert!(c.frame(&[]).is_err());
        assert_eq!(c.message(welcome(true)), None);
        let out = c
            .message(ServerMessage::Result {
                code: Some(2),
                truncated: false,
                elapsed_ms: 15,
            })
            .unwrap()
            .unwrap();
        assert_eq!(out.stdout, b"abc");
        assert_eq!(out.stderr, b"e");
        assert_eq!((out.code, out.truncated), (Some(2), false));
        assert_eq!(out.elapsed, Duration::from_millis(15));
    }

    #[test]
    fn a_run_keeps_to_its_output_limit() {
        let mut c = RunCollector::new(&spec(3));
        c.frame(&[STDOUT, 1, 2]).unwrap();
        c.frame(&[STDOUT, 3, 4, 5]).unwrap();
        let out = c
            .message(ServerMessage::Result {
                code: Some(0),
                truncated: false,
                elapsed_ms: 0,
            })
            .unwrap()
            .unwrap();
        assert_eq!(out.stdout, [1, 2, 3]);
        assert!(out.truncated);
    }

    #[test]
    fn a_run_reports_the_gateways_errors() {
        let mut c = RunCollector::new(&spec(3));
        assert_eq!(
            c.message(ServerMessage::error(ErrorKind::Cancelled, "")),
            Some(Err(ExecError::Cancelled))
        );
        let mut c = RunCollector::new(&spec(3));
        assert!(matches!(
            c.message(welcome(false)),
            Some(Err(ExecError::Unsupported(_)))
        ));
        assert!(matches!(RunCollector::closed("x"), ExecError::Environment(m) if m.contains('x')));
    }
}
