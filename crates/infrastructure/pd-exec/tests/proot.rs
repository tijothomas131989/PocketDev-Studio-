//! `ProotEnvironment` against a real proot and a real (tiny) root file
//! system: the host's own `sh`, `env` and a few tools, with their libraries.
//!
//! Needs `proot` on `PATH` (Linux). Without it these tests print why and
//! pass, unless `PD_REQUIRE_PROOT` is set, as it is in CI's Linux gate.
#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::option_option
)]

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

use pd_exec::{ProotConfig, ProotEnvironment, ProotError, ProotFeatures, ProotGuest};
use pd_ports::{
    CancellationToken, CommandSpec, ExecError, ExecutionEnvironment, PtyOutput, SpawnRequest,
};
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

fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// The system's proot, or `None` (and why) when these tests cannot run.
fn proot() -> Option<PathBuf> {
    let found = on_path("proot");
    if found.is_none() {
        assert!(
            std::env::var_os("PD_REQUIRE_PROOT").is_none(),
            "PD_REQUIRE_PROOT is set but proot is not on PATH"
        );
        eprintln!("proot is not installed: skipped");
    }
    found
}

/// Copies `program` and the libraries `ldd` lists into `root`.
fn copy_program(root: &Path, name: &str) {
    let program = on_path(name).unwrap_or_else(|| panic!("{name} is not on PATH"));
    let real = std::fs::canonicalize(&program).unwrap();
    std::fs::copy(&real, root.join("usr/bin").join(name)).unwrap();
    let ldd = std::process::Command::new("ldd")
        .arg(&real)
        .output()
        .unwrap();
    for line in String::from_utf8_lossy(&ldd.stdout).lines() {
        // "libc.so.6 => /lib/x86_64-linux-gnu/libc.so.6 (0x…)" or
        // "/lib64/ld-linux-x86-64.so.2 (0x…)"
        let path = line
            .split_whitespace()
            .find(|w| w.starts_with('/'))
            .map(Path::new);
        if let Some(lib) = path {
            let to = root.join(lib.strip_prefix("/").unwrap());
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(std::fs::canonicalize(lib).unwrap(), &to).unwrap();
        }
    }
}

struct Guest {
    root: PathBuf,
    env: ProotEnvironment,
}

