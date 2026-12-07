//! Stage 4.3 and 5 end-to-end check (feature `spikes`: CI builds only).
//!
//! When `files/proot-check.request` exists, installs the catalogue entry it
//! names (Ubuntu, for this device's architecture) with the app's installer,
//! opens it with the app's proot launcher (the proot built from pinned
//! sources, in `nativeLibraryDir`), and runs commands in it, `apt` from the
//! network included. Each check logs one line (`proot check: <name>:
//! PASS|FAIL …`) for `platforms/android/proot-check.sh`.
//!
//! The request file holds one line: the catalogue id (`ubuntu-24-04`).

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

use pd_install::{Arch, EnvRecord, InstallRequest};
use pd_ports::{CancellationToken, CommandSpec, ExecError, ExecutionEnvironment, GuestLauncher};

const REQUEST: &str = "proot-check.request";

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

fn request(line: &str) -> Result<InstallRequest, String> {
    let arch = Arch::this_device().ok_or("no root file systems for this architecture")?;
    pd_install::catalogue(arch)
        .into_iter()
        .find(|r| r.id.as_str() == line)
        .ok_or_else(|| format!("{line:?} is not in the catalogue"))
}

fn log(name: &str, pass: bool, detail: &str) {
    let verdict = if pass { "PASS" } else { "FAIL" };
    tracing::info!(target: "pd::proot", "proot check: {name}: {verdict} {detail}");
}

/// Runs `script` with `sh -c`; returns (exit code, trimmed stdout, stderr).
fn sh(
    env: &dyn ExecutionEnvironment,
    script: &str,
) -> Result<(Option<i32>, String, String), ExecError> {
    // Long enough for `apt-get update` and an install over the network.
    let mut spec = CommandSpec::new("sh", &["-c", script]);
    spec.timeout = Duration::from_mins(5);
    let out = block_on(env.run(spec, CancellationToken::new()))?;
    Ok((
        out.code,
        String::from_utf8_lossy(&out.stdout).trim().to_owned(),
        String::from_utf8_lossy(&out.stderr).trim().to_owned(),
    ))
}

/// Checks that `script` prints exactly `want`.
fn expect(env: &dyn ExecutionEnvironment, name: &str, script: &str, want: &str) -> bool {
    match sh(env, script) {
        Ok((Some(0), out, _)) if out == want => {
            log(name, true, &out);
            true
        }
        Ok((code, out, err)) => {
            // The end of the output: where apt and dpkg say what went wrong.
            let tail = |t: &str| {
                t.chars()
                    .rev()
                    .take(600)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<String>()
            };
            log(
                name,
                false,
                &format!("code {code:?}, out {:?}, err {:?}", tail(&out), tail(&err)),
            );
            false
        }
        Err(e) => {
            log(name, false, &e.to_string());
            false
        }
    }
}

/// Runs the check if it was asked for (on this, a worker, thread).
pub fn run_if_requested(data_dir: &Path, launcher: Option<Arc<dyn GuestLauncher>>) {
    let Ok(line) = std::fs::read_to_string(data_dir.join(REQUEST)) else {
        return;
    };
    let (passed, total) = match check(data_dir, &line, launcher) {
        Ok(counts) => counts,
        Err(e) => {
            log("setup", false, &e);
            (0, 1)
        }
    };
    tracing::info!(target: "pd::proot", "proot check: done ({passed}/{total} passed)");
}

fn check(
    data_dir: &Path,
    line: &str,
    launcher: Option<Arc<dyn GuestLauncher>>,
) -> Result<(usize, usize), String> {
    let launcher = launcher.ok_or("no proot launcher: the APK has no proot")?;
    let request = request(line.trim())?;
    let engine = pd_installer::LocalInstaller::new(data_dir.join("environments"));
    let started = Instant::now();
    let installed = engine
        .install_blocking(&request, Arc::new(|_| {}), &CancellationToken::new())
        .map_err(|e| format!("install: {e}"))?;
    log(
        "install",
        true,
        &format!(
            "{} entries, {} bytes, {} skipped, in {:?}",
            installed.entries,
            installed.unpacked_bytes,
            installed.skipped,
            started.elapsed()
        ),
    );
    let record = EnvRecord {
        id: request.id.clone(),
        name: request.name.clone(),
        version: request.version.clone(),
        path: installed.path.clone(),
        url: request.artifact.url.clone(),
        sha256: request.artifact.sha256,
        download_bytes: installed.download_bytes,
        unpacked_bytes: installed.unpacked_bytes,
        installed_at: pd_core::Timestamp::from_unix_millis(0),
        tools_at: None,
    };
    let env = launcher.open(&record)?;
    let env = env.as_ref();
    let rootfs = PathBuf::from(&installed.path);

    let mut results = Vec::new();
    results.push(expect(
        env,
        "distribution",
        "grep -c '^ID=ubuntu$' /etc/os-release",
        "1",
    ));
    results.push(expect(env, "fake root", "id -u", "0"));
    // Android sets ANDROID_DATA for the app; the guest must not see it.
    results.push(expect(
        env,
        "clean environment",
        "echo \"${ANDROID_DATA:-clean} $HOME\"",
        "clean /root",
    ));
    // statx: proot 5.1 answered with the host's file; this build must
    // answer with the guest's.
    let size = std::fs::metadata(rootfs.join("root/.bashrc")).map_or(0, |m| m.len());
    results.push(expect(
        env,
        "stat sees the guest",
        "stat -c %s /root/.bashrc",
        &size.to_string(),
    ));
    // Android refuses hard links in app storage; --link2symlink emulates them.
    results.push(expect(
        env,
        "hard links",
        "echo linked > /tmp/a && ln -f /tmp/a /tmp/b && cat /tmp/b",
        "linked",
    ));
    results.push(expect(
        env,
        "packages",
        "test \"$(dpkg -l | grep -c '^ii')\" -gt 50 && echo many",
        "many",
    ));
    results.push(expect(env, "apt", "apt-get --version | head -c 3", "apt"));
    results.extend(ubuntu_checks(env));
    results.extend(foundation_checks(env));
    results.extend(timing_checks(env));

    Ok((results.iter().filter(|&&r| r).count(), results.len()))
}

