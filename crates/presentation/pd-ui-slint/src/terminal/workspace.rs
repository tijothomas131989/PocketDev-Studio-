//! The workspace screen's terminal.
//!
//! Without an environment it shows a demo transcript, drawn by the real
//! renderer. Once the composition root calls [`attach`] with an
//! [`ExecutionEnvironment`] (this device, or the web's gateway), it runs
//! sessions there: output through a [`Console`], keys and pastes to the
//! program, selection and copy, wheel scrolling through the history, and a
//! new shell on Enter after the old one ends.
//!
//! Several sessions can be open ([`Sessions`], at most 8), shown as tabs.
//! The front session's console is `State::console`; the others wait in
//! `State::background` and keep reading their programs' output.
//!
//! Pointer input goes through [`Gestures`]: mouse reports when the program
//! asks for them, selection otherwise, and touch scrolling and long-press
//! selection. Phones get a row of extra keys (Esc, Tab, Ctrl, Alt, arrows)
//! once the terminal has been touched; Ctrl and Alt latch for the next key.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use pd_app::terminal::{History, ScriptLibrary, TerminalSettings};
use pd_app::{AppController, SessionSummary};
use pd_core::Timestamp;
use pd_ports::{
    Clock, ExecutionEnvironment, ProcessStats, PtyError, PtyLauncher, PtyOutput, PtySession,
    SpawnRequest, TerminalDevice,
};
use pd_session::{SessionId, SessionState, Sessions};
use pd_terminal::input::{
    Key, Modifiers, MouseAction, MouseButton, encode_focus, encode_key, encode_mouse, encode_paste,
};
use pd_terminal::{Found, MouseMode, Palette, Rgb, Terminal};
use pd_theme_model::ThemeTokens;
use slint::{ComponentHandle as _, ModelRc, SharedString, Timer, TimerMode, VecModel};

use super::console::{Console, Status};
use super::gesture::{Effect, Gestures, Kind, PointerEvent};
use super::keys::{ExtraKey, KeyAction, extra_key, map_key};
use super::presenter;
use super::{TerminalRenderer, native_clock, palette_from_tokens};
use crate::ui::{AppWindow, PdTerminal, TerminalTab};

mod actions;

use actions::cursor_shape;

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

/// Shown when every session has been closed.
const NO_SESSIONS: &[u8] =
    b"\x1b[0;2mNo open sessions. Press Enter, or +, to start one.\x1b[0m\r\n";

/// An environment, seen as the console's launcher.
struct Launch<'a>(&'a dyn ExecutionEnvironment);

impl PtyLauncher for Launch<'_> {
    fn spawn(
        &self,
        request: SpawnRequest,
        output: Arc<dyn PtyOutput>,
    ) -> Result<Box<dyn PtySession>, PtyError> {
        self.0.open_terminal(request, output)
    }

    fn shell_name(&self) -> String {
        self.0.describe().name
    }
}

/// The session state a console's status means.
fn state_of(console: &Console) -> Option<SessionState> {
    match console.status() {
        Status::Idle => None,
        Status::Running if console.paused() => Some(SessionState::Paused),
        Status::Running => Some(SessionState::Running),
        Status::Ended(code) => Some(SessionState::Exited(*code)),
        Status::Failed(why) => Some(SessionState::Failed(why.clone())),
    }
}

/// Drawing updates between two frame-time log lines (the probe's window).
const PROBE_WINDOW: usize = 240;

/// Cursor blink half-period.
const BLINK: Duration = Duration::from_millis(530);

/// How long a finger rests before it selects.
const LONG_PRESS: Duration = Duration::from_millis(500);

/// Most rows one wheel or drag step sends to a program as keys or reports.
const MAX_SCROLL_REPORTS: usize = 10;

fn mods_from_bits(bits: i32) -> Modifiers {
    Modifiers {
        shift: bits & 1 != 0,
        alt: bits & 2 != 0,
        ctrl: bits & 4 != 0,
        meta: false,
    }
}

