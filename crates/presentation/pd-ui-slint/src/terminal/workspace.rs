//! The workspace screen's terminal. Until a session is connected (Stage 1.3)
//! it shows a demo transcript, drawn by the real renderer at the window's
//! size, scale factor and theme, with a blinking cursor.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use pd_terminal::Terminal;
use pd_theme_model::ThemeTokens;
use slint::{ComponentHandle as _, SharedString, Timer, TimerMode};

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
    terminal: Terminal,
    renderer: TerminalRenderer,
    blink_on: bool,
    /// Drawing updates since the probe was last logged.
    since_log: usize,
}

impl State {
    fn redraw(&mut self) {
        self.renderer.set_blink_on(self.blink_on);
        if self.renderer.update(self.terminal.screen_mut()) == 0 {
            return;
        }
        if let Some(w) = self.window.upgrade() {
            w.set_terminal_text(SharedString::from(self.terminal.screen().visible_text()));
        }
        // The frame-time probe: one log line per full window of samples.
        self.since_log += 1;
        if self.since_log >= PROBE_WINDOW {
            self.since_log = 0;
            tracing::info!(target: "pd::terminal", "{}", self.renderer.stats().summary());
        }
    }

    /// Fits the grid to `width` × `height` logical pixels.
    fn fit(&mut self, width: f32, height: f32) {
        let Some(w) = self.window.upgrade() else {
            return;
        };
        let scale = w.window().scale_factor();
        if let Err(e) = self.renderer.set_font(DEFAULT_FONT_PX, scale) {
            tracing::warn!(target: "pd::terminal", "font: {e}");
            return;
        }
        let m = self.renderer.metrics();
        #[allow(clippy::cast_precision_loss)]
        w.set_terminal_cell_height(m.cell_h as f32 / scale);
        let (cols, lines) = m.grid_for(width * scale, height * scale);
        let (cols, lines) = (cols.max(2), lines.max(1));
        let s = self.terminal.screen();
        if (s.cols(), s.lines()) != (cols, lines) {
            // A transcript, not a session: replay it at the new size.
            self.terminal = Terminal::new(cols, lines);
            self.terminal.feed(DEMO);
        }
        self.redraw();
    }
}

thread_local! {
    static STATE: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
    static BLINK_TIMER: Timer = Timer::default();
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
        terminal,
        renderer,
        blink_on: true,
        since_log: 0,
    }));
    state.borrow_mut().redraw();

    let s = Rc::downgrade(&state);
    window.on_terminal_grid_resized(move |w, h| {
        if let Some(s) = s.upgrade() {
            s.borrow_mut().fit(w, h);
        }
    });
    let s = Rc::downgrade(&state);
    BLINK_TIMER.with(|t| {
        t.start(TimerMode::Repeated, BLINK, move || {
            if let Some(s) = s.upgrade() {
                let mut s = s.borrow_mut();
                s.blink_on = !s.blink_on;
                s.redraw();
            }
        });
    });
    STATE.with(|cell| *cell.borrow_mut() = Some(state));
}

/// Follows the theme (called on every step of a theme transition).
pub(crate) fn set_tokens(tokens: &ThemeTokens) {
    STATE.with(|cell| {
        if let Some(state) = cell.borrow().as_ref() {
            let mut s = state.borrow_mut();
            s.renderer.set_colours(palette_from_tokens(tokens));
            s.redraw();
        }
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
