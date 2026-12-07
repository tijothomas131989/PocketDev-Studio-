//! One command, run to completion on the calling (worker) thread.

use std::io::{Read, Write as _};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pd_platform_process::ProcessTree;
use pd_ports::{CancellationToken, CommandOutput, CommandSpec, ExecError};

/// How long to wait for output after the command exited (a process it
/// started may still hold the pipes open).
const DRAIN_GRACE: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Capture {
    bytes: Vec<u8>,
    truncated: bool,
}

type Shared = Arc<Mutex<Capture>>;

fn lock(c: &Shared) -> std::sync::MutexGuard<'_, Capture> {
    c.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Reads a stream to its end, keeping at most `max` bytes.
fn reader(mut from: impl Read + Send + 'static, max: usize) -> (Shared, JoinHandle<()>) {
    let shared: Shared = Arc::default();
    let into = Arc::clone(&shared);
    let handle = std::thread::spawn(move || {
        let mut buf = [0u8; 16 * 1024];
        loop {
            match from.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut c = lock(&into);
                    let room = max.saturating_sub(c.bytes.len());
                    if n > room {
                        c.truncated = true;
                    }
                    c.bytes.extend_from_slice(&buf[..n.min(room)]);
                }
            }
        }
    });
    (shared, handle)
}

fn take(c: &Shared) -> (Vec<u8>, bool) {
    let mut c = lock(c);
    (std::mem::take(&mut c.bytes), c.truncated)
}

/// Stops the command and every process it started, then reaps it. The
/// tree is killed before the command is reaped, while its group ID is
/// still reserved.
fn stop(child: &mut Child, tree: &ProcessTree) {
    if let Err(e) = tree.kill() {
        tracing::warn!(target: "pd::exec", "stopping the command's processes: {e}");
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn command(spec: &CommandSpec, home: Option<&str>) -> Command {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .envs(spec.env.iter().map(|(k, v)| (k, v)))
        .stdin(if spec.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = spec.cwd.as_deref().or(home) {
        cmd.current_dir(dir);
    }
    if let Some(h) = home
        && std::env::var_os("HOME").is_none()
        && !spec.env.iter().any(|(k, _)| k == "HOME")
    {
        cmd.env("HOME", h);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    pd_platform_process::prepare(&mut cmd);
    cmd
}

/// Runs `spec`; returns when it ends, times out or is cancelled.
pub fn run_blocking(
    spec: CommandSpec,
    cancel: &CancellationToken,
    home: Option<&str>,
) -> Result<CommandOutput, ExecError> {
    if cancel.is_cancelled() {
        return Err(ExecError::Cancelled);
    }
    let started = Instant::now();
    let mut child = command(&spec, home)
        .spawn()
        .map_err(|e| ExecError::Spawn(format!("{}: {e}", spec.program)))?;
    let (tree, warning) = ProcessTree::adopt(&child);
    if let Some(w) = warning {
        tracing::warn!(target: "pd::exec", "{}: {w}", spec.program);
    }
    if let (Some(input), Some(mut stdin)) = (spec.stdin, child.stdin.take()) {
        // Its own thread: a command that does not read its input must not
        // stop us from reading its output.
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
    }
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else {
        stop(&mut child, &tree);
        return Err(ExecError::Environment("no output pipes".into()));
    };
    let (stdout, out_reader) = reader(out, spec.max_output);
    let (stderr, err_reader) = reader(err, spec.max_output);

    let mut pause = Duration::from_millis(1);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => {
                stop(&mut child, &tree);
                return Err(ExecError::Environment(format!(
                    "waiting for the command: {e}"
                )));
            }
        }
        if cancel.is_cancelled() {
            stop(&mut child, &tree);
            return Err(ExecError::Cancelled);
        }
        if started.elapsed() >= spec.timeout {
            stop(&mut child, &tree);
            return Err(ExecError::TimedOut(spec.timeout));
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(20));
    };

    // The output pipes close when the last process holding them exits.
    let deadline = Instant::now() + DRAIN_GRACE;
    while !(out_reader.is_finished() && err_reader.is_finished()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    let complete = out_reader.is_finished() && err_reader.is_finished();
    let (stdout, out_cut) = take(&stdout);
    let (stderr, err_cut) = take(&stderr);
    if !complete {
        tracing::warn!(
            target: "pd::exec",
            "{} exited but a process it started still holds its output; returning what arrived",
            spec.program
        );
    }
    Ok(CommandOutput {
        code: status.code(),
        stdout,
        stderr,
        truncated: out_cut || err_cut || !complete,
        elapsed: started.elapsed(),
    })
}