#[allow(clippy::struct_excessive_bools)] // one per setting and mode
struct State {
    window: slint::Weak<AppWindow>,
    /// The front session's console (the demo, or the empty notice, when
    /// there is none).
    console: Console,
    renderer: TerminalRenderer,
    /// Where new tabs open (the "+" button).
    environment: Option<Arc<dyn ExecutionEnvironment>>,
    /// Where each session runs, so a restart runs in the same one even
    /// after the default changed.
    session_envs: HashMap<SessionId, Arc<dyn ExecutionEnvironment>>,
    sessions: Sessions,
    /// The session whose console is `console`.
    front: Option<SessionId>,
    /// Consoles of the sessions behind it.
    background: HashMap<SessionId, Console>,
    next_id: u128,
    /// The grid size, for new sessions.
    grid: (usize, usize),
    blink_on: bool,
    focused: bool,
    /// Drawing updates since the probe was last logged.
    since_log: usize,
    gestures: Gestures,
    /// Fractions of a row left over from the wheel.
    wheel: f32,
    /// Ctrl and Alt from the extra-keys row, for the next key.
    latched: Modifiers,
    /// The extra-keys row is showing (the terminal was touched).
    extra_keys: bool,
    /// Tells the application which sessions are open (for Diagnostics).
    report: Box<dyn Fn(Vec<SessionSummary>)>,
    /// The application's clock (session records).
    clock: Arc<dyn Clock>,
    /// What was last reported, and logged.
    reported: Vec<SessionSummary>,
    logged: Vec<(SessionId, SessionState)>,
    /// The tab opened at start-up, until the user types in it: the saved
    /// default environment is read a moment later, and replaces it then.
    pristine: Option<SessionId>,
    /// The device's own environment (from `attach`), for the New terminal
    /// sheet.
    device: Option<Arc<dyn ExecutionEnvironment>>,
    /// Names the user gave tabs (a program's title is used otherwise).
    names: HashMap<SessionId, String>,
    /// When each session's program started (uptime).
    started: HashMap<SessionId, Timestamp>,
    /// The front session's last CPU reading: (session, CPU ms, when).
    cpu_sample: Option<(SessionId, u64, Timestamp)>,
    /// The front session's CPU use, percent of one core.
    cpu_pct: f32,
    /// The front session's processes at the last tick.
    stats: Option<ProcessStats>,
    /// A session being stopped (interrupt, then terminate, then kill).
    stopping: Option<SessionId>,
    /// Search matches in the front terminal, and the one shown.
    found: Vec<Found>,
    found_at: usize,
    /// Terminal settings (U5) and the theme's own terminal colours.
    settings: TerminalSettings,
    theme_colours: (Palette, (Rgb, u8)),
    /// The logical size of the grid area, to fit again on a font change.
    area: (f32, f32),
    history: History,
    /// The commands the History sheet shows, in its order.
    history_rows: Vec<String>,
    scripts: ScriptLibrary,
    /// The scripts the Import sheet shows, in its order (names).
    script_rows: Vec<String>,
    /// What was typed at a plain prompt since the last Enter; `None` once
    /// keys that edit the line elsewhere (arrows, Tab) make it unreliable.
    line: Option<String>,
    /// The application (saving, downloads, environments).
    app: Option<AppController>,
    /// The device's haptics, screen and file picker.
    device_ui: Option<Arc<dyn TerminalDevice>>,
    /// Where the file picker leaves a chosen script.
    picked_dir: Option<std::path::PathBuf>,
    /// The screen is being kept awake.
    awake: bool,
    /// When the toast goes away.
    toast_until: Option<Timestamp>,
}

/// "3" for session id 3, for the log.
fn short(id: SessionId) -> String {
    let s = id.to_string();
    let t = s.trim_start_matches('0');
    if t.is_empty() {
        "0".into()
    } else {
        t.to_owned()
    }
}