impl Drop for Guest {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn config(proot: PathBuf, root: &Path) -> ProotConfig {
    ProotConfig {
        program: proot,
        loader: None,
        loader32: None,
        library_dir: None,
        tmp_dir: root.join("proot-tmp"),
        features: ProotFeatures::default(),
    }
    .detect_features()
    .unwrap()
}

/// A root file system with `sh`, `env`, `cat`, `tr`, `id` and `sleep`.
fn guest(name: &str) -> Option<Guest> {
    let proot = proot()?;
    let root = std::env::temp_dir().join(format!("pd-proot-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let rootfs = root.join("rootfs");
    for dir in ["usr/bin", "etc", "root", "tmp", "dev", "proc", "sys"] {
        std::fs::create_dir_all(rootfs.join(dir)).unwrap();
    }
    std::os::unix::fs::symlink("usr/bin", rootfs.join("bin")).unwrap();
    for program in ["sh", "env", "cat", "tr", "id", "sleep"] {
        copy_program(&rootfs, program);
    }
    std::fs::write(rootfs.join("etc/pd-guest"), "inside the guest\n").unwrap();
    let env = ProotEnvironment::new(
        config(proot, &root),
        ProotGuest {
            id: "test".into(),
            name: "Test guest".into(),
            rootfs,
            binds: ProotGuest::standard_binds(),
        },
    )
    .unwrap();
    Some(Guest { root, env })
}

fn sh(script: &str) -> CommandSpec {
    CommandSpec::new("sh", &["-c", script])
}

#[test]
fn commands_run_inside_the_guest_as_root_with_a_clean_environment() {
    let Some(g) = guest("inside") else { return };
    let d = g.env.describe();
    assert_eq!(
        (d.key.as_str(), d.kind, d.name.as_str()),
        ("proot:test", EnvironmentKind::Proot, "Test guest")
    );
    // CARGO_MANIFEST_DIR is set in this test's own environment.
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    let out = block_on(g.env.run(
        sh(
            "cat /etc/pd-guest; echo \"$HOME $USER $TERM\"; pwd; id -u; \
            echo \"${CARGO_MANIFEST_DIR:-not passed in}\"",
        ),
        CancellationToken::new(),
    ))
    .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "inside the guest\n/root root dumb\n/root\n0\nnot passed in\n",
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.code, Some(0));
}

#[test]
fn input_working_folder_variables_and_exit_codes_pass_through() {
    let Some(g) = guest("io") else { return };
    let mut spec = sh("tr a-z A-Z; pwd; echo \"$PD_X\"; exit 7");
    spec.stdin = Some(b"hello\n".to_vec());
    spec.cwd = Some("/tmp".into());
    spec.env = vec![("PD_X".into(), "set".into())];
    let out = block_on(g.env.run(spec, CancellationToken::new())).unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "HELLO\n/tmp\nset\n");
    assert_eq!(out.code, Some(7));
}

#[test]
fn a_missing_guest_program_fails_like_a_shell_would() {
    let Some(g) = guest("missing") else { return };
    let out = block_on(g.env.run(
        CommandSpec::new("pd-nothing", &[]),
        CancellationToken::new(),
    ))
    .unwrap();
    assert_eq!(out.code, Some(127));
    assert!(String::from_utf8_lossy(&out.stderr).contains("pd-nothing"));
}

#[test]
fn unsafe_requests_are_refused_before_anything_starts() {
    let Some(g) = guest("refuse") else { return };
    let mut spec = sh("true");
    spec.env = vec![("A=B".into(), "x".into())];
    let err = block_on(g.env.run(spec, CancellationToken::new())).unwrap_err();
    assert!(matches!(err, ExecError::Spawn(m) if m.contains("A=B")));
}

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
fn a_timeout_stops_every_guest_process() {
    let Some(g) = guest("tree") else { return };
    let mut spec = sh("sleep 30 & echo $! > /tmp/pid; wait");
    spec.timeout = Duration::from_millis(500);
    let err = block_on(g.env.run(spec, CancellationToken::new())).unwrap_err();
    assert_eq!(err, ExecError::TimedOut(Duration::from_millis(500)));
    // proot does not hide process IDs: the guest's is the host's.
    let pid = std::fs::read_to_string(g.env.guest().rootfs.join("tmp/pid")).unwrap();
    let pid = pid.trim();
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        assert!(Instant::now() < deadline, "sleep {pid} outlived proot");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[derive(Default)]
struct Collect(Mutex<(Vec<u8>, Option<Option<i32>>)>);

impl PtyOutput for Collect {
    fn output(&self, bytes: Vec<u8>) {
        self.0.lock().unwrap().0.extend(bytes);
    }
    fn exited(&self, code: Option<i32>) {
        self.0.lock().unwrap().1 = Some(code);
    }
}

#[test]
fn a_terminal_runs_the_guest_shell() {
    let Some(g) = guest("terminal") else { return };
    let out = Arc::new(Collect::default());
    let request = SpawnRequest {
        cols: 80,
        rows: 24,
        ..SpawnRequest::default()
    };
    let mut session = g.env.open_terminal(request, out.clone()).unwrap();
    session
        .write(b"echo \"[$((6*7))] $TERM $COLORTERM\"; cat /etc/pd-guest; exit 3\n")
        .unwrap();
    let t = Instant::now();
    while out.0.lock().unwrap().1.is_none() && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let (bytes, ended) = out.0.lock().unwrap().clone();
    let text = String::from_utf8_lossy(&bytes);
    assert_eq!(ended, Some(Some(3)), "{text}");
    assert!(text.contains("[42] xterm-256color truecolor"), "{text}");
    assert!(text.contains("inside the guest"), "{text}");
}

#[test]
fn only_root_file_systems_open() {
    let Some(proot) = proot() else { return };
    let root = std::env::temp_dir().join(format!("pd-proot-empty-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let err = ProotEnvironment::new(
        config(proot, &root),
        ProotGuest {
            id: "empty".into(),
            name: "Empty".into(),
            rootfs: root.clone(),
            binds: Vec::new(),
        },
    )
    .unwrap_err();
    assert!(matches!(err, ProotError::NotARootfs(_)), "{err}");
    let missing = ProotConfig {
        program: root.join("no-proot"),
        ..config(on_path("proot").unwrap(), &root)
    };
    assert!(matches!(
        missing.detect_features(),
        Err(ProotError::NoProot(_))
    ));
    std::fs::remove_dir_all(&root).unwrap();
}
