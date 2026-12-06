//! The workspace screen's terminal.
//!
//! Without a session it shows a demo transcript, drawn by the real
//! renderer. Once the composition root calls [`attach`] with a
//! [`PtyLauncher`] (desktop, Android), it runs the platform shell: output
//! through a [`Console`], keys and pastes to the program, selection and
//! copy, wheel scrolling through the history, and a new shell on Enter
//! after the old one ends.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use pd_ports::{PtyLauncher, SpawnRequest};
use pd_terminal::input::{Modifiers, encode_focus, encode_key, encode_paste};
use pd_terminal::{SelectionKind, Terminal};
use pd_theme_model::ThemeTokens;
use slint::{ComponentHandle as _, SharedString, Timer, TimerMode};

use super::console::{Console, Status};
use super::keys::{KeyAction, map_key};
use super::{DEFAULT_FONT_PX, TerminalRenderer, native_clock, palette_from_tokens};
use crate::ui::AppWindow;

/// Output that exercises what the renderer draws: colours, attributes, the
/// line-drawing set, wide characters and the prompt.
pub const DEMO: &[u8] = "\x1b]0;pocketdev\x07\
\x1b[1;34m~/pocketdev\x1b[0m $ cargo xtask ci\r\n\
\x1b[32m✓\x1b[0m fmt  \x1b[32m✓\x1b[0m clippy  \x1b[32m✓\x1b[0m tests  \x1b[32m✓\x1b[0m layers\r\n\
\x1b[33mwarning\x1b[0m: \x1b[1mbold\x1b[0m \x1b[2mdim\x1b[0m \x1b[4munderline\x1b[0m \x1b[7m inverse \x1b[0m \x1b[9mstrike\x1b[0m\r\n\
\x1b[31m red \x1b[32m green \x1b[33m yellow \x1b[34m blue \x1b[35m magenta \x1b[36m cyan\x1b[0m\r\n\
\x1b[38;5;208m██\x1b[38;5;45m██\x1b[38;5;201m██\x1b[0m 256 colours  \x1b[38;2;255;105;180m██\x1b[0m true colour\r\n\
\x1b(0lqqqqqqk\x1b(B wide: 漢字  arrows: → ⇒  -> != ==\r\n\
\x1b(0x\x1b(B grid \x1b(0x\x1b(B\r\n\
\x1b(0mqqqqqqj\x1b(B\r\n\
\x1b[1;34m~/pocketdev\x1b[0m $ \x1b[5 q"
    .as_bytes();

/// Drawing updates between two frame-time log lines (the probe's window).
const PROBE_WINDOW: usize = 240;

/// Cursor blink half-period.
const BLINK: Duration = Duration::from_millis(530);

struct State {
    window: slint::Weak<AppWindow>,
    console: Console,
    renderer: TerminalRenderer,
    launcher: Option<Arc<dyn PtyLauncher>>,
    blink_on: bool,
    focused: bool,
    /// Drawing updates since the probe was last logged.
    since_log: usize,
}

impl State {
    fn redraw(&mut self) {
        self.renderer.set_blink_on(self.blink_on);
        self.renderer.set_focused(self.focused);
        if self.renderer.update(self.console.terminal.screen_mut()) == 0 {
            return;
        }
        if let Some(w) = self.window.upgrade() {
            w.set_terminal_text(SharedString::from(
                self.console.terminal.screen().visible_text(),
            ));
        }
        // The frame-time probe: one log line per full window of samples.
        self.since_log += 1;
        if self.since_log >= PROBE_WINDOW {
            self.since_log = 0;
            tracing::info!(target: "pd::terminal", "{}", self.renderer.stats().summary());
        }
    }

    fn scale(&self) -> f32 {
        self.window
            .upgrade()
            .map_or(1.0, |w| w.window().scale_factor())
    }

