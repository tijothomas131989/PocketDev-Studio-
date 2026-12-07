//! The Terminal screen (U4) and its sheets (U5) end to end, headless: a
//! fake environment whose sessions take signals and report processes.
//! Buttons are tapped through the window; what the sessions receive and
//! what the screen shows are checked.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use pd_app::AppCommand;
use pd_core::Route;
use pd_ports::{
    CancellationToken, Capabilities, CommandOutput, CommandSpec, ExecError, ExecutionEnvironment,
    ProcessEntry, ProcessSignal, ProcessStats, PtyError, PtyOutput, PtySession, SpawnRequest,
    storage::BoxFuture,
};
use pd_session::{EnvironmentKind, EnvironmentRef};
use pd_ui_slint::ui::{AppWindow, PdTerminal};
use pd_ui_slint::{attach_terminal, launch};
use slint::{ComponentHandle as _, Model as _};
use support::Screen;

#[derive(Default)]
struct Shell {
    written: Mutex<Vec<u8>>,
    requests: Mutex<Vec<SpawnRequest>>,
    outputs: Mutex<Vec<Arc<dyn PtyOutput>>>,
    signals: Mutex<Vec<ProcessSignal>>,
    killed: Mutex<Vec<u32>>,
}

struct Session(Arc<Shell>, usize);

impl PtySession for Session {
    fn write(&mut self, bytes: &[u8]) -> Result<(), PtyError> {
        self.0.written.lock().unwrap().extend_from_slice(bytes);
        Ok(())
    }
    fn resize(&mut self, _: u16, _: u16) -> Result<(), PtyError> {
        Ok(())
    }
    fn kill(&mut self) {}
    fn signal(&mut self, signal: ProcessSignal) -> Result<(), PtyError> {
        self.0.signals.lock().unwrap().push(signal);
        if signal == ProcessSignal::Kill {
            // As a real shell would: killed, its output closes.
            let out = self.0.outputs.lock().unwrap()[self.1].clone();
            out.exited(None);
        }
        Ok(())
    }
    fn signal_process(&mut self, pid: u32, signal: ProcessSignal) -> Result<(), PtyError> {
        assert_eq!(signal, ProcessSignal::Kill);
        self.0.killed.lock().unwrap().push(pid);
        Ok(())
    }
    fn pid(&self) -> Option<u32> {
        Some(4242)
    }
    fn stats(&self) -> Option<ProcessStats> {
        Some(ProcessStats {
            pid: 4242,
            cpu_ms: 10,
            memory: 3 << 20,
            memory_total: Some(1 << 30),
            processes: vec![
                ProcessEntry {
                    pid: 4242,
                    name: "sh".into(),
                    memory: 1 << 20,
                    state: 'S',
                },
                ProcessEntry {
                    pid: 4243,
                    name: "sleep".into(),
                    memory: 2 << 20,
                    state: 'S',
                },
            ],
            cwd: Some("/home/me".into()),
            env: vec![
                ("GITHUB_TOKEN".into(), "ghp_secret".into()),
                ("HOME".into(), "/home/me".into()),
            ],
        })
    }
}

struct Env(Arc<Shell>);

impl ExecutionEnvironment for Env {
    fn describe(&self) -> EnvironmentRef {
        EnvironmentRef {
            key: "fake".into(),
            kind: EnvironmentKind::Local,
            name: "fake".into(),
        }
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            terminals: true,
            commands: false,
        }
    }
    fn open_terminal(
        &self,
        request: SpawnRequest,
        output: Arc<dyn PtyOutput>,
    ) -> Result<Box<dyn PtySession>, PtyError> {
        self.0.requests.lock().unwrap().push(request);
        let mut outputs = self.0.outputs.lock().unwrap();
        outputs.push(output);
        Ok(Box::new(Session(self.0.clone(), outputs.len() - 1)))
    }
    fn run(
        &self,
        _: CommandSpec,
        _: CancellationToken,
    ) -> BoxFuture<'static, Result<CommandOutput, ExecError>> {
        Box::pin(std::future::ready(Err(ExecError::Unsupported(
            "fake".into(),
        ))))
    }
}

fn take(shell: &Shell) -> String {
    String::from_utf8_lossy(&std::mem::take(&mut *shell.written.lock().unwrap())).into_owned()
}

