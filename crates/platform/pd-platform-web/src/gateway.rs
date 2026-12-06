//! The web terminal: a [`PtyLauncher`] whose sessions are shells on a
//! machine the user controls, reached through the WebSocket gateway
//! (spike S1.3, `spikes/gateway`). Browsers cannot start programs, so this
//! is the web's only terminal.
//!
//! ## Protocol (from S1.3)
//! - Binary frames carry terminal bytes, both ways.
//! - Text frames carry JSON control messages from the client: first
//!   `{"type":"auth","token":"…"}`, then `{"type":"resize","cols":…,"rows":…}`.
//! - The gateway closes the socket when the shell exits.
//!
//! ## Where the settings come from
//! The page is opened as `…/#token=<token>&gw=wss://host:port`. A fragment
//! is never sent with HTTP requests; the app removes it from the address bar
//! once read, so the token does not stay in the history.
//!
//! [`PtyLauncher`]: pd_ports::PtyLauncher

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

/// The gateway the S1.3 spike listens on by default.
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

    /// The first message on the socket.
    #[must_use]
    pub fn auth_message(&self) -> String {
        // The token's characters need no JSON escaping (checked in `new`).
        format!(r#"{{"type":"auth","token":"{}"}}"#, self.token)
    }

    /// A short name for the UI: the gateway's host and port.
    #[must_use]
    pub fn host(&self) -> &str {
        let rest = self.url.split_once("://").map_or(&*self.url, |(_, r)| r);
        rest.split(['/', '?', '#']).next().unwrap_or(rest)
    }
}