    /// Fits the grid to `width` × `height` logical pixels.
    fn fit(&mut self, width: f32, height: f32) {
        let scale = self.scale();
        if let Err(e) = self.renderer.set_font(DEFAULT_FONT_PX, scale) {
            tracing::warn!(target: "pd::terminal", "font: {e}");
            return;
        }
        let m = self.renderer.metrics();
        if let Some(w) = self.window.upgrade() {
            #[allow(clippy::cast_precision_loss)]
            w.set_terminal_cell_height(m.cell_h as f32 / scale);
        }
        let (cols, lines) = m.grid_for(width * scale, height * scale);
        let (cols, lines) = (cols.max(2), lines.max(1));
        if self.console.status() == &Status::Idle {
            let s = self.console.terminal.screen();
            if (s.cols(), s.lines()) != (cols, lines) {
                // A transcript, not a session: replay it at the new size.
                self.console.terminal = Terminal::new(cols, lines);
                self.console.terminal.feed(DEMO);
            }
        } else {
            self.console.resize(cols, lines);
        }
        self.redraw();
    }

    fn start_session(&mut self) {
        let Some(launcher) = self.launcher.clone() else {
            return;
        };
        if self.console.status() == &Status::Idle {
            // Leave the demo behind: a clean screen of the same size.
            let s = self.console.terminal.screen();
            self.console.terminal = Terminal::new(s.cols(), s.lines());
        }
        self.console
            .start(launcher.as_ref(), SpawnRequest::default(), wake);
        self.redraw();
    }

    /// The cell under a point in logical pixels.
    fn cell_at(&self, x: f32, y: f32) -> (usize, usize) {
        let scale = self.scale();
        let m = self.renderer.metrics();
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let at = |v: f32, cell: u32| (v.max(0.0) * scale / cell as f32) as usize;
        (at(y, m.cell_h), at(x, m.cell_w))
    }

    fn key(&mut self, text: &str, mods: Modifiers) -> bool {
        match map_key(text, mods) {
            KeyAction::Pass => false,
            KeyAction::Copy => {
                if let (Some(text), Some(w)) = (
                    self.console.terminal.screen().selection_text(),
                    self.window.upgrade(),
                ) {
                    w.invoke_copy_to_clipboard(SharedString::from(text));
                }
                true
            }
            KeyAction::Paste => {
                if let Some(w) = self.window.upgrade() {
                    let text = w.invoke_paste_from_clipboard();
                    w.invoke_clear_paste_buffer();
                    let state = self.console.terminal.screen().modes();
                    self.send(&encode_paste(&text, &state));
                }
                true
            }
            KeyAction::ScrollPages(pages) => {
                let lines = self.console.terminal.screen().lines();
                let rows = isize::try_from(lines).unwrap_or(isize::MAX);
                self.console
                    .terminal
                    .screen_mut()
                    .scroll_display(rows.saturating_mul(pages as isize));
                self.redraw();
                true
            }
            KeyAction::Text(text) => {
                self.send(text.as_bytes());
                true
            }
            KeyAction::Key(key, mods) => {
                if matches!(self.console.status(), Status::Ended(_) | Status::Failed(_))
                    && key == pd_terminal::input::Key::Enter
                {
                    self.start_session();
                    return true;
                }
                let state = self.console.terminal.screen().modes();
                self.send(&encode_key(key, mods, &state));
                true
            }
        }
    }

    /// Input for the program: the view returns to the live screen.
    fn send(&mut self, bytes: &[u8]) {
        if bytes.is_empty() || self.console.status() != &Status::Running {
            return;
        }
        let screen = self.console.terminal.screen_mut();
        screen.scroll_to_bottom();
        screen.clear_selection();
        self.console.write(bytes);
        self.blink_on = true;
        self.redraw();
    }

    fn pointer(&mut self, kind: i32, x: f32, y: f32) {
        let (row, col) = self.cell_at(x, y);
        let screen = self.console.terminal.screen_mut();
        match kind {
            0 => screen.clear_selection(),
            1 => {
                if screen.has_selection() {
                    screen.extend_selection(row, col);
                } else {
                    screen.start_selection(row, col, SelectionKind::Simple);
                }
            }
            3 => screen.start_selection(row, col, SelectionKind::Word),
            _ => {}
        }
        self.redraw();
    }
}

