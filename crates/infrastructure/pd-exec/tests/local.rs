//! The local environment against real programs (Unix shell utilities).
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

use pd_exec::LocalEnvironment;
use pd_ports::{
    CancellationToken, CommandSpec, ExecError, ExecutionEnvironment, PtyOutput, SpawnRequest,
};
use pd_pty::NativePty;
use pd_session::EnvironmentKind;

struct Unpark(std::thread::Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(fut: F) -> F::Output {
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(fut);
    loop {
        if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::park_timeout(Duration::from_millis(50));
    }
}

fn env() -> LocalEnvironment {
    LocalEnvironment::new(NativePty {
        shell: Some("/bin/sh".into()),
        home: None,
    })
}

fn sh(script: &str) -> CommandSpec {
    CommandSpec::new("/bin/sh", &["-c", script])
}

#[test]
fn describes_itself() {
    let d = env().describe();
    assert_eq!(
        (d.key.as_str(), d.kind, d.name.as_str()),
        ("local", EnvironmentKind::Local, "sh")
    );
    let c = env().capabilities();
    assert!(c.terminals && c.commands);
}

#[test]
fn captures_output_and_the_exit_code() {
    let out = block_on(env().run(
        sh("echo out; echo err >&2; exit 3"),
        CancellationToken::new(),
    ))
    .unwrap();
    assert_eq!(out.code, Some(3));
    assert!(!out.success());
    assert_eq!(out.stdout, b"out\n");
    assert_eq!(out.stderr, b"err\n");
    assert!(!out.truncated);
}

#[test]
fn feeds_standard_input_and_sets_cwd_and_env() {
    let mut spec = CommandSpec::new("/bin/sh", &["-c", "tr a-z A-Z; pwd; echo \"$PD_X\""]);
    spec.stdin = Some(b"hello\n".to_vec());
    spec.cwd = Some("/".into());
    spec.env = vec![("PD_X".into(), "set".into())];
    let out = block_on(env().run(spec, CancellationToken::new())).unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "HELLO\n/\nset\n");
}

#[test]
fn output_is_bounded() {
    let mut spec = sh("head -c 300000 /dev/zero");
    spec.max_output = 1000;
    let out = block_on(env().run(spec, CancellationToken::new())).unwrap();
    assert_eq!(out.stdout.len(), 1000);
    assert!(out.truncated);
    assert!(out.success(), "the command still ran to its end");
}

#[test]
fn a_command_that_runs_too_long_is_stopped() {
    let mut spec = sh("sleep 30");
    spec.timeout = Duration::from_millis(200);
    let t = Instant::now();
    let err = block_on(env().run(spec, CancellationToken::new())).unwrap_err();
    assert_eq!(err, ExecError::TimedOut(Duration::from_millis(200)));
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
}

/// Alive: listed by `ps`, and not a zombie waiting to be reaped.
fn alive(pid: &str) -> bool {
    let out = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .unwrap();
    let stat = String::from_utf8_lossy(&out.stdout);
    let stat = stat.trim();
    !stat.is_empty() && !stat.starts_with('Z')
}

#[test]
fn stopping_a_command_stops_the_processes_it_started() {
    let file = std::env::temp_dir().join(format!("pd-exec-tree-{}", std::process::id()));
    let _ = std::fs::remove_file(&file);
    // A shell waiting on a child, as `sh -c make` waits on make.
    let mut spec = sh(&format!("sleep 30 & echo $! > '{}'; wait", file.display()));
    spec.timeout = Duration::from_millis(300);
    let err = block_on(env().run(spec, CancellationToken::new())).unwrap_err();
    assert_eq!(err, ExecError::TimedOut(Duration::from_millis(300)));
    let pid = std::fs::read_to_string(&file).unwrap();
    let pid = pid.trim();
    let _ = std::fs::remove_file(&file);
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        assert!(
            Instant::now() < deadline,
            "sleep {pid} outlived its command"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn cancelling_stops_the_command() {
    let cancel = CancellationToken::new();
    let fut = env().run(sh("sleep 30"), cancel.clone());
    let t = Instant::now();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        cancel.cancel();
    });
    assert_eq!(block_on(fut).unwrap_err(), ExecError::Cancelled);
    assert!(t.elapsed() < Duration::from_secs(5));
    // Already cancelled: nothing starts.
    let gone = CancellationToken::new();
    gone.cancel();
    assert_eq!(
        block_on(env().run(sh("true"), gone)).unwrap_err(),
        ExecError::Cancelled
    );
}

#[test]
fn a_missing_program_is_a_spawn_error() {
    let err = block_on(env().run(
        CommandSpec::new("/nonexistent/pd-nothing", &[]),
        CancellationToken::new(),
    ))
    .unwrap_err();
    assert!(matches!(err, ExecError::Spawn(m) if m.contains("pd-nothing")));
}

#[test]
fn a_background_process_holding_the_output_does_not_hang_the_result() {
    // The shell exits at once; `sleep` inherits stdout and keeps it open.
    let t = Instant::now();
    let out =
        block_on(env().run(sh("echo first; sleep 5 & exit 0"), CancellationToken::new())).unwrap();
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    assert_eq!(out.code, Some(0));
    assert_eq!(out.stdout, b"first\n");
    assert!(out.truncated, "the output may be incomplete, and says so");
}

#[derive(Default)]
struct Collect(Mutex<(Vec<u8>, bool)>);

impl PtyOutput for Collect {
    fn output(&self, bytes: Vec<u8>) {
        self.0.lock().unwrap().0.extend(bytes);
    }
    fn exited(&self, _: Option<i32>) {
        self.0.lock().unwrap().1 = true;
    }
}

#[test]
fn terminals_open_through_the_pty() {
    let out = Arc::new(Collect::default());
    let request = SpawnRequest {
        program: Some("/bin/sh".into()),
        args: vec!["-c".into(), "echo pd-term-ok".into()],
        cols: 80,
        rows: 24,
        ..SpawnRequest::default()
    };
    let _session = env().open_terminal(request, out.clone()).unwrap();
    let t = Instant::now();
    while !out.0.lock().unwrap().1 && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let (bytes, ended) = out.0.lock().unwrap().clone();
    assert!(ended);
    assert!(String::from_utf8_lossy(&bytes).contains("pd-term-ok"));
}
