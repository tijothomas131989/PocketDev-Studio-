//! The Terminal screen's actions (U4) and sheets (U5): pause and stop,
//! copy, clear and search, the command line and history, renaming, the
//! settings, scripts and the inspector. The shared state is the
//! workspace's [`State`].

use std::sync::Arc;
use std::time::Duration;

use pd_app::terminal::{
    CursorStyle, HISTORY_KEY, History, SCRIPTS_KEY, SCROLLBACK_CHOICES, ScriptLibrary,
    TERMINAL_SETTINGS_KEY, TerminalColours, TerminalSettings, install_command, is_secret_name,
};
use pd_ports::{ExecutionEnvironment, ProcessSignal, PtyError, SpawnRequest};
use pd_session::{SessionId, SessionState};
use pd_terminal::CursorShape;
use pd_terminal::input::{Key, Modifiers};
use slint::{ComponentHandle as _, ModelRc, SharedString, Timer, VecModel};

use super::super::keys::{KeyAction, map_key};
use super::super::presenter;
use super::{Console, State, Status, with_state};
use crate::ui::{
    PdTerminal, TerminalFact, TerminalHistoryRow, TerminalProcessRow, TerminalScriptRow,
};

/// How long after Stop's interrupt the programs are asked to terminate,
/// and after that, killed.
const TERMINATE_AFTER: Duration = Duration::from_millis(1200);
const KILL_AFTER: Duration = Duration::from_millis(1500);
/// After the kill, how long to wait for the session to report its end.
const GIVE_UP_AFTER: Duration = Duration::from_secs(2);
/// How long a toast stays.
const TOAST_MS: i64 = 2500;

/// The terminal's cursor for a setting.
pub(super) fn cursor_shape(settings: &TerminalSettings) -> CursorShape {
    match settings.cursor {
        CursorStyle::Block => CursorShape::Block,
        CursorStyle::Bar => CursorShape::Bar,
        CursorStyle::Underline => CursorShape::Underline,
    }
}

