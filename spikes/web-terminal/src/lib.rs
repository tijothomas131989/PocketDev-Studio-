//! Spike S1.3, browser side: a Slint/wasm terminal connected to the gateway
//! (`spikes/gateway`) over a WebSocket. The screen model and renderer
//! come from the S1.2 spike (renderer C).
//!
//! The page is opened as `index.html#token=<token>&gw=ws://127.0.0.1:7681`.
//! The fragment stays in the browser: it is not sent with HTTP requests.
//!
//! Measured here: keystroke echo time (key sent → next output from the
//! shell), logged to the console as `pd-gw rtt <ms>` and shown in the status
//! line.

/// Slint-generated UI types. Lint exemptions apply to generated code only.
#[allow(
    missing_debug_implementations,
    clippy::all,
    clippy::pedantic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo,
    clippy::print_stdout,
    clippy::print_stderr
)]
pub mod ui {
    slint::include_modules!();
}

/// Terminal grid shown in the browser.
pub const COLS: usize = 100;
pub const ROWS: usize = 30;

/// Settings read from the URL fragment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fragment {
    pub token: String,
    pub gateway: String,
}

/// Parses `#token=…&gw=…` (the leading `#` is optional). The gateway
/// defaults to `ws://127.0.0.1:7681`; only `ws://` and `wss://` URLs are
/// accepted.
#[must_use]
pub fn parse_fragment(hash: &str) -> Option<Fragment> {
    let mut token = None;
    let mut gateway = "ws://127.0.0.1:7681".to_owned();
    for pair in hash.trim_start_matches('#').split('&') {
        match pair.split_once('=') {
            Some(("token", v)) if !v.is_empty() => token = Some(v.to_owned()),
            Some(("gw", v)) if v.starts_with("ws://") || v.starts_with("wss://") => {
                v.clone_into(&mut gateway);
            }
            _ => {}
        }
    }
    Some(Fragment {
        token: token?,
        gateway,
    })
}