/// Stage 5: what the catalogue adds (name servers), and what a developer
/// does first (`apt`).
fn ubuntu_checks(env: &dyn ExecutionEnvironment) -> Vec<bool> {
    let mut results = Vec::new();
    results.push(expect(
        env,
        "name servers",
        "grep -c '^nameserver ' /etc/resolv.conf",
        "2",
    ));
    // proot 5.1 answered `[ -x /usr/bin/lesspipe ]` from the host, so
    // Ubuntu's .bashrc ran a lesspipe the guest does not have.
    results.push(expect(
        env,
        "no host files",
        "[ -x /usr/bin/lesspipe ] && echo leaks || echo clean",
        "clean",
    ));
    results.push(expect(
        env,
        "dns",
        "getent hosts archive.ubuntu.com >/dev/null && echo resolved",
        "resolved",
    ));
    let started = Instant::now();
    results.push(expect(
        env,
        "apt-get update",
        "apt-get update -qq >/dev/null && echo updated",
        "updated",
    ));
    tracing::info!(target: "pd::proot", "apt-get update took {:?}", started.elapsed());
    let started = Instant::now();
    results.push(expect(
        env,
        "apt-get install",
        "DEBIAN_FRONTEND=noninteractive apt-get install -y -qq hello >/dev/null && hello",
        "Hello, world!",
    ));
    tracing::info!(target: "pd::proot", "apt-get install took {:?}", started.elapsed());
    results
}

/// Stage 6: the Linux foundation, set up with the steps the app runs, then
/// used the way a developer would.
fn foundation_checks(env: &dyn ExecutionEnvironment) -> Vec<bool> {
    let mut results = Vec::new();
    let started = Instant::now();
    let mut set_up = true;
    for step in pd_install::foundation_steps() {
        let ok = expect(
            env,
            &step.label,
            &format!("{} >/dev/null && echo ok", step.script),
            "ok",
        );
        set_up &= ok;
        if !ok {
            break;
        }
    }
    tracing::info!(target: "pd::proot", "the foundation took {:?}", started.elapsed());
    results.push(set_up);
    if !set_up {
        return results;
    }
    results.push(expect(
        env,
        "compile C",
        "printf '#include <stdio.h>\\nint main(void) { puts(\"built here\"); return 0; }\\n' \
           > /tmp/hello.c && cc -O2 -o /tmp/hello /tmp/hello.c && /tmp/hello",
        "built here",
    ));
    results.push(expect(
        env,
        "make",
        "printf 'all:\\n\\t@echo made\\n' > /tmp/Makefile && make -s -C /tmp",
        "made",
    ));
    results.push(expect(
        env,
        "git",
        "rm -rf /tmp/repo && git init -q /tmp/repo && cd /tmp/repo \
           && git -c user.name=check -c user.email=check@example.invalid \
              commit -q --allow-empty -m first && git rev-list --count HEAD",
        "1",
    ));
    results.push(expect(
        env,
        "python3",
        "python3 -c 'import ssl, sqlite3; print(2 + 1)'",
        "3",
    ));
    // ca-certificates: HTTPS from inside the guest.
    results.push(expect(
        env,
        "https",
        "curl -fsS -o /dev/null -w '%{http_code}' \
           https://cdimage.ubuntu.com/ubuntu-base/releases/24.04/release/SHA256SUMS",
        "200",
    ));
    results
}

/// A timeout stops the guest, and what each command costs.
fn timing_checks(env: &dyn ExecutionEnvironment) -> Vec<bool> {
    let mut results = Vec::new();
    // A timeout stops the guest's processes.
    let mut spec = CommandSpec::new("sh", &["-c", "sleep 30"]);
    spec.timeout = Duration::from_secs(1);
    let t = Instant::now();
    let stopped = block_on(env.run(spec, CancellationToken::new()));
    let ok =
        matches!(stopped, Err(ExecError::TimedOut(_))) && t.elapsed() < Duration::from_secs(10);
    log(
        "timeout",
        ok,
        &format!("{stopped:?} after {:?}", t.elapsed()),
    );
    results.push(ok);
    // proot's cost per command: the median of 5 `true` runs.
    let mut times: Vec<u128> = (0..5)
        .filter_map(|_| {
            let t = Instant::now();
            block_on(env.run(CommandSpec::new("true", &[]), CancellationToken::new()))
                .ok()
                .filter(pd_ports::CommandOutput::success)
                .map(|_| t.elapsed().as_millis())
        })
        .collect();
    times.sort_unstable();
    let ok = times.len() == 5;
    log(
        "start-up",
        ok,
        &format!(
            "median {} ms of {times:?}",
            times.get(2).copied().unwrap_or(0)
        ),
    );
    results.push(ok);
    results
}