/// Logs what changed between two views of the sessions. Titles are left
/// out: a program sets its own title, and it can hold anything.
fn log_changes(before: &[(SessionId, SessionState)], after: &Sessions) {
    for info in after.list() {
        let old = before.iter().find(|(id, _)| *id == info.id).map(|(_, s)| s);
        if old == Some(&info.state) {
            continue;
        }
        let n = short(info.id);
        if old.is_none() {
            tracing::info!(
                target: "pd::session",
                "session {n} opened ({})",
                info.environment.kind
            );
        }
        match (&info.state, old) {
            (SessionState::Starting, Some(_)) => {
                tracing::info!(target: "pd::session", "session {n} restarting");
            }
            (SessionState::Running, Some(SessionState::Paused)) => {
                tracing::info!(target: "pd::session", "session {n} resumed");
            }
            (SessionState::Running, _) => {
                tracing::info!(target: "pd::session", "session {n} running");
            }
            (SessionState::Paused, _) => {
                tracing::info!(target: "pd::session", "session {n} paused");
            }
            (SessionState::Exited(_), _) => {
                tracing::info!(target: "pd::session", "session {n} {}", info.state);
            }
            (SessionState::Failed(_), _) => {
                tracing::warn!(target: "pd::session", "session {n} {}", info.state);
            }
            (SessionState::Starting, None) | (SessionState::Closed, _) => {}
        }
    }
    for (id, _) in before {
        if after.get(*id).is_none() {
            tracing::info!(target: "pd::session", "session {} closed", short(*id));
        }
    }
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
        self.area = (width, height);
        let scale = self.scale();
        if let Err(e) = self
            .renderer
            .set_font(f32::from(self.settings.font_px), scale)
        {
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
        self.grid = (cols, lines);
        if self.front.is_none() {
            let s = self.console.terminal.screen();
            if (s.cols(), s.lines()) != (cols, lines) {
                // A transcript, not a session: replay it at the new size.
                self.console.terminal = Terminal::new(cols, lines);
                self.console.terminal.feed(self.idle_text());
            }
        } else {
            self.console.resize(cols, lines);
        }
        for c in self.background.values_mut() {
            c.resize(cols, lines);
        }
        self.redraw();
    }

    fn idle_text(&self) -> &'static [u8] {
        if self.environment.is_some() {
            NO_SESSIONS
        } else {
            DEMO
        }
    }

    /// Records the console's status on its session, and the program's
    /// title. Returns whether the tabs need showing again.
    fn sync(sessions: &mut Sessions, id: SessionId, console: &mut Console) -> bool {
        let mut changed = false;
        if let (Some(to), Some(info)) = (state_of(console), sessions.get(id))
            && info.state != to
            && info.state.can_transition_to(&to)
        {
            changed |= sessions.transition(id, to).is_ok();
        }
        let screen = console.terminal.screen_mut();
        if screen.take_title_change() {
            let title = screen.title().to_owned();
            changed |= sessions.rename(id, &title).unwrap_or(false);
        }
        changed
    }

    /// Logs and reports what changed in the sessions.
    fn report_sessions(&mut self) {
        log_changes(&self.logged, &self.sessions);
        self.logged = self
            .sessions
            .list()
            .iter()
            .map(|s| (s.id, s.state.clone()))
            .collect();
        let now: Vec<SessionSummary> = self
            .sessions
            .list()
            .iter()
            .map(|info| SessionSummary::of(info, Some(info.id) == self.front))
            .collect();
        if now != self.reported {
            self.reported.clone_from(&now);
            (self.report)(now);
        }
    }

    /// Shows the sessions as tabs, and reports them.
    fn publish_tabs(&mut self) {
        self.report_sessions();
        let Some(w) = self.window.upgrade() else {
            return;
        };
        let tabs: Vec<TerminalTab> = self
            .sessions
            .list()
            .iter()
            .map(|info| TerminalTab {
                title: SharedString::from(
                    self.names
                        .get(&info.id)
                        .map_or(info.title.as_str(), String::as_str),
                ),
                active: Some(info.id) == self.front,
                live: info.state.is_live(),
                state: presenter::tab_state(&info.state),
                shell: SharedString::from(presenter::tab_detail(
                    &info.state,
                    &info.environment.name,
                )),
                kind: presenter::kind_of(&info.environment.kind),
            })
            .collect();
        w.set_terminal_tabs(ModelRc::new(VecModel::from(tabs)));
        w.set_terminal_can_open_tab(self.environment.is_some() && self.sessions.can_open());
        self.publish_front();
    }

    /// A terminal for a new session, with the user's scrollback and cursor.
    fn fresh_terminal(&self, cols: usize, lines: usize) -> Terminal {
        let mut t = Terminal::with_scrollback(
            cols,
            lines,
            usize::try_from(self.settings.scrollback).unwrap_or(usize::MAX),
        );
        t.screen_mut()
            .set_default_cursor_shape(cursor_shape(&self.settings));
        t
    }

    /// Starts the program of the front session (again).
    fn start_front(&mut self) {
        self.start_front_with(SpawnRequest::default());
    }

    /// Starts `request` as the front session's program.
    fn start_front_with(&mut self, request: SpawnRequest) {
        let Some(id) = self.front else {
            return;
        };
        let Some(env) = self
            .session_envs
            .get(&id)
            .cloned()
            .or_else(|| self.environment.clone())
        else {
            return;
        };
        if let Some(info) = self.sessions.get(id)
            && info.state != SessionState::Starting
        {
            let _ = self.sessions.transition(id, SessionState::Starting);
        }
        self.console.start(&Launch(env.as_ref()), request, wake);
        self.started.insert(id, self.clock.now());
        self.cpu_sample = None;
        if self.stopping == Some(id) {
            self.stopping = None;
        }
        Self::sync(&mut self.sessions, id, &mut self.console);
        self.publish_tabs();
        self.redraw();
    }

    /// Opens a new session in the default environment and puts it in front.
    fn open_tab(&mut self) {
        if let Some(env) = self.environment.clone() {
            self.open_tab_in(env);
        }
    }

    /// Opens a new session in `env` and puts it in front.
    fn open_tab_in(&mut self, env: Arc<dyn ExecutionEnvironment>) {
        self.open_tab_with(env, SpawnRequest::default(), None);
    }

    /// Opens a session running `request` in `env`, named `name`, in front.
    /// Returns whether it opened.
    fn open_tab_with(
        &mut self,
        env: Arc<dyn ExecutionEnvironment>,
        request: SpawnRequest,
        name: Option<String>,
    ) -> bool {
        if !self.sessions.can_open() {
            self.toast("Eight terminals are open: close one first");
            return false;
        }
        self.next_id += 1;
        let id = SessionId::from_u128(self.next_id);
        if self
            .sessions
            .open(id, env.describe(), self.clock.now())
            .is_err()
        {
            return false;
        }
        self.session_envs.insert(id, env);
        if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
            self.names.insert(id, name.trim().to_owned());
        }
        let (cols, lines) = self.grid;
        let fresh = Console::new(self.fresh_terminal(cols, lines));
        let behind = std::mem::replace(&mut self.console, fresh);
        if let Some(old) = self.front.replace(id) {
            self.background.insert(old, behind);
        }
        self.renderer.invalidate();
        self.start_front_with(request);
        true
    }

    /// Puts session `id` in front.
    fn switch_to(&mut self, id: SessionId) {
        if self.front == Some(id) || self.sessions.activate(id).is_err() {
            return;
        }
        let Some(next) = self.background.remove(&id) else {
            return;
        };
        let behind = std::mem::replace(&mut self.console, next);
        if let Some(old) = self.front.replace(id) {
            self.background.insert(old, behind);
        }
        self.gestures = Gestures::default();
        self.found.clear();
        self.cpu_sample = None;
        self.line = Some(String::new());
        self.renderer.invalidate();
        self.publish_tabs();
        self.redraw();
    }

    /// The session `step` places after the front one (wrapping).
    fn switch_by(&mut self, step: i32) {
        let list = self.sessions.list();
        let Some(i) = list.iter().position(|s| Some(s.id) == self.front) else {
            return;
        };
        let n = i32::try_from(list.len()).unwrap_or(1);
        let j = (i32::try_from(i).unwrap_or(0) + step).rem_euclid(n);
        if let Some(target) = usize::try_from(j).ok().and_then(|j| list.get(j)) {
            self.switch_to(target.id);
        }
    }

    /// Closes session `id`; its program is stopped.
    fn close_tab(&mut self, id: SessionId) {
        if self.sessions.close(id).is_err() {
            return;
        }
        self.session_envs.remove(&id);
        self.names.remove(&id);
        self.started.remove(&id);
        if self.stopping == Some(id) {
            self.stopping = None;
        }
        if self.front == Some(id) {
            let next = self.sessions.active().map(|s| s.id);
            let replacement = next
                .and_then(|n| self.background.remove(&n))
                .unwrap_or_else(|| {
                    let (cols, lines) = self.grid;
                    let mut t = self.fresh_terminal(cols, lines);
                    t.feed(NO_SESSIONS);
                    Console::new(t)
                });
            // Dropping the old console stops its program.
            drop(std::mem::replace(&mut self.console, replacement));
            self.front = next;
            self.gestures = Gestures::default();
            self.renderer.invalidate();
        } else {
            drop(self.background.remove(&id));
        }
        self.publish_tabs();
        self.redraw();
    }

    fn tab_at(&self, index: i32) -> Option<SessionId> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.sessions.list().get(i))
            .map(|s| s.id)
    }

    /// Applies waiting output from every session.
    fn pump_all(&mut self) {
        let mut tabs_changed = false;
        if self.console.pump() {
            self.blink_on = true;
            if self.settings.follow_output && !self.console.terminal.screen().has_selection() {
                self.console.terminal.screen_mut().scroll_to_bottom();
            }
            if let Some(id) = self.front {
                tabs_changed |= Self::sync(&mut self.sessions, id, &mut self.console);
            }
            self.redraw();
        }
        for (id, console) in &mut self.background {
            if console.pump() {
                tabs_changed |= Self::sync(&mut self.sessions, *id, console);
            }
        }
        if let Some(id) = self.stopping
            && !self.sessions.get(id).is_some_and(|i| i.state.is_live())
        {
            self.stopping = None;
            tabs_changed = true;
        }
        if tabs_changed {
            self.publish_tabs();
        }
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
        self.pristine = None;
        self.observe_key(text, mods);
        let latched = self.take_latched();
        let mods = Modifiers {
            ctrl: mods.ctrl || latched.ctrl,
            alt: mods.alt || latched.alt,
            ..mods
        };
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
            KeyAction::NewTab => {
                self.open_tab();
                true
            }
            KeyAction::CloseTab => {
                if let Some(id) = self.front {
                    self.close_tab(id);
                }
                true
            }
            KeyAction::SwitchTab(step) => {
                self.switch_by(step);
                true
            }
            KeyAction::Key(key, mods) => {
                if key == Key::Enter && self.enter_starts() {
                    return true;
                }
                let state = self.console.terminal.screen().modes();
                self.send(&encode_key(key, mods, &state));
                true
            }
        }
    }

    /// Enter with no program running: restart the front session, or open
    /// one when every session was closed. Returns whether it did.
    fn enter_starts(&mut self) -> bool {
        let own = self
            .front
            .is_some_and(|id| self.session_envs.contains_key(&id));
        if self.environment.is_none() && !own {
            return false;
        }
        if self.front.is_none() {
            self.open_tab();
            return true;
        }
        if matches!(self.console.status(), Status::Ended(_) | Status::Failed(_)) {
            self.start_front();
            return true;
        }
        false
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

    /// The latched Ctrl and Alt, cleared.
    fn take_latched(&mut self) -> Modifiers {
        let l = std::mem::take(&mut self.latched);
        if l != Modifiers::default() {
            self.show_latched();
        }
        l
    }

    fn show_latched(&self) {
        if let Some(w) = self.window.upgrade() {
            w.set_terminal_ctrl_latched(self.latched.ctrl);
            w.set_terminal_alt_latched(self.latched.alt);
        }
    }

    fn extra_key(&mut self, id: &str) {
        self.pristine = None;
        match extra_key(id) {
            Some(ExtraKey::Ctrl) => self.latched.ctrl = !self.latched.ctrl,
            Some(ExtraKey::Alt) => self.latched.alt = !self.latched.alt,
            Some(ExtraKey::Key(key)) => {
                let mods = self.take_latched();
                if !(key == Key::Enter && self.enter_starts()) {
                    let state = self.console.terminal.screen().modes();
                    self.send(&encode_key(key, mods, &state));
                }
            }
            None => {}
        }
        self.show_latched();
    }

    /// Whether pointer input goes to the program: it asked for mouse
    /// reports, the view shows the live screen, and Shift is not held.
    fn reporting(&self, mods: Modifiers) -> bool {
        let screen = self.console.terminal.screen();
        self.console.status() == &Status::Running
            && screen.modes().mouse != MouseMode::Off
            && screen.display_offset() == 0
            && !mods.shift
    }

    fn cell_h(&self) -> f32 {
        #[allow(clippy::cast_precision_loss)]
        let h = self.renderer.metrics().cell_h as f32;
        h / self.scale()
    }

    fn pointer(&mut self, kind: i32, button: i32, x: f32, y: f32, mods: i32, touch: bool) {
        let (row, col) = self.cell_at(x, y);
        let mods = mods_from_bits(mods);
        let event = PointerEvent {
            kind: match kind {
                0 => Kind::Down,
                1 => Kind::Move,
                2 => Kind::Up,
                3 => Kind::DoubleClick,
                _ => Kind::Cancel,
            },
            button: match button {
                1 => Some(MouseButton::Left),
                2 => Some(MouseButton::Middle),
                3 => Some(MouseButton::Right),
                _ => None,
            },
            row,
            col,
            y,
            mods,
            touch,
        };
        if touch && !self.extra_keys {
            self.extra_keys = true;
            if let Some(w) = self.window.upgrade() {
                w.set_terminal_extra_keys(true);
            }
        }
        let reporting = self.reporting(mods);
        let effects = self.gestures.event(event, reporting, self.cell_h());
        self.apply(effects, row, col);
    }

    fn apply(&mut self, effects: Vec<Effect>, row: usize, col: usize) {
        if effects.is_empty() {
            return;
        }
        for effect in effects {
            let screen = self.console.terminal.screen_mut();
            match effect {
                Effect::Mouse(action, r, c, mods) => {
                    let report = encode_mouse(action, r, c, mods, &screen.modes());
                    if !report.is_empty() {
                        self.console.write(&report);
                    }
                }
                Effect::SelectStart(r, c, kind) => screen.start_selection(r, c, kind),
                Effect::SelectExtend(r, c) => screen.extend_selection(r, c),
                Effect::SelectClear => screen.clear_selection(),
                Effect::Scroll(rows) => self.scroll_rows(rows, row, col, Modifiers::default()),
                Effect::ArmLongPress => LONG_PRESS_TIMER.with(|t| {
                    t.start(TimerMode::SingleShot, LONG_PRESS, || {
                        with_state(|s| {
                            let effects = s.gestures.long_press();
                            s.apply(effects, 0, 0);
                        });
                    });
                }),
                Effect::CancelLongPress => LONG_PRESS_TIMER.with(Timer::stop),
            }
        }
        self.redraw();
    }

    /// Wheel or touch scrolling by `rows` (positive goes back): reports to
    /// a program that wants the mouse, arrow keys on the alternate screen
    /// (less, vim, man), otherwise the history.
    fn scroll_rows(&mut self, rows: f32, row: usize, col: usize, mods: Modifiers) {
        if self.wheel * rows < 0.0 {
            self.wheel = 0.0; // the direction changed: drop the old remainder
        }
        self.wheel += rows;
        let whole = self.wheel.trunc();
        if whole == 0.0 {
            return;
        }
        self.wheel -= whole;
        #[allow(clippy::cast_possible_truncation)]
        let n = whole as isize;
        let count = n.unsigned_abs().min(MAX_SCROLL_REPORTS);
        let screen = self.console.terminal.screen();
        let state = screen.modes();
        let mut bytes = Vec::new();
        if self.reporting(mods) {
            let b = if n > 0 {
                MouseButton::WheelUp
            } else {
                MouseButton::WheelDown
            };
            for _ in 0..count {
                bytes.extend(encode_mouse(MouseAction::Press(b), row, col, mods, &state));
            }
        } else if screen.alternate_screen() && self.console.status() == &Status::Running {
            let key = if n > 0 { Key::Up } else { Key::Down };
            for _ in 0..count {
                bytes.extend(encode_key(key, Modifiers::default(), &state));
            }
        } else {
            self.console.terminal.screen_mut().scroll_display(n);
        }
        if !bytes.is_empty() {
            self.console.write(&bytes);
        }
        self.redraw();
    }
}

