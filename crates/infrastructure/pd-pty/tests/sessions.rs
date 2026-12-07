//! Real sessions against `/bin/sh` (Unix only).
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use pd_ports::{PtyLauncher as _, PtyOutput, SpawnRequest};
use pd_pty::NativePty;

#[derive(Default)]
#[allow(clippy::option_option)] // exited, with a code that may be unknown
struct Collect {
    state: Mutex<(Vec<u8>, Option<Option<i32>>)>,
    changed: Condvar,
}

impl PtyOutput for Collect {
    fn output(&self, bytes: Vec<u8>) {
        self.state.lock().unwrap().0.extend(bytes);
        self.changed.notify_all();
    }
    fn exited(&self, code: Option<i32>) {
        self.state.lock().unwrap().1 = Some(code);
        self.changed.notify_all();
    }
}

impl Collect {
    /// Waits until the output contains `needle`.
    fn wait_for(&self, needle: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut s = self.state.lock().unwrap();
        loop {
            let text = String::from_utf8_lossy(&s.0).into_owned();
            if text.contains(needle) {
                return text;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(
                !left.is_zero(),
                "timed out waiting for {needle:?}; got {text:?}"
            );
            s = self.changed.wait_timeout(s, left).unwrap().0;
        }
    }

    fn wait_exit(&self) -> Option<i32> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut s = self.state.lock().unwrap();
        loop {
            if let Some(code) = s.1 {
                return code;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "the program did not end");
            s = self.changed.wait_timeout(s, left).unwrap().0;
        }
    }
}

fn sh(args: &[&str]) -> SpawnRequest {
    SpawnRequest {
        program: Some("/bin/sh".into()),
        args: args.iter().map(|s| (*s).to_owned()).collect(),
        cols: 80,
        rows: 24,
        ..SpawnRequest::default()
    }
}

#[test]
fn a_shell_evaluates_input() {
    let out = Arc::new(Collect::default());
    let mut s = NativePty::default().spawn(sh(&[]), out.clone()).unwrap();
    s.write(b"echo pd-$((6*7))\n").unwrap();
    out.wait_for("pd-42");
    s.write(b"exit 0\n").unwrap();
    assert_eq!(out.wait_exit(), Some(0));
}

#[test]
fn programs_see_the_terminal_type_and_size() {
    let out = Arc::new(Collect::default());
    let mut s = NativePty::default()
        .spawn(
            sh(&[
                "-c",
                "echo term=$TERM color=$COLORTERM; sleep 0.3; stty size",
            ]),
            out.clone(),
        )
        .unwrap();
    s.resize(100, 30).unwrap();
    let text = out.wait_for("30 100");
    assert!(
        text.contains("term=xterm-256color color=truecolor"),
        "{text}"
    );
    assert_eq!(out.wait_exit(), Some(0));
}

#[test]
fn exit_codes_are_reported() {
    let out = Arc::new(Collect::default());
    let _s = NativePty::default()
        .spawn(sh(&["-c", "exit 3"]), out.clone())
        .unwrap();
    assert_eq!(out.wait_exit(), Some(3));
}

#[test]
fn dropping_the_session_ends_the_program() {
    let out = Arc::new(Collect::default());
    let s = NativePty::default()
        .spawn(sh(&["-c", "echo ready; sleep 30"]), out.clone())
        .unwrap();
    out.wait_for("ready");
    let started = Instant::now();
    drop(s);
    assert_eq!(out.wait_exit(), None, "killed by a signal");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_missing_program_is_an_error() {
    let out = Arc::new(Collect::default());
    let req = SpawnRequest {
        program: Some("/nonexistent/pd-no-such-program".into()),
        ..sh(&[])
    };
    match NativePty::default().spawn(req, out.clone()) {
        Err(e) => assert!(e.to_string().contains("could not be started"), "{e}"),
        // Some platforms report it as an immediate exit instead.
        Ok(_s) => assert_ne!(out.wait_exit(), Some(0)),
    }
}

#[test]
fn the_default_shell_is_a_real_program() {
    let shell = NativePty::default().default_shell();
    assert!(std::path::Path::new(&shell).exists(), "{shell}");
    let custom = NativePty {
        shell: Some("/bin/sh".into()),
        home: None,
    };
    assert_eq!(custom.default_shell(), "/bin/sh");
}

/// U4: Pause and Resume reach the program the shell runs (the whole group),
/// the Inspector sees its processes, and Stop (SIGINT, then SIGTERM) ends
/// it.
#[cfg(target_os = "linux")]
#[test]
fn a_session_pauses_resumes_reports_its_processes_and_stops() {
    use pd_ports::ProcessSignal;
    let out = Arc::new(Collect::default());
    let mut session = NativePty::default()
        .spawn(
            SpawnRequest {
                program: Some("/bin/sh".into()),
                args: vec!["-c".into(), "echo ready; sleep 30; echo after".into()],
                cols: 80,
                rows: 24,
                ..SpawnRequest::default()
            },
            out.clone(),
        )
        .expect("starts");
    out.wait_for("ready");
    let pid = session.pid().expect("a process ID");
    std::thread::sleep(Duration::from_millis(200));
    let stats = session.stats().expect("readable /proc");
    assert_eq!(stats.pid, pid);
    assert!(
        stats.processes.iter().any(|p| p.name == "sleep"),
        "{stats:?}"
    );
    assert!(stats.memory > 0);

    session.signal(ProcessSignal::Pause).expect("pause");
    std::thread::sleep(Duration::from_millis(200));
    let stats = session.stats().expect("readable");
    assert!(
        stats.processes.iter().all(|p| p.state == 'T'),
        "all stopped: {stats:?}"
    );
    session.signal(ProcessSignal::Resume).expect("resume");
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        session
            .stats()
            .expect("readable")
            .processes
            .iter()
            .all(|p| p.state != 'T')
    );

    // A process outside the session is refused.
    assert!(
        session
            .signal_process(std::process::id(), ProcessSignal::Kill)
            .is_err()
    );
    session.signal(ProcessSignal::Terminate).expect("stop");
    out.wait_exit();
}
