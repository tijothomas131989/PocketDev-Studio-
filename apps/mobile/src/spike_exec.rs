//! Spike S1.1: can the app run programs on Android 10+ (W^X)?
//!
//! Built only with the `spikes` feature (CI's emulator build); never part of
//! a release. On Android it runs when the debug property
//! `debug.pocketdev.spike` contains `exec`:
//!
//! ```sh
//! adb shell setprop debug.pocketdev.spike exec
//! ```
//!
//! or when the file `files/spike-exec.request` exists in the app's data
//! folder (`adb shell run-as studio.pocketdev touch files/spike-exec.request`),
//! in case the property cannot be read by the app (its `SELinux` domain may forbid it).
//!
//! Each experiment logs one line, `spike exec: <id> <EXPECTED|UNEXPECTED>
//! …`, to logcat (target `pd::spike`), then `spike exec: done`.
//! `platforms/android/spike-exec.sh` drives it and collects the lines.
//!
//! | id | experiment | expected on Android 10+ |
//! |----|------------|-------------------------|
//! | E1 | run `libpdprobe.so` from `nativeLibraryDir` | runs |
//! | E2 | copy it into the app's files folder, `chmod 700`, run it | refused (EACCES) |
//! | E3 | run `libproot.so` (fake root, host `/`): `sh -c 'echo …; id -u'` | runs, prints 0 |
//! | E4 | run the E2 copy *through* proot | runs (proot's loader maps it instead of `exec`) |
//! | E5 | E3 five times | startup time |

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long one experiment may run before it is killed.
const TIMEOUT: Duration = Duration::from_secs(20);

/// What one experiment found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub id: &'static str,
    pub what: &'static str,
    /// The result matched the expectation in the table above.
    pub as_expected: bool,
    pub detail: String,
}

impl Outcome {
    /// The logcat line.
    #[must_use]
    pub fn line(&self) -> String {
        let verdict = if self.as_expected {
            "EXPECTED"
        } else {
            "UNEXPECTED"
        };
        format!(
            "spike exec: {} {verdict} {}: {}",
            self.id, self.what, self.detail
        )
    }
}

/// The result of running a program.
#[derive(Debug)]
enum Run {
    /// It ran to the end (exit code, stdout+stderr).
    Exited(Option<i32>, String),
    /// `exec` itself failed.
    NotStarted(std::io::Error),
    TimedOut,
}

fn run(mut cmd: Command) -> Run {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Run::NotStarted(e),
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                if let Some(mut s) = child.stdout.take() {
                    let _ = s.read_to_string(&mut out);
                }
                if let Some(mut s) = child.stderr.take() {
                    let _ = s.read_to_string(&mut out);
                }
                return Run::Exited(status.code(), out.trim().replace('\n', " | "));
            }
            Ok(None) if started.elapsed() < TIMEOUT => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Run::TimedOut;
            }
        }
    }
}

fn describe(r: &Run) -> String {
    match r {
        Run::Exited(code, out) => format!("exit {code:?}, output \"{out}\""),
        Run::NotStarted(e) => format!("not started: {e} (os error {:?})", e.raw_os_error()),
        Run::TimedOut => format!("timed out after {} s", TIMEOUT.as_secs()),
    }
}

fn ran_ok(r: &Run, marker: &str) -> bool {
    matches!(r, Run::Exited(Some(0), out) if out.contains(marker))
}

/// Paths the experiments use.
#[derive(Debug, Clone)]
pub struct SpikePaths {
    /// `nativeLibraryDir`: holds `libpdprobe.so`, `libproot.so` and its
    /// loader (Stage 4.3's build, talloc linked in).
    pub native_dir: PathBuf,
    /// A writable folder of the app's own (created if missing).
    pub work_dir: PathBuf,
}

fn proot(paths: &SpikePaths) -> Command {
    let n = &paths.native_dir;
    let mut cmd = Command::new(n.join("libproot.so"));
    cmd.env("PROOT_LOADER", n.join("libproot-loader.so"))
        .env("PROOT_TMP_DIR", paths.work_dir.join("tmp"))
        .env("LD_LIBRARY_PATH", n);
    let loader32 = n.join("libproot-loader32.so");
    if loader32.exists() {
        cmd.env("PROOT_LOADER_32", loader32);
    }
    cmd
}

fn proot_echo(paths: &SpikePaths) -> Command {
    let mut cmd = proot(paths);
    cmd.args([
        "-0",
        "-r",
        "/",
        "/system/bin/sh",
        "-c",
        "echo pd-proot-ok; id -u",
    ]);
    cmd
}