fn session_number(id: SessionId) -> u64 {
    let n = id.as_u128();
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn idx(i: i32) -> Option<usize> {
    usize::try_from(i).ok()
}

impl State {
    fn ui(&self) -> Option<crate::ui::AppWindow> {
        self.window.upgrade()
    }

    /// Shows a short message over the terminal.
    pub(super) fn toast(&mut self, text: &str) {
        if let Some(w) = self.ui() {
            w.global::<PdTerminal<'_>>()
                .set_toast(SharedString::from(text));
        }
        let until = self.clock.now().as_unix_millis().saturating_add(TOAST_MS);
        self.toast_until = Some(pd_core::Timestamp::from_unix_millis(until));
    }

    /// The front session's state.
    fn front_state(&self) -> Option<SessionState> {
        self.front
            .and_then(|id| self.sessions.get(id))
            .map(|i| i.state.clone())
    }

    fn uptime_ms(&self) -> Option<u64> {
        let id = self.front?;
        let started = self.started.get(&id)?;
        Some(self.clock.now().millis_since(*started))
    }

    /// The header and inspector strip of the front terminal.
    pub(super) fn publish_front(&self) {
        let Some(w) = self.ui() else {
            return;
        };
        let t = w.global::<PdTerminal<'_>>();
        let state = self.front_state();
        let stopping = self.stopping.is_some() && self.stopping == self.front;
        let live = state.as_ref().is_some_and(SessionState::is_live);
        t.set_run_state(presenter::run_state(state.as_ref(), stopping));
        t.set_run_label(SharedString::from(presenter::run_label(
            state.as_ref(),
            stopping,
            if live { self.uptime_ms() } else { None },
        )));
        let screen = self.console.terminal.screen();
        let shell = self
            .front
            .and_then(|id| self.sessions.get(id))
            .map_or_else(|| "no shell".to_owned(), |i| i.environment.name.clone());
        t.set_info(SharedString::from(presenter::info_line(
            &shell,
            std::env::consts::ARCH,
            screen.cols(),
            screen.lines(),
        )));
        t.set_can_control(live && self.console.pid().is_some());
        let usage = self.stats.as_ref().filter(|_| live);
        t.set_pid(SharedString::from(
            usage.map_or_else(|| "–".to_owned(), |s| s.pid.to_string()),
        ));
        t.set_memory(SharedString::from(
            usage.map_or_else(|| "–".to_owned(), |s| presenter::bytes_text(s.memory)),
        ));
        #[allow(clippy::cast_precision_loss)]
        t.set_memory_fraction(
            usage
                .and_then(|s| {
                    s.memory_total
                        .map(|total| (s.memory as f32 / total.max(1) as f32).min(1.0))
                })
                .unwrap_or(0.0),
        );
        t.set_cpu(SharedString::from(if usage.is_some() {
            presenter::percent_text(self.cpu_pct)
        } else {
            "–".to_owned()
        }));
        t.set_cpu_fraction((self.cpu_pct / 100.0).clamp(0.0, 1.0));
        t.set_uptime(SharedString::from(
            self.uptime_ms()
                .filter(|_| live)
                .map_or_else(|| "–".to_owned(), presenter::clock_text),
        ));
    }

    /// Every second: stats, uptime, the inspector, a picked file, the
    /// toast and keeping the screen awake.
    pub(super) fn tick(&mut self) {
        let Some(w) = self.ui() else {
            return;
        };
        let on_terminal = w.get_route() == w.global::<crate::ui::PdRoute<'_>>().get_terminal();
        let awake = on_terminal && self.settings.keep_awake;
        if awake != self.awake {
            self.awake = awake;
            if let Some(d) = &self.device_ui {
                d.keep_screen_on(awake);
            }
        }
        if let Some(until) = self.toast_until
            && self.clock.now() >= until
        {
            self.toast_until = None;
            w.global::<PdTerminal<'_>>().set_toast(SharedString::new());
        }
        if !on_terminal {
            return;
        }
        let now = self.clock.now();
        self.stats = self.console.stats();
        if let (Some(id), Some(stats)) = (self.front, &self.stats) {
            if let Some((sid, cpu, at)) = self.cpu_sample
                && sid == id
            {
                self.cpu_pct = presenter::cpu_percent(cpu, stats.cpu_ms, now.millis_since(at));
            } else {
                self.cpu_pct = 0.0;
            }
            self.cpu_sample = Some((id, stats.cpu_ms, now));
        } else {
            self.cpu_pct = 0.0;
            self.cpu_sample = None;
        }
        self.publish_front();
        let sheet = w.global::<PdTerminal<'_>>().get_sheet();
        if sheet == 3 {
            self.publish_inspector();
        }
        if sheet == 2 || self.picked_dir.is_some() {
            self.collect_picked();
        }
    }

    // ── Toolbar ──

    /// Pause, Resume, or Start a stopped terminal.
    pub(super) fn pause_resume(&mut self) {
        let Some(id) = self.front else {
            self.open_tab();
            return;
        };
        match self.front_state() {
            Some(SessionState::Running) => match self.console.signal(ProcessSignal::Pause) {
                Ok(()) => {
                    let _ = self.sessions.transition(id, SessionState::Paused);
                    self.toast("Paused: its programs are frozen until Resume");
                }
                Err(e) => self.toast(&format!("Cannot pause here: {e}")),
            },
            Some(SessionState::Paused) => match self.console.signal(ProcessSignal::Resume) {
                Ok(()) => {
                    let _ = self.sessions.transition(id, SessionState::Running);
                }
                Err(e) => self.toast(&format!("Cannot resume: {e}")),
            },
            Some(SessionState::Exited(_) | SessionState::Failed(_)) => self.start_front(),
            _ => {}
        }
        self.publish_tabs();
        self.redraw();
    }

    fn console_of(&mut self, id: SessionId) -> Option<&mut Console> {
        if self.front == Some(id) {
            Some(&mut self.console)
        } else {
            self.background.get_mut(&id)
        }
    }

    /// Stop: interrupt, then terminate, then kill the front terminal's
    /// programs. The tab stays, marked stopped.
    pub(super) fn stop(&mut self) {
        let Some(id) = self.front else {
            return;
        };
        if !self.front_state().is_some_and(|s| s.is_live()) {
            return;
        }
        self.stopping = Some(id);
        match self.console.signal(ProcessSignal::Interrupt) {
            Ok(()) => {
                if self
                    .sessions
                    .get(id)
                    .is_some_and(|i| i.state == SessionState::Paused)
                {
                    let _ = self.sessions.transition(id, SessionState::Running);
                }
                Timer::single_shot(TERMINATE_AFTER, move || {
                    with_state(|s| s.escalate(id, ProcessSignal::Terminate));
                });
            }
            Err(PtyError::Unsupported(_)) => {
                // No signals here (the web's gateway): Ctrl+C, then end it.
                self.console.write(b"\x03");
                Timer::single_shot(TERMINATE_AFTER, move || {
                    with_state(|s| s.escalate(id, ProcessSignal::Kill));
                });
            }
            Err(_) => {
                self.console.force_end();
                self.stopping = None;
            }
        }
        self.publish_tabs();
    }

    fn escalate(&mut self, id: SessionId, signal: ProcessSignal) {
        if self.stopping != Some(id) || !self.sessions.get(id).is_some_and(|i| i.state.is_live()) {
            return;
        }
        let Some(console) = self.console_of(id) else {
            return;
        };
        if console.signal(signal).is_err() {
            // Nothing left to signal: end it here, so the tab cannot stay
            // "stopping".
            console.force_end();
            self.stopping = None;
            self.pump_all();
            self.publish_tabs();
            return;
        }
        match signal {
            ProcessSignal::Terminate => {
                Timer::single_shot(KILL_AFTER, move || {
                    with_state(|s| s.escalate(id, ProcessSignal::Kill));
                });
            }
            // Killed: its exit should arrive at once. If it does not (a
            // program that left the terminal holds it open), the tab ends
            // here.
            ProcessSignal::Kill => {
                Timer::single_shot(GIVE_UP_AFTER, move || with_state(|s| s.give_up(id)));
            }
            _ => {}
        }
    }

    fn give_up(&mut self, id: SessionId) {
        if self.stopping != Some(id) {
            return;
        }
        if let Some(console) = self.console_of(id) {
            console.force_end();
        }
        self.stopping = None;
        self.pump_all();
        self.publish_tabs();
    }

    pub(super) fn copy_all(&mut self) {
        let text = self.console.terminal.screen().all_text();
        let toast = presenter::copied_toast(&text);
        if !text.is_empty()
            && let Some(w) = self.ui()
        {
            w.invoke_copy_to_clipboard(SharedString::from(text));
        }
        self.toast(&toast);
    }

    /// Clears the screen and the scrollback; a shell draws its prompt again.
    pub(super) fn clear(&mut self) {
        let alternate = self.console.terminal.screen().alternate_screen();
        self.console.terminal.clear_all();
        self.found.clear();
        self.renderer.invalidate();
        if !alternate && self.console.status() == &Status::Running {
            // Ctrl+L: the shell redraws its prompt on the empty screen.
            self.console.write(b"\x0c");
        }
        self.redraw();
    }

    // ── Search ──

    pub(super) fn search(&mut self, query: &str) {
        self.found = self.console.terminal.screen().find(query);
        self.found_at = self.found.len().saturating_sub(1);
        self.show_match();
    }

    pub(super) fn search_step(&mut self, step: i32) {
        let query = self
            .ui()
            .map(|w| w.global::<PdTerminal<'_>>().get_search_text().to_string())
            .unwrap_or_default();
        let before = self.found.len();
        self.found = self.console.terminal.screen().find(&query);
        if self.found.is_empty() {
            self.show_match();
            return;
        }
        if before == self.found.len() {
            let n = self.found.len();
            let at = i64::try_from(self.found_at).unwrap_or(0) + i64::from(step);
            self.found_at =
                usize::try_from(at.rem_euclid(i64::try_from(n).unwrap_or(1))).unwrap_or(0);
        } else {
            self.found_at = self.found.len() - 1;
        }
        self.show_match();
    }

    fn show_match(&mut self) {
        let summary = if self.found.is_empty() {
            "No matches".to_owned()
        } else {
            format!("{} of {}", self.found_at + 1, self.found.len())
        };
        if let Some(f) = self.found.get(self.found_at).copied() {
            self.console.terminal.screen_mut().reveal(f);
        } else {
            self.console.terminal.screen_mut().clear_selection();
        }
        if let Some(w) = self.ui() {
            let t = w.global::<PdTerminal<'_>>();
            let empty = t.get_search_text().is_empty();
            t.set_search_summary(SharedString::from(if empty {
                String::new()
            } else {
                summary
            }));
        }
        self.redraw();
    }

    pub(super) fn search_closed(&mut self) {
        self.found.clear();
        let screen = self.console.terminal.screen_mut();
        screen.clear_selection();
        screen.scroll_to_bottom();
        self.redraw();
    }

    // ── Command line and history ──

    /// Watches keys typed into the screen, to keep commands typed at a
    /// plain prompt (U5's history).
    pub(super) fn observe_key(&mut self, text: &str, mods: Modifiers) {
        if self.console.terminal.screen().alternate_screen() {
            return;
        }
        match map_key(text, mods) {
            KeyAction::Text(t) => {
                if let Some(line) = &mut self.line {
                    line.push_str(&t);
                }
            }
            KeyAction::Key(Key::Enter, _) => {
                if let Some(line) = self.line.take() {
                    self.remember(&line);
                }
                self.line = Some(String::new());
            }
            KeyAction::Key(Key::Backspace, _) => {
                if let Some(line) = &mut self.line {
                    line.pop();
                }
            }
            KeyAction::Paste | KeyAction::Key(..) => self.line = None,
            _ => {}
        }
    }

    fn remember(&mut self, command: &str) {
        let Some(id) = self.front else {
            return;
        };
        if self
            .history
            .add(command, session_number(id), self.clock.now())
            && let Some(app) = &self.app
        {
            app.save_terminal(HISTORY_KEY, self.history.encode());
        }
    }

    /// A command from the command line: kept in the history, then typed
    /// into the front terminal with Enter. A stopped terminal starts first.
    pub(super) fn command(&mut self, text: &str) {
        self.pristine = None;
        if self.front.is_none()
            || matches!(self.console.status(), Status::Ended(_) | Status::Failed(_))
        {
            if !self.enter_starts() {
                return;
            }
            if text.trim().is_empty() {
                return;
            }
        }
        if self.front_state() == Some(SessionState::Paused) {
            self.pause_resume();
        }
        self.remember(text);
        self.line = Some(String::new());
        let mut bytes = text.replace('\n', "\r").into_bytes();
        bytes.push(b'\r');
        self.send(&bytes);
    }

    pub(super) fn publish_history(&mut self) {
        let Some(w) = self.ui() else {
            return;
        };
        let t = w.global::<PdTerminal<'_>>();
        let query = t.get_history_query().to_string();
        let only = if t.get_history_all() {
            None
        } else {
            self.front.map(session_number)
        };
        let now = self.clock.now();
        let front = self.front.map(session_number);
        let found = self.history.search(&query, only);
        self.history_rows = found.iter().map(|e| e.command.clone()).collect();
        let rows: Vec<TerminalHistoryRow> = found
            .iter()
            .map(|e| TerminalHistoryRow {
                command: SharedString::from(e.command.as_str()),
                detail: SharedString::from(format!(
                    "{}{}",
                    presenter::age_text(now.millis_since(e.at)),
                    if Some(e.terminal) == front {
                        " · this terminal"
                    } else {
                        ""
                    }
                )),
            })
            .collect();
        t.set_history(ModelRc::new(VecModel::from(rows)));
    }

    pub(super) fn history_copy(&mut self, i: i32) {
        if let Some(cmd) = idx(i).and_then(|i| self.history_rows.get(i)).cloned() {
            if let Some(w) = self.ui() {
                w.invoke_copy_to_clipboard(SharedString::from(cmd.as_str()));
            }
            self.toast("Command copied");
        }
    }

    pub(super) fn history_run(&mut self, i: i32) {
        if let Some(cmd) = idx(i).and_then(|i| self.history_rows.get(i)).cloned() {
            self.command(&cmd);
        }
    }

    pub(super) fn history_clear(&mut self) {
        self.history.clear();
        if let Some(app) = &self.app {
            app.save_terminal(HISTORY_KEY, self.history.encode());
        }
        self.publish_history();
        self.toast("History cleared");
    }

    // ── Tabs ──

    pub(super) fn rename(&mut self, i: i32, name: &str) {
        let Some(id) = self.tab_at(i) else {
            return;
        };
        let name = name.trim();
        if name.is_empty() {
            self.names.remove(&id);
        } else {
            self.names.insert(id, name.chars().take(40).collect());
        }
        self.publish_tabs();
    }

    /// Opens a terminal in `env` named `name`, starting in `folder` (the
    /// New terminal sheet).
    pub(super) fn create(&mut self, env: Arc<dyn ExecutionEnvironment>, name: &str, folder: &str) {
        let (cwd, cd) = presenter::start_folder(folder);
        let request = SpawnRequest {
            cwd,
            ..SpawnRequest::default()
        };
        let name = Some(name.to_owned()).filter(|n| !n.trim().is_empty());
        if self.open_tab_with(env, request, name)
            && let Some(cd) = cd
        {
            self.console.write(cd.as_bytes());
        }
    }

    // ── Settings ──

    /// Applies the settings to every terminal and the renderer.
    pub(super) fn apply_settings(&mut self) {
        let shape = cursor_shape(&self.settings);
        let lines = usize::try_from(self.settings.scrollback).unwrap_or(usize::MAX);
        for console in std::iter::once(&mut self.console).chain(self.background.values_mut()) {
            let screen = console.terminal.screen_mut();
            screen.set_default_cursor_shape(shape);
            screen.set_scrollback(lines);
        }
        self.apply_colours();
        let (w, h) = self.area;
        if w > 0.0 && h > 0.0 {
            self.fit(w, h);
        }
        self.publish_settings();
        self.redraw();
    }

    pub(super) fn apply_colours(&mut self) {
        let scheme = presenter::scheme(self.settings.colours);
        let custom = scheme.is_some();
        let colours = scheme.unwrap_or_else(|| self.theme_colours.clone());
        if let Some(w) = self.ui() {
            let t = w.global::<PdTerminal<'_>>();
            t.set_custom_colours(custom);
            let [r, g, b] = colours.0.background;
            t.set_screen_background(slint::Color::from_rgb_u8(r, g, b));
            let [r, g, b] = colours.0.foreground;
            t.set_screen_foreground(slint::Color::from_rgb_u8(r, g, b));
        }
        self.renderer.set_colours(colours);
        self.renderer.invalidate();
    }

    fn publish_settings(&self) {
        let Some(w) = self.ui() else {
            return;
        };
        let t = w.global::<PdTerminal<'_>>();
        let s = &self.settings;
        t.set_font_px(i32::from(s.font_px));
        t.set_colours(
            TerminalColours::ALL
                .iter()
                .position(|c| *c == s.colours)
                .and_then(|i| i32::try_from(i).ok())
                .unwrap_or(0),
        );
        t.set_cursor(
            CursorStyle::ALL
                .iter()
                .position(|c| *c == s.cursor)
                .and_then(|i| i32::try_from(i).ok())
                .unwrap_or(0),
        );
        t.set_haptics(s.haptics);
        t.set_keep_awake(s.keep_awake);
        t.set_follow_output(s.follow_output);
        t.set_scrollback(
            SCROLLBACK_CHOICES
                .iter()
                .position(|n| *n == s.scrollback)
                .and_then(|i| i32::try_from(i).ok())
                .unwrap_or(2),
        );
    }

    /// One change from the Settings sheet.
    pub(super) fn setting(&mut self, name: &str, value: i32) {
        let s = &mut self.settings;
        match name {
            "font" => {
                if let Ok(px) = u8::try_from(value) {
                    s.font_px = px.clamp(
                        pd_app::terminal::FONT_RANGE.0,
                        pd_app::terminal::FONT_RANGE.1,
                    );
                }
            }
            "colours" => {
                if let Some(c) = idx(value).and_then(|i| TerminalColours::ALL.get(i)) {
                    s.colours = *c;
                }
            }
            "cursor" => {
                if let Some(c) = idx(value).and_then(|i| CursorStyle::ALL.get(i)) {
                    s.cursor = *c;
                }
            }
            "scrollback" => {
                if let Some(n) = idx(value).and_then(|i| SCROLLBACK_CHOICES.get(i)) {
                    s.scrollback = *n;
                }
            }
            "haptics" => s.haptics = value != 0,
            "keep-awake" => s.keep_awake = value != 0,
            "follow-output" => s.follow_output = value != 0,
            _ => return,
        }
        if let Some(app) = &self.app {
            app.save_terminal(TERMINAL_SETTINGS_KEY, self.settings.encode());
        }
        self.apply_settings();
        // Keep the screen awake (or not) at once.
        self.awake = !self.settings.keep_awake;
        self.tick();
    }

    pub(super) fn key_feedback(&self) {
        if self.settings.haptics
            && let Some(d) = &self.device_ui
        {
            d.haptic();
        }
    }

    /// Saved settings, history and scripts arrived.
    pub(super) fn loaded(&mut self, key: &str, bytes: Option<Vec<u8>>) {
        let Some(bytes) = bytes else {
            if key == TERMINAL_SETTINGS_KEY {
                self.publish_settings();
            }
            return;
        };
        match key {
            TERMINAL_SETTINGS_KEY => {
                self.settings = TerminalSettings::decode(&bytes);
                self.apply_settings();
            }
            HISTORY_KEY => {
                let mut saved = History::decode(&bytes);
                // Commands typed before it was read come after it.
                for e in self.history.entries() {
                    saved.add(&e.command, e.terminal, e.at);
                }
                self.history = saved;
            }
            SCRIPTS_KEY => {
                let mut saved = ScriptLibrary::decode(&bytes);
                for s in self.scripts.scripts() {
                    let _ = saved.add(&s.name, s.content.as_bytes(), s.added);
                }
                self.scripts = saved;
                self.publish_scripts();
            }
            _ => {}
        }
    }

    // ── Scripts ──

    pub(super) fn publish_scripts(&mut self) {
        let Some(w) = self.ui() else {
            return;
        };
        let now = self.clock.now();
        let mut list: Vec<_> = self.scripts.scripts().iter().collect();
        list.reverse();
        self.script_rows = list.iter().map(|s| s.name.clone()).collect();
        let rows: Vec<TerminalScriptRow> = list
            .iter()
            .map(|s| TerminalScriptRow {
                name: SharedString::from(s.name.as_str()),
                detail: SharedString::from(format!(
                    "{} · {}{}",
                    presenter::bytes_text(s.content.len() as u64),
                    presenter::age_text(now.millis_since(s.added)),
                    pd_app::terminal::interpreter(&s.name)
                        .map_or_else(String::new, |p| format!(" · {p}")),
                )),
            })
            .collect();
        let t = w.global::<PdTerminal<'_>>();
        t.set_scripts(ModelRc::new(VecModel::from(rows)));
        t.set_can_pick(self.device_ui.is_some() && self.picked_dir.is_some());
        t.set_can_fetch(
            self.app
                .as_ref()
                .is_some_and(pd_app::AppController::can_fetch),
        );
    }

    fn import_status(&self, text: &str, busy: bool) {
        if let Some(w) = self.ui() {
            let t = w.global::<PdTerminal<'_>>();
            t.set_import_status(SharedString::from(text));
            t.set_import_busy(busy);
        }
    }

    /// Keeps a script, then runs it when "Run after import" is on.
    pub(super) fn import(&mut self, name: &str, bytes: &[u8]) {
        match self.scripts.add(name, bytes, self.clock.now()) {
            Ok(name) => {
                if let Some(app) = &self.app {
                    app.save_terminal(SCRIPTS_KEY, self.scripts.encode());
                }
                tracing::info!(target: "pd::terminal", "script imported ({} bytes)", bytes.len());
                self.import_status(&format!("Imported {name}"), false);
                self.publish_scripts();
                let run = self
                    .ui()
                    .is_some_and(|w| w.global::<PdTerminal<'_>>().get_import_run());
                if run {
                    self.run_script(&name);
                    if let Some(w) = self.ui() {
                        w.global::<PdTerminal<'_>>().set_sheet(0);
                    }
                }
            }
            Err(e) => self.import_status(&format!("Not imported: {e}"), false),
        }
    }

    pub(super) fn import_paste(&mut self, name: &str) {
        let Some(w) = self.ui() else {
            return;
        };
        let text = w.invoke_paste_from_clipboard();
        w.invoke_clear_paste_buffer();
        let name = if name.trim().is_empty() {
            "pasted.sh"
        } else {
            name
        };
        self.import(name, text.as_bytes());
    }

    pub(super) fn import_path(&mut self, path: &str) {
        let path = path.trim();
        #[cfg(not(target_arch = "wasm32"))]
        match std::fs::metadata(path) {
            Ok(m) if m.len() > pd_app::terminal::MAX_SCRIPT_BYTES as u64 => self.import_status(
                &format!(
                    "Not imported: scripts up to {} KB can be imported",
                    pd_app::terminal::MAX_SCRIPT_BYTES / 1024
                ),
                false,
            ),
            Ok(_) => match std::fs::read(path) {
                Ok(bytes) => self.import(path, &bytes),
                Err(e) => self.import_status(&format!("Cannot read it: {e}"), false),
            },
            Err(e) => self.import_status(&format!("Cannot read it: {e}"), false),
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = path;
            self.import_status("Files cannot be read here: use Paste or GitHub", false);
        }
    }

    pub(super) fn import_fetch(&mut self, address: &str) {
        let Some(app) = self.app.clone() else {
            return;
        };
        self.import_status("Downloading…", true);
        app.fetch_script(address, |result| {
            let _ = slint::invoke_from_event_loop(move || {
                with_state(|s| match result {
                    Ok((name, bytes)) => s.import(&name, &bytes),
                    Err(e) => s.import_status(&format!("Not imported: {e}"), false),
                });
            });
        });
    }

    pub(super) fn import_pick(&mut self) {
        let (Some(device), Some(dir)) = (self.device_ui.clone(), self.picked_dir.clone()) else {
            return;
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.import_status(&format!("Cannot prepare the import: {e}"), false);
            return;
        }
        match device.pick_file(&dir.to_string_lossy()) {
            Ok(()) => self.import_status("Choose a file…", false),
            Err(e) => self.import_status(&format!("No file picker: {e}"), false),
        }
    }

    /// Imports what the file picker left.
    fn collect_picked(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(dir) = self.picked_dir.clone() else {
                return;
            };
            let Ok(entries) = std::fs::read_dir(&dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("part"))
                    || !path.is_file()
                {
                    continue;
                }
                let bytes = std::fs::read(&path);
                let _ = std::fs::remove_file(&path);
                match bytes {
                    Ok(b) => self.import(&name, &b),
                    Err(e) => self.import_status(&format!("Cannot read it: {e}"), false),
                }
            }
        }
    }

    pub(super) fn script_delete(&mut self, i: i32) {
        if let Some(name) = idx(i).and_then(|i| self.script_rows.get(i)).cloned() {
            self.scripts.remove(&name);
            if let Some(app) = &self.app {
                app.save_terminal(SCRIPTS_KEY, self.scripts.encode());
            }
            self.publish_scripts();
        }
    }

    pub(super) fn script_run_at(&mut self, i: i32) {
        if let Some(name) = idx(i).and_then(|i| self.script_rows.get(i)).cloned() {
            self.run_script(&name);
        }
    }

    /// Runs a script in a new tab of the front terminal's environment: it
    /// is copied to `~/scripts` first, and the tab shows its exit code.
    fn run_script(&mut self, name: &str) {
        let Some(script) = self.scripts.get(name).cloned() else {
            return;
        };
        let env = self
            .front
            .and_then(|id| self.session_envs.get(&id).cloned())
            .or_else(|| self.environment.clone());
        let Some(env) = env else {
            self.toast("No environment to run it in");
            return;
        };
        let executable = self
            .ui()
            .is_none_or(|w| w.global::<PdTerminal<'_>>().get_import_executable());
        let request = SpawnRequest {
            program: Some("sh".into()),
            args: vec!["-c".into(), install_command(&script.name, executable, true)],
            env: vec![("PD_SCRIPT".into(), script.content)],
            ..SpawnRequest::default()
        };
        tracing::info!(target: "pd::terminal", "running an imported script");
        self.open_tab_with(env, request, Some(format!("▶ {}", script.name)));
    }

    // ── Inspector ──

    fn publish_inspector(&mut self) {
        let Some(w) = self.ui() else {
            return;
        };
        let t = w.global::<PdTerminal<'_>>();
        let info = self.front.and_then(|id| self.sessions.get(id));
        let screen = self.console.terminal.screen();
        let stats = self.stats.clone();
        let mut facts = vec![
            ("Platform", pd_core::Platform::current().name().to_owned()),
            (
                "Environment",
                info.map_or_else(
                    || "–".to_owned(),
                    |i| format!("{} ({})", i.environment.name, i.environment.kind),
                ),
            ),
            ("Architecture", std::env::consts::ARCH.to_owned()),
            (
                "State",
                info.map_or_else(|| "–".to_owned(), |i| i.state.to_string()),
            ),
            (
                "PID",
                stats
                    .as_ref()
                    .map_or_else(|| "–".to_owned(), |s| s.pid.to_string()),
            ),
            (
                "Uptime",
                self.uptime_ms()
                    .map_or_else(|| "–".to_owned(), presenter::clock_text),
            ),
            ("Size", format!("{}×{}", screen.cols(), screen.lines())),
            ("Encoding", "UTF-8".to_owned()),
            ("Scrollback", format!("{} lines", screen.history_len())),
        ];
        if stats.is_none() {
            facts.push(("Processes", "not readable here".to_owned()));
        }
        let facts: Vec<TerminalFact> = facts
            .into_iter()
            .map(|(n, v)| TerminalFact {
                name: SharedString::from(n),
                value: SharedString::from(v),
            })
            .collect();
        t.set_facts(ModelRc::new(VecModel::from(facts)));
        let processes: Vec<TerminalProcessRow> = stats
            .as_ref()
            .map(|s| {
                s.processes
                    .iter()
                    .map(|p| TerminalProcessRow {
                        pid: i32::try_from(p.pid).unwrap_or(i32::MAX),
                        name: SharedString::from(p.name.as_str()),
                        detail: SharedString::from(format!(
                            "{} · {}",
                            match p.state {
                                'R' => "running",
                                'S' | 'D' | 'I' => "sleeping",
                                'T' | 't' => "stopped",
                                'Z' => "zombie",
                                _ => "other",
                            },
                            presenter::bytes_text(p.memory)
                        )),
                        leader: p.pid == s.pid,
                    })
                    .collect()
            })
            .unwrap_or_default();
        t.set_processes(ModelRc::new(VecModel::from(processes)));
        t.set_cwd(SharedString::from(
            stats
                .as_ref()
                .and_then(|s| s.cwd.clone())
                .unwrap_or_else(|| "–".to_owned()),
        ));
        let vars: Vec<TerminalFact> = stats
            .as_ref()
            .map(|s| {
                s.env
                    .iter()
                    .map(|(k, v)| TerminalFact {
                        name: SharedString::from(k.as_str()),
                        value: SharedString::from(if is_secret_name(k) {
                            "••••••".to_owned()
                        } else {
                            v.chars().take(400).collect::<String>()
                        }),
                    })
                    .collect()
            })
            .unwrap_or_default();
        t.set_env_vars(ModelRc::new(VecModel::from(vars)));
    }

    pub(super) fn kill_process(&mut self, pid: i32) {
        let Ok(pid) = u32::try_from(pid) else {
            return;
        };
        match self.console.signal_process(pid, ProcessSignal::Kill) {
            Ok(()) => self.toast(&format!("Process {pid} killed")),
            Err(e) => self.toast(&format!("Cannot kill {pid}: {e}")),
        }
        self.tick();
    }

    /// Fills a sheet as it opens.
    pub(super) fn sheet_opened(&mut self, sheet: i32) {
        match sheet {
            2 => {
                self.import_status("", false);
                self.publish_scripts();
            }
            3 => {
                self.tick();
                self.publish_inspector();
            }
            4 => self.publish_settings(),
            5 => self.publish_history(),
            _ => {}
        }
    }
}