/// The bytes a terminal expects for a key, from Slint's `KeyEvent.text`
/// and whether Control was held.
#[must_use]
pub fn key_bytes(text: &str, control: bool) -> Vec<u8> {
    match text {
        "\n" | "\r" => b"\r".to_vec(),
        "\u{8}" => vec![0x7f],
        "\u{7f}" => b"\x1b[3~".to_vec(),
        "\u{f700}" => b"\x1b[A".to_vec(),
        "\u{f701}" => b"\x1b[B".to_vec(),
        "\u{f702}" => b"\x1b[D".to_vec(),
        "\u{f703}" => b"\x1b[C".to_vec(),
        "\u{f729}" => b"\x1b[H".to_vec(),
        "\u{f72b}" => b"\x1b[F".to_vec(),
        _ => {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                // Ctrl+letter: the control character (Ctrl+C is 0x03).
                (Some(c), None) if control && c.is_ascii_alphabetic() => {
                    vec![(c.to_ascii_lowercase() as u8) & 0x1f]
                }
                // Other private-use codes are keys a shell has no use for.
                (Some(c), None) if ('\u{f700}'..='\u{f8ff}').contains(&c) => Vec::new(),
                _ => text.as_bytes().to_vec(),
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::RefCell;
    use std::rc::Rc;

    use pd_spike_terminal::grid::{DEFAULT_BG, DEFAULT_FG, Terminal};
    use pd_spike_terminal::render::{Metrics, RowImagesRenderer};
    use slint::ComponentHandle as _;
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::prelude::*;
    use web_sys::{BinaryType, CloseEvent, MessageEvent, WebSocket};

    use super::{COLS, ROWS, key_bytes, parse_fragment};
    use crate::ui::WebTerminal;

    struct Session {
        term: Terminal,
        renderer: RowImagesRenderer,
        /// When the last key was sent (ms, `performance.now()`), until the
        /// shell's next output arrives.
        key_sent_at: Option<f64>,
        rtts: Vec<f64>,
    }

    fn now() -> f64 {
        web_sys::window()
            .and_then(|w| w.performance())
            .map_or(0.0, |p| p.now())
    }

    fn log(line: &str) {
        web_sys::console::log_1(&JsValue::from_str(line));
    }

    fn colour(c: [u8; 3]) -> slint::Color {
        slint::Color::from_rgb_u8(c[0], c[1], c[2])
    }

    fn median(v: &[f64]) -> f64 {
        let mut s = v.to_vec();
        s.sort_by(f64::total_cmp);
        s.get(s.len() / 2).copied().unwrap_or(0.0)
    }

    #[allow(clippy::cast_precision_loss)] // cell sizes are a few pixels
    pub fn run() -> Result<(), String> {
        let hash = web_sys::window()
            .and_then(|w| w.location().hash().ok())
            .unwrap_or_default();
        let ui = WebTerminal::new().map_err(|e| e.to_string())?;
        ui.set_screen_bg(colour(DEFAULT_BG));
        ui.set_status_fg(colour(DEFAULT_FG));
        let m = Metrics::new(14.0)?;
        let term = Terminal::new(COLS, ROWS);
        let renderer = RowImagesRenderer::new(&term.screen, m)?;
        ui.set_rows(renderer.model());
        ui.set_cell_h(m.cell_h as f32);
        ui.set_screen_w((m.cell_w as usize * COLS) as f32);

        let Some(fragment) = parse_fragment(&hash) else {
            ui.set_status("Open this page as index.html#token=<gateway token>".into());
            return ui.run().map_err(|e| e.to_string());
        };
        ui.set_status(format!("connecting to {}", fragment.gateway).into());
        let ws = WebSocket::new(&fragment.gateway).map_err(|e| format!("{e:?}"))?;
        ws.set_binary_type(BinaryType::Arraybuffer);
        let session = Rc::new(RefCell::new(Session {
            term,
            renderer,
            key_sent_at: None,
            rtts: Vec::new(),
        }));

        let on_open = {
            let (ws, weak, token) = (ws.clone(), ui.as_weak(), fragment.token);
            Closure::<dyn FnMut()>::new(move || {
                let _ = ws.send_with_str(&format!(r#"{{"type":"auth","token":"{token}"}}"#));
                let _ = ws.send_with_str(&format!(
                    r#"{{"type":"resize","cols":{COLS},"rows":{ROWS}}}"#
                ));
                if let Some(ui) = weak.upgrade() {
                    ui.set_status("connected".into());
                }
            })
        };
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        on_open.forget();

        let on_message = {
            let (session, weak) = (Rc::clone(&session), ui.as_weak());
            Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
                let Ok(buf) = e.data().dyn_into::<js_sys::ArrayBuffer>() else {
                    return;
                };
                let bytes = js_sys::Uint8Array::new(&buf).to_vec();
                let mut s = session.borrow_mut();
                if let Some(sent) = s.key_sent_at.take() {
                    let rtt = now() - sent;
                    s.rtts.push(rtt);
                    log(&format!("pd-gw rtt {rtt:.2}"));
                    if let Some(ui) = weak.upgrade() {
                        ui.set_status(
                            format!(
                                "connected · keystroke echo median {:.1} ms over {} keys",
                                median(&s.rtts),
                                s.rtts.len()
                            )
                            .into(),
                        );
                    }
                }
                let s = &mut *s;
                s.term.feed(&bytes);
                let damage = s.term.screen.take_damage();
                s.renderer.apply(&s.term.screen, &damage);
            })
        };
        ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        on_message.forget();

        let on_close = {
            let weak = ui.as_weak();
            Closure::<dyn FnMut(CloseEvent)>::new(move |e: CloseEvent| {
                let text = format!("disconnected: {} {}", e.code(), e.reason());
                log(&format!("pd-gw {text}"));
                if let Some(ui) = weak.upgrade() {
                    ui.set_status(text.into());
                }
            })
        };
        ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
        on_close.forget();

        ui.on_key({
            let (ws, session) = (ws.clone(), Rc::clone(&session));
            move |text, control| {
                let bytes = key_bytes(&text, control);
                if !bytes.is_empty() && ws.ready_state() == WebSocket::OPEN {
                    session.borrow_mut().key_sent_at = Some(now());
                    let _ = ws.send_with_u8_array(&bytes);
                }
            }
        });
        ui.run().map_err(|e| e.to_string())
    }

    #[wasm_bindgen(start)]
    pub fn start() -> Result<(), JsValue> {
        run().map_err(|e| JsValue::from_str(&e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragment_needs_a_token_and_accepts_only_websocket_gateways() {
        assert_eq!(
            parse_fragment("#token=abc"),
            Some(Fragment {
                token: "abc".into(),
                gateway: "ws://127.0.0.1:7681".into()
            })
        );
        assert_eq!(
            parse_fragment("token=abc&gw=wss://host:9/x").map(|f| f.gateway),
            Some("wss://host:9/x".into())
        );
        assert_eq!(
            parse_fragment("#token=abc&gw=javascript:alert(1)").map(|f| f.gateway),
            Some("ws://127.0.0.1:7681".into())
        );
        assert_eq!(parse_fragment("#gw=ws://x"), None);
        assert_eq!(parse_fragment(""), None);
    }

    #[test]
    fn keys_map_to_terminal_bytes() {
        assert_eq!(key_bytes("a", false), b"a");
        assert_eq!(key_bytes("é", false), "é".as_bytes());
        assert_eq!(key_bytes("\n", false), b"\r");
        assert_eq!(key_bytes("\u{8}", false), [0x7f]);
        assert_eq!(key_bytes("\u{f700}", false), b"\x1b[A");
        assert_eq!(key_bytes("c", true), [0x03]);
        assert_eq!(key_bytes("C", true), [0x03]);
        assert_eq!(key_bytes("\u{f704}", false), b""); // F1: nothing yet
    }
}