thread_local! {
    static STATE: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
    static BLINK_TIMER: Timer = Timer::default();
    static LONG_PRESS_TIMER: Timer = Timer::default();
    static STATS_TIMER: Timer = Timer::default();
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
        with_state(State::pump_all);
    });
}

/// Connects the workspace terminal to the window (UI thread).
///
/// `report` receives the open sessions whenever they change.
#[allow(clippy::too_many_lines)] // one callback per screen action
pub(crate) fn install(
    window: &AppWindow,
    tokens: &ThemeTokens,
    report: Box<dyn Fn(Vec<SessionSummary>)>,
    clock: Arc<dyn Clock>,
) {
    let scale = window.window().scale_factor();
    let theme_colours = palette_from_tokens(tokens);
    let settings = TerminalSettings::default();
    let renderer = match TerminalRenderer::new(
        f32::from(settings.font_px),
        scale,
        theme_colours.clone(),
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
        environment: None,
        session_envs: HashMap::new(),
        sessions: Sessions::new(),
        front: None,
        background: HashMap::new(),
        next_id: 0,
        grid: (60, 9),
        blink_on: true,
        focused: false,
        since_log: 0,
        gestures: Gestures::default(),
        wheel: 0.0,
        latched: Modifiers::default(),
        extra_keys: false,
        report,
        clock,
        reported: Vec::new(),
        pristine: None,
        logged: Vec::new(),
        device: None,
        names: HashMap::new(),
        started: HashMap::new(),
        cpu_sample: None,
        cpu_pct: 0.0,
        stats: None,
        stopping: None,
        found: Vec::new(),
        found_at: 0,
        settings,
        theme_colours,
        area: (0.0, 0.0),
        history: History::default(),
        history_rows: Vec::new(),
        scripts: ScriptLibrary::default(),
        script_rows: Vec::new(),
        line: Some(String::new()),
        app: None,
        device_ui: None,
        picked_dir: None,
        awake: false,
        toast_until: None,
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
    window.on_terminal_pointer(|kind, button, x, y, mods, touch| {
        with_state(|s| s.pointer(kind, button, x, y, mods, touch));
    });
    window.on_terminal_scroll(|rows, x, y, mods| {
        with_state(|s| {
            let (row, col) = s.cell_at(x, y);
            s.scroll_rows(rows, row, col, mods_from_bits(mods));
        });
    });
    window.on_terminal_extra_key(|id| with_state(|s| s.extra_key(&id)));
    window.on_terminal_new_tab(|| with_state(State::open_tab));
    window.on_terminal_tab_selected(|i| {
        with_state(|s| {
            if let Some(id) = s.tab_at(i) {
                s.switch_to(id);
            }
        });
    });
    window.on_terminal_tab_closed(|i| {
        with_state(|s| {
            if let Some(id) = s.tab_at(i) {
                s.close_tab(id);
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
    install_screen(window);
    BLINK_TIMER.with(|t| {
        t.start(TimerMode::Repeated, BLINK, || {
            with_state(|s| {
                s.blink_on = !s.blink_on;
                s.redraw();
            });
        });
    });
    STATS_TIMER.with(|t| {
        t.start(TimerMode::Repeated, Duration::from_secs(1), || {
            with_state(State::tick);
        });
    });
    STATE.with(|cell| *cell.borrow_mut() = Some(state));
}

/// The Terminal screen's toolbar, search, command line and sheets.
fn install_screen(window: &AppWindow) {
    let t = window.global::<PdTerminal<'_>>();
    t.on_pause_resume(|| with_state(State::pause_resume));
    t.on_stop(|| with_state(State::stop));
    t.on_copy_all(|| with_state(State::copy_all));
    t.on_clear(|| with_state(State::clear));
    t.on_search(|q| with_state(|s| s.search(&q)));
    t.on_search_step(|step| with_state(|s| s.search_step(step)));
    t.on_search_closed(|| with_state(State::search_closed));
    t.on_command(|text| with_state(|s| s.command(&text)));
    t.on_renamed(|i, name| with_state(|s| s.rename(i, &name)));
    t.on_key_feedback(|| with_state(|s| s.key_feedback()));
    t.on_sheet_opened(|sheet| with_state(|s| s.sheet_opened(sheet)));
    t.on_setting(|name, value| with_state(|s| s.setting(&name, value)));
    t.on_history_changed(|_, _| with_state(State::publish_history));
    t.on_history_copy(|i| with_state(|s| s.history_copy(i)));
    t.on_history_run(|i| with_state(|s| s.history_run(i)));
    t.on_history_clear(|| with_state(State::history_clear));
    t.on_import_pick(|| with_state(State::import_pick));
    t.on_import_path_read(|p| with_state(|s| s.import_path(&p)));
    t.on_import_paste(|n| with_state(|s| s.import_paste(&n)));
    t.on_import_fetch(|a| with_state(|s| s.import_fetch(&a)));
    t.on_script_run(|i| with_state(|s| s.script_run_at(i)));
    t.on_script_delete(|i| with_state(|s| s.script_delete(i)));
    t.on_kill_process(|pid| with_state(|s| s.kill_process(pid)));
}

/// Runs sessions in `environment` in the workspace terminal and opens the
/// first one (UI thread). Call it after [`crate::launch`].
pub fn attach(environment: Arc<dyn ExecutionEnvironment>) {
    with_state(|s| {
        let d = environment.describe();
        tracing::info!(target: "pd::terminal", "terminal environment: {} ({})", d.name, d.kind);
        s.device = Some(environment.clone());
        // The demo is not a session: leave it behind.
        let (cols, lines) = s.grid;
        s.console = Console::new(s.fresh_terminal(cols, lines));
        s.environment = Some(environment);
        s.open_tab();
        s.pristine = s.front;
    });
}

/// Opens a terminal tab running in `environment` (an installed Linux, say),
/// next to the tabs of the default environment (UI thread).
pub fn open_in(environment: Arc<dyn ExecutionEnvironment>) {
    with_state(|s| {
        let d = environment.describe();
        tracing::info!(target: "pd::terminal", "new tab in {} ({})", d.name, d.kind);
        if s.front.is_none() && s.environment.is_none() {
            // The demo is not a session: leave it behind.
            let (cols, lines) = s.grid;
            s.console = Console::new(s.fresh_terminal(cols, lines));
        }
        s.open_tab_in(environment);
    });
}

/// Opens new tabs (the "+" button) in `environment` from now on: the
/// default environment changed (Stage 8). Open tabs stay where they are.
/// UI thread.
pub fn use_for_new_tabs(environment: Arc<dyn ExecutionEnvironment>) {
    with_state(|s| {
        let d = environment.describe();
        if s.environment
            .as_ref()
            .is_some_and(|e| Arc::ptr_eq(e, &environment))
        {
            return;
        }
        tracing::info!(target: "pd::terminal", "new tabs open in {} ({})", d.name, d.kind);
        if s.environment.is_none() && s.front.is_none() {
            // The demo is not a session: leave it behind.
            let (cols, lines) = s.grid;
            s.console = Console::new(s.fresh_terminal(cols, lines));
            s.environment = Some(environment);
            s.open_tab();
            return;
        }
        s.environment = Some(environment);
        // The start-up tab, untouched and alone, moves to the default.
        if let Some(id) = s.pristine.take()
            && s.front == Some(id)
            && s.sessions.len() == 1
        {
            s.close_tab(id);
            s.open_tab();
            return;
        }
        s.publish_tabs();
        s.redraw();
    });
}

/// Follows the theme (called on every step of a theme transition).
pub(crate) fn set_tokens(tokens: &ThemeTokens) {
    with_state(|s| {
        s.theme_colours = palette_from_tokens(tokens);
        if s.settings.colours == pd_app::terminal::TerminalColours::FollowTheme {
            s.renderer.set_colours(s.theme_colours.clone());
        }
        s.redraw();
    });
}

/// Connects the Terminal to the application: its saved settings, history
/// and scripts are read, and later changes saved (UI thread).
pub(crate) fn connect_app(app: AppController) {
    for key in [
        pd_app::terminal::TERMINAL_SETTINGS_KEY,
        pd_app::terminal::HISTORY_KEY,
        pd_app::terminal::SCRIPTS_KEY,
    ] {
        app.load_terminal(key, move |bytes| {
            let _ = slint::invoke_from_event_loop(move || with_state(|s| s.loaded(key, bytes)));
        });
    }
    with_state(|s| s.app = Some(app));
}

/// Gives the Terminal the device's haptics, screen and file picker, and the
/// folder the picker copies chosen files into (UI thread).
pub fn attach_terminal_device(device: Arc<dyn TerminalDevice>, picked_dir: std::path::PathBuf) {
    with_state(|s| {
        s.device_ui = Some(device);
        s.picked_dir = Some(picked_dir);
    });
}

/// The device's own environment, for the New terminal sheet: its shell's
/// name and kind (0 this device, 2 a remote machine).
pub(crate) fn device_tile() -> Option<(String, i32)> {
    let state = STATE.with(|cell| cell.borrow().clone())?;
    let s = state.borrow();
    let d = s.device.as_ref()?.describe();
    Some((d.name, presenter::kind_of(&d.kind)))
}

/// The device's own environment, if attached.
pub(crate) fn device_environment() -> Option<Arc<dyn ExecutionEnvironment>> {
    let state = STATE.with(|cell| cell.borrow().clone())?;
    state.borrow().device.clone()
}

/// Opens a terminal from the New terminal sheet (UI thread).
pub(crate) fn create(environment: Arc<dyn ExecutionEnvironment>, name: &str, folder: &str) {
    with_state(|s| {
        if s.front.is_none() && s.environment.is_none() {
            // The demo is not a session: leave it behind.
            let (cols, lines) = s.grid;
            s.console = Console::new(s.fresh_terminal(cols, lines));
        }
        s.create(environment, name, folder);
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