/// The resize control message.
#[must_use]
pub fn resize_message(cols: u16, rows: u16) -> String {
    format!(r#"{{"type":"resize","cols":{cols},"rows":{rows}}}"#)
}

#[cfg(target_arch = "wasm32")]
pub use web::{GatewayPty, take_from_location};

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::sync::Arc;

    use pd_ports::{
        CancellationToken, Capabilities, CommandOutput, CommandSpec, ExecError,
        ExecutionEnvironment, PtyError, PtyOutput, PtySession, SpawnRequest, storage::BoxFuture,
    };
    use pd_session::{EnvironmentKind, EnvironmentRef};
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::prelude::*;
    use web_sys::{BinaryType, CloseEvent, MessageEvent, WebSocket};

    use super::{GatewayConfig, resize_message};

    /// Bytes queued while the socket is still connecting.
    const MAX_PENDING: usize = 1 << 16;

    #[allow(clippy::struct_field_names)]
    struct Handlers {
        _on_open: Closure<dyn FnMut()>,
        _on_message: Closure<dyn FnMut(MessageEvent)>,
        _on_close: Closure<dyn FnMut(CloseEvent)>,
    }

    struct Conn {
        ws: WebSocket,
        config: GatewayConfig,
        output: Arc<dyn PtyOutput>,
        size: (u16, u16),
        /// Input typed before the socket opened.
        pending: Vec<u8>,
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

    fn log(line: &str) {
        web_sys::console::log_1(&JsValue::from_str(line));
    }

    /// Ends the session once: the console then offers to reconnect.
    fn finish(id: u32, why: &str) {
        let output = with_conn(id, |c| {
            (!std::mem::replace(&mut c.ended, true)).then(|| Arc::clone(&c.output))
        })
        .flatten();
        if let Some(output) = output {
            log(&format!("pd::gateway session ended: {why}"));
            output.exited(None);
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

    /// Terminal sessions on a remote machine, through the gateway.
    #[derive(Debug, Clone)]
    pub struct GatewayPty {
        config: GatewayConfig,
    }

    impl GatewayPty {
        #[must_use]
        pub fn new(config: GatewayConfig) -> Self {
            Self { config }
        }
    }

    impl ExecutionEnvironment for GatewayPty {
        fn describe(&self) -> EnvironmentRef {
            EnvironmentRef {
                key: format!("gateway:{}", self.config.host()),
                kind: EnvironmentKind::RemoteGateway,
                name: "remote".into(),
            }
        }

        fn capabilities(&self) -> Capabilities {
            // Commands to completion need the protocol's exec request (2.4).
            Capabilities {
                terminals: true,
                commands: false,
            }
        }

        fn run(
            &self,
            _: CommandSpec,
            _: CancellationToken,
        ) -> BoxFuture<'static, Result<CommandOutput, ExecError>> {
            Box::pin(std::future::ready(Err(ExecError::Unsupported(
                "the gateway does not run commands yet".into(),
            ))))
        }

        fn open_terminal(
            &self,
            request: SpawnRequest,
            output: Arc<dyn PtyOutput>,
        ) -> Result<Box<dyn PtySession>, PtyError> {
            let ws = WebSocket::new(&self.config.url)
                .map_err(|e| PtyError::Spawn(format!("cannot open {}: {e:?}", self.config.url)))?;
            ws.set_binary_type(BinaryType::Arraybuffer);
            let id = NEXT_ID.with(|n| {
                let id = n.get();
                n.set(id.wrapping_add(1).max(1));
                id
            });

            let on_open = Closure::<dyn FnMut()>::new(move || {
                with_conn(id, |c| {
                    let _ = c.ws.send_with_str(&c.config.auth_message());
                    let _ = c.ws.send_with_str(&resize_message(c.size.0, c.size.1));
                    if !c.pending.is_empty() {
                        let _ = c.ws.send_with_u8_array(&std::mem::take(&mut c.pending));
                    }
                });
            });
            let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
                let Ok(buf) = e.data().dyn_into::<js_sys::ArrayBuffer>() else {
                    return; // the gateway sends no text frames
                };
                let bytes = js_sys::Uint8Array::new(&buf).to_vec();
                // Not called under the map's borrow: the output may wake the UI.
                if let Some(output) = with_conn(id, |c| Arc::clone(&c.output)) {
                    output.output(bytes);
                }
            });
            let on_close = Closure::<dyn FnMut(CloseEvent)>::new(move |e: CloseEvent| {
                let why = if e.reason().is_empty() {
                    format!("closed ({})", e.code())
                } else {
                    format!("{} ({})", e.reason(), e.code())
                };
                finish(id, &why);
            });
            ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
            ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
            ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));

            CONNS.with(|c| {
                c.borrow_mut().insert(
                    id,
                    Conn {
                        ws,
                        config: self.config.clone(),
                        output,
                        size: (request.cols.max(1), request.rows.max(1)),
                        pending: Vec::new(),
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
                    let _ = c.ws.send_with_str(&resize_message(c.size.0, c.size.1));
                }
            });
            Ok(())
        }

        fn kill(&mut self) {
            let conn = CONNS.with(|c| c.borrow_mut().remove(&self.id));
            if let Some(c) = conn {
                c.ws.set_onopen(None);
                c.ws.set_onmessage(None);
                c.ws.set_onclose(None);
                let _ = c.ws.close();
            }
        }
    }

    impl Drop for GatewaySession {
        fn drop(&mut self) {
            self.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragment_needs_an_acceptable_token() {
        let c = GatewayConfig::from_fragment("#token=abc123").unwrap();
        assert_eq!(c.url, DEFAULT_GATEWAY);
        assert_eq!(c.auth_message(), r#"{"type":"auth","token":"abc123"}"#);
        assert_eq!(GatewayConfig::from_fragment(""), None);
        assert_eq!(GatewayConfig::from_fragment("#gw=ws://x:1"), None);
        assert_eq!(GatewayConfig::from_fragment("#token="), None);
        // Characters that could break out of the JSON message.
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

    #[test]
    fn resize_message_matches_the_gateway() {
        assert_eq!(
            resize_message(80, 24),
            r#"{"type":"resize","cols":80,"rows":24}"#
        );
    }
}