/// Runs every experiment in order. Never panics; problems become outcomes.
#[must_use]
pub fn run_all(paths: &SpikePaths) -> Vec<Outcome> {
    let mut out = Vec::new();
    let probe = paths.native_dir.join("libpdprobe.so");
    let copy = paths.work_dir.join("pdprobe");
    let _ = std::fs::create_dir_all(paths.work_dir.join("tmp"));

    // E1: the packaged program, run where the installer put it.
    let r = run(Command::new(&probe));
    out.push(Outcome {
        id: "E1",
        what: "run libpdprobe.so from nativeLibraryDir",
        as_expected: ran_ok(&r, "pd-exec-probe ok"),
        detail: describe(&r),
    });

    // E2: the same bytes in writable storage. W^X should refuse this.
    let prepared = std::fs::copy(&probe, &copy).and_then(|_| make_executable(&copy));
    let r = match prepared {
        Ok(()) => run(Command::new(&copy)),
        Err(e) => Run::NotStarted(e),
    };
    let refused =
        matches!(&r, Run::NotStarted(e) if e.kind() == std::io::ErrorKind::PermissionDenied);
    out.push(Outcome {
        id: "E2",
        what: "run a chmod 700 copy from the app's files folder",
        as_expected: refused,
        detail: describe(&r),
    });

    // E3: proot from nativeLibraryDir, fake root over the host's /.
    let r = run(proot_echo(paths));
    let fake_root =
        matches!(&r, Run::Exited(Some(0), o) if o.contains("pd-proot-ok") && o.ends_with('0'));
    out.push(Outcome {
        id: "E3",
        what: "run proot (-0 -r /) with sh -c 'echo; id -u'",
        as_expected: fake_root,
        detail: describe(&r),
    });

    // E4: the writable-storage copy, through proot's loader.
    let mut cmd = proot(paths);
    cmd.args(["-r", "/"]).arg(&copy).arg("via-proot");
    let r = run(cmd);
    out.push(Outcome {
        id: "E4",
        what: "run the files-folder copy through proot",
        as_expected: ran_ok(&r, "pd-exec-probe ok"),
        detail: describe(&r),
    });

    // E5: proot start-up cost.
    let mut times: Vec<u128> = (0..5)
        .filter_map(|_| {
            let t = Instant::now();
            ran_ok(&run(proot_echo(paths)), "pd-proot-ok").then(|| t.elapsed().as_millis())
        })
        .collect();
    times.sort_unstable();
    out.push(Outcome {
        id: "E5",
        what: "proot start-up time (5 runs)",
        as_expected: times.len() == 5,
        detail: match times.get(times.len() / 2) {
            Some(median) => format!("median {median} ms, all {times:?} ms"),
            None => "no successful run".into(),
        },
    });
    out
}

#[cfg(unix)]
fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn make_executable(_: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Facts about the system, logged before the experiments.
#[must_use]
pub fn context_line(paths: &SpikePaths) -> String {
    let prop = |name: &str| match run({
        let mut c = Command::new("/system/bin/getprop");
        c.arg(name);
        c
    }) {
        Run::Exited(_, v) => v,
        other => describe(&other),
    };
    let selinux = std::fs::read_to_string("/proc/self/attr/current").map_or_else(
        |e| e.to_string(),
        |s| s.trim_end_matches('\0').trim().to_owned(),
    );
    let files: Vec<String> = std::fs::read_dir(&paths.native_dir)
        .map(|d| {
            let mut v: Vec<String> = d
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            v.sort();
            v
        })
        .unwrap_or_default();
    format!(
        "spike exec: context sdk={} abi={} selinux={selinux} native_dir={} files={files:?}",
        prop("ro.build.version.sdk"),
        prop("ro.product.cpu.abi"),
        paths.native_dir.display(),
    )
}

/// True when the debug property or the request file in `data_dir` asks for
/// this spike.
#[must_use]
pub fn requested(data_dir: &Path) -> bool {
    data_dir.join("spike-exec.request").exists()
        || matches!(
            run({
                let mut c = Command::new("/system/bin/getprop");
                c.arg("debug.pocketdev.spike");
                c
            }),
            Run::Exited(_, v) if v.contains("exec")
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Off Android the experiments still run and report, without panicking:
    /// the probe is missing, so E1 and E3–E5 are unexpected, and E2 fails
    /// for a reason other than W^X.
    #[test]
    fn reports_every_experiment_when_nothing_is_packaged() {
        let dir = std::env::temp_dir().join(format!("pd-spike-{}", std::process::id()));
        let paths = SpikePaths {
            native_dir: dir.join("native"),
            work_dir: dir.join("work"),
        };
        let outcomes = run_all(&paths);
        let ids: Vec<&str> = outcomes.iter().map(|o| o.id).collect();
        assert_eq!(ids, ["E1", "E2", "E3", "E4", "E5"]);
        assert!(outcomes.iter().all(|o| !o.as_expected), "{outcomes:#?}");
        assert!(outcomes[0].line().starts_with("spike exec: E1 UNEXPECTED"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// On Linux there is no W^X: a copy in a writable folder runs, which the
    /// spike reports as unexpected (it expects Android's refusal).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_real_program_runs_from_the_native_dir() {
        let dir = std::env::temp_dir().join(format!("pd-spike-real-{}", std::process::id()));
        let native = dir.join("native");
        std::fs::create_dir_all(&native).unwrap();
        // Any program that prints the marker stands in for the probe.
        let script = native.join("libpdprobe.so");
        std::fs::write(&script, "#!/bin/sh\necho pd-exec-probe ok\n").unwrap();
        make_executable(&script).unwrap();
        let paths = SpikePaths {
            native_dir: native,
            work_dir: dir.join("work"),
        };
        let outcomes = run_all(&paths);
        assert!(outcomes[0].as_expected, "{:?}", outcomes[0]);
        assert!(
            !outcomes[1].as_expected,
            "Linux has no W^X: {:?}",
            outcomes[1]
        );
        assert!(outcomes[1].detail.starts_with("exit Some(0)"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