thread_local! {
    static STATE: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
    static BLINK_TIMER: Timer = Timer::default();
}

fn with_state(f: impl FnOnce(&mut State)) {
    let state = STATE.with(|cell| cell.borrow().clone());
    if let Some(state) = state {
        f(&mut state.borrow_mut());
    }
}

/// Called from a session's reader thread: drain on the UI thread.
fn wake() {
    let _ = slint::invoke_from_event_loop(|| {
        with_state(|s| {
            if s.console.pump() {
                s.blink_on = true;
                s.redraw();
            }
        });
    });
}

/// Connects the workspace terminal to the window (UI thread).
pub(crate) fn install(window: &AppWindow, tokens: &ThemeTokens) {
    let scale = window.window().scale_factor();
    let renderer = match TerminalRenderer::new(
        DEFAULT_FONT_PX,
        scale,
        palette_from_tokens(tokens),
        native_clock,
    ) {
        Ok(r) => r,
        Err(e) => {
            tracing::error!(target: "pd::terminal", "the terminal cannot draw: {e}");
            return;
        }
    };
    window.set_terminal_rows(renderer.model());
    let mut terminal = Terminal::new(60, 9);
    terminal.feed(DEMO);
    let state = Rc::new(RefCell::new(State {
        window: window.as_weak(),
        console: Console::new(terminal),
        renderer,
        launcher: None,
        blink_on: true,
        focused: false,
        since_log: 0,
    }));
    state.borrow_mut().redraw();

    window.on_terminal_grid_resized(|w, h| with_state(|s| s.fit(w, h)));
    window.on_terminal_key(|text, ctrl, alt, shift, meta| {
        let mods = Modifiers {
            shift,
            alt,
            ctrl,
            meta,
        };
        let mut used = false;
        with_state(|s| used = s.key(&text, mods));
        used
    });
    window.on_terminal_pointer(|kind, x, y| with_state(|s| s.pointer(kind, x, y)));
    window.on_terminal_scroll(|rows| {
        with_state(|s| {
            #[allow(clippy::cast_possible_truncation)]
            let rows = rows.round() as isize;
            if rows != 0 {
                s.console.terminal.screen_mut().scroll_display(rows);
                s.redraw();
            }
        });
    });
    window.on_terminal_focus_changed(|on| {
        with_state(|s| {
            s.focused = on;
            let modes = s.console.terminal.screen().modes();
            let report = encode_focus(on, &modes);
            if !report.is_empty() {
                s.console.write(&report);
            }
            s.redraw();
        });
    });
    BLINK_TIMER.with(|t| {
        t.start(TimerMode::Repeated, BLINK, || {
            with_state(|s| {
                s.blink_on = !s.blink_on;
                s.redraw();
            });
        });
    });
    STATE.with(|cell| *cell.borrow_mut() = Some(state));
}

/// Runs the platform shell in the workspace terminal (UI thread). Call it
/// after [`crate::launch`] on platforms with local terminals.
pub fn attach(launcher: Arc<dyn PtyLauncher>) {
    with_state(|s| {
        tracing::info!(target: "pd::terminal", "local terminal: {}", launcher.shell_name());
        s.launcher = Some(launcher);
        s.start_session();
    });
}

/// Follows the theme (called on every step of a theme transition).
pub(crate) fn set_tokens(tokens: &ThemeTokens) {
    with_state(|s| {
        s.renderer.set_colours(palette_from_tokens(tokens));
        s.redraw();
    });
}

/// The frame-time probe's summary, if the terminal is installed.
#[must_use]
pub fn frame_summary() -> Option<String> {
    STATE.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|s| s.borrow().renderer.stats().summary())
    })
}