fn feed(shell: &Shell, screen: &Screen, bytes: &[u8]) {
    let out = shell
        .outputs
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("a session");
    out.output(bytes.to_vec());
    screen.pump();
}

fn signals(shell: &Shell) -> Vec<ProcessSignal> {
    std::mem::take(&mut *shell.signals.lock().unwrap())
}

/// (title, state, detail) of each tab.
fn tabs(app: &AppWindow) -> Vec<(String, i32, String)> {
    app.get_terminal_tabs()
        .iter()
        .map(|t| (t.title.to_string(), t.state, t.shell.to_string()))
        .collect()
}

fn wait(screen: &Screen, ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
    screen.pump();
}

#[test]
#[allow(clippy::too_many_lines)] // one scenario, step by step
fn terminal_screen() -> Result<(), Box<dyn std::error::Error>> {
    let screen = Screen::install()?;
    let (app, controller) = launch(support::controller)?;
    controller.dispatch(AppCommand::Navigate(Route::Terminal));
    // Wide enough for the whole toolbar (it scrolls on a phone).
    screen.render(1000, 900);
    let shell = Arc::new(Shell::default());
    attach_terminal(Arc::new(Env(shell.clone())));
    screen.pump();
    let t = app.global::<PdTerminal<'_>>();

    // The header: running, its shell, this machine's architecture, size.
    assert_eq!(t.get_run_state(), 1);
    assert!(
        t.get_run_label().starts_with("Running"),
        "{}",
        t.get_run_label()
    );
    assert!(
        t.get_info()
            .starts_with(&format!("fake · {} · ", std::env::consts::ARCH)),
        "{}",
        t.get_info()
    );
    assert!(t.get_can_control());
    // The inspector strip, after a tick.
    wait(&screen, 1100);
    assert_eq!(t.get_pid(), "4242");
    assert_eq!(t.get_memory(), "3.0 MB");

    // The command line: typed with Enter, and kept in the history unless
    // it looks secret.
    t.set_command_text("echo hi".into());
    t.invoke_command("echo hi".into());
    t.invoke_command("export API_KEY=abc".into());
    assert_eq!(take(&shell), "echo hi\rexport API_KEY=abc\r");
    support::tap(&app, "History")?;
    let history: Vec<String> = t
        .get_history()
        .iter()
        .map(|h| h.command.to_string())
        .collect();
    assert_eq!(history, ["echo hi"]);
    t.invoke_history_run(0);
    assert_eq!(take(&shell), "echo hi\r");
    t.set_sheet(0);

    // Pause and Resume: the session's programs are signalled; the tab and
    // the header follow.
    support::tap(&app, "Pause")?;
    assert_eq!(signals(&shell), [ProcessSignal::Pause]);
    assert_eq!(t.get_run_state(), 2);
    assert_eq!(tabs(&app)[0].1, 2);
    support::tap(&app, "Resume")?;
    assert_eq!(signals(&shell), [ProcessSignal::Resume]);
    assert_eq!(t.get_run_state(), 1);

    // Search, Copy all and Clear.
    feed(&shell, &screen, b"alpha\r\nbeta\r\nALPHA\r\n");
    t.set_searching(true);
    t.set_search_text("alpha".into());
    t.invoke_search("alpha".into());
    assert_eq!(t.get_search_summary(), "2 of 2");
    t.invoke_search_step(-1);
    assert_eq!(t.get_search_summary(), "1 of 2");
    t.invoke_search_step(-1);
    assert_eq!(t.get_search_summary(), "2 of 2");
    t.invoke_search_closed();
    support::tap(&app, "Copy all")?;
    assert!(
        t.get_toast().starts_with("Output copied · "),
        "{}",
        t.get_toast()
    );
    support::tap(&app, "Clear")?;
    assert!(!app.get_terminal_text().contains("beta"));
    assert_eq!(take(&shell), "\x0c", "the shell redraws its prompt");

    // The Inspector: facts, processes with Kill, secrets masked.
    support::tap(&app, "Inspect")?;
    assert_eq!(t.get_sheet(), 3);
    let facts: Vec<(String, String)> = t
        .get_facts()
        .iter()
        .map(|f| (f.name.to_string(), f.value.to_string()))
        .collect();
    assert!(facts.contains(&("PID".into(), "4242".into())), "{facts:?}");
    assert!(facts.contains(&("Encoding".into(), "UTF-8".into())));
    assert_eq!(t.get_processes().row_count(), 2);
    let token = t
        .get_env_vars()
        .iter()
        .find(|v| v.name == "GITHUB_TOKEN")
        .expect("listed");
    assert_eq!(token.value, "••••••");
    assert_eq!(t.get_cwd(), "/home/me");
    support::tap(&app, "Kill sleep 4243")?;
    assert_eq!(*shell.killed.lock().unwrap(), [4243]);
    t.set_sheet(0);
    screen.pump();

    // Stop: interrupt, then terminate, then kill; the tab stays, stopped.
    support::tap(&app, "Stop")?;
    assert_eq!(signals(&shell), [ProcessSignal::Interrupt]);
    assert_eq!(t.get_run_state(), 6);
    wait(&screen, 1300);
    assert_eq!(signals(&shell), [ProcessSignal::Terminate]);
    wait(&screen, 1600);
    assert_eq!(signals(&shell), [ProcessSignal::Kill]);
    screen.pump();
    assert_eq!(t.get_run_state(), 3);
    assert_eq!(tabs(&app)[0].1, 3);
    assert_eq!(tabs(&app)[0].2, "stopped");
    // Start runs a new shell in the same tab.
    support::tap(&app, "Start")?;
    assert_eq!(shell.requests.lock().unwrap().len(), 2);
    assert_eq!(t.get_run_state(), 1);

    // Rename (what a long press opens), then close: a running tab asks.
    t.invoke_renamed(0, "Build".into());
    assert_eq!(tabs(&app)[0].0, "Build");
    support::tap(&app, "Close Build")?;
    assert_eq!(t.get_dialog(), 1, "asks before closing a running tab");
    assert_eq!(tabs(&app).len(), 1);
    support::tap(&app, "Cancel")?;
    assert_eq!(t.get_dialog(), 0);

    // New terminal: the device's tile, a name and a folder under home.
    support::tap(&app, "New terminal")?;
    assert_eq!(t.get_sheet(), 1);
    assert_eq!(t.get_env_tiles().row_count(), 1);
    t.set_new_name("Logs".into());
    t.set_new_folder("~/proj".into());
    support::tap(&app, "Create terminal")?;
    assert_eq!(t.get_sheet(), 0);
    assert_eq!(tabs(&app).len(), 2);
    assert_eq!(tabs(&app)[1].0, "Logs");
    assert_eq!(take(&shell), "cd \"$HOME\"/'proj'\r");

    // Import a script from a file, then run it: a new tab runs `sh -c` with
    // the script in PD_SCRIPT, and shows its exit code.
    let dir = std::env::temp_dir().join(format!("pd-terminal-screen-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("run-tests.sh");
    std::fs::write(&file, "echo ok\r\n")?;
    support::tap(&app, "Import")?;
    assert_eq!(t.get_sheet(), 2);
    t.invoke_import_path_read(file.to_string_lossy().as_ref().into());
    assert_eq!(t.get_import_status(), "Imported run-tests.sh");
    assert_eq!(t.get_scripts().row_count(), 1);
    support::tap(&app, "Run run-tests.sh")?;
    let request = shell
        .requests
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("spawned");
    assert_eq!(request.program.as_deref(), Some("sh"));
    assert!(
        request.args[1].contains("run-tests.sh"),
        "{:?}",
        request.args
    );
    assert_eq!(
        request.env,
        [("PD_SCRIPT".to_owned(), "echo ok\n".to_owned())]
    );
    assert_eq!(tabs(&app)[2].0, "▶ run-tests.sh");
    let out = shell
        .outputs
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("a session");
    out.exited(Some(3));
    screen.pump();
    assert_eq!(tabs(&app)[2].2, "exit 3");
    std::fs::remove_dir_all(&dir).ok();

    // Settings: font size, a colour scheme, the cursor.
    // ("Settings" is also a navigation item.)
    t.set_sheet(4);
    t.invoke_sheet_opened(4);
    support::tap(&app, "Larger text")?;
    assert_eq!(t.get_font_px(), 15);
    t.invoke_setting("colours".into(), 2);
    assert!(t.get_custom_colours());
    assert_eq!(t.get_colours(), 2);
    t.invoke_setting("colours".into(), 0);
    assert!(!t.get_custom_colours());
    t.invoke_setting("cursor".into(), 1);
    assert_eq!(t.get_cursor(), 1);
    t.set_sheet(0);

    app.hide()?;
    Ok(())
}
