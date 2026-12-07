//! The proot command line for one guest program: pure, so it is tested on
//! every platform.
//!
//! ```text
//! proot [--kill-on-exit] [--link2symlink] [--sysvipc] -0 -r ROOTFS
//!       -b /dev -b /proc -b /sys … -w CWD
//!       /usr/bin/env -i HOME=/root PATH=… TERM=… LANG=C.UTF-8 … PROGRAM ARGS…
//! ```
//!
//! - `-0`: the guest sees itself as root (fake, through ptrace), which
//!   package managers need.
//! - `env -i`: the guest gets only the variables listed here, never the
//!   app's own (tokens, `LD_LIBRARY_PATH`, Android's variables).
//! - proot's own variables (`PROOT_TMP_DIR`, `PROOT_LOADER`, the library
//!   path for talloc) go to proot's process only.

use std::path::{Path, PathBuf};

/// Options that only some proot builds have. Termux's fork, which Android
/// uses, has all three; upstream 5.1 (Debian, Ubuntu) has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProotFeatures {
    /// `--kill-on-exit`: stop every guest process when the first one ends.
    pub kill_on_exit: bool,
    /// `--link2symlink`: emulate hard links, which Android's app storage
    /// refuses (dpkg needs them).
    pub link2symlink: bool,
    /// `--sysvipc`: emulate System V IPC, which Android lacks.
    pub sysvipc: bool,
}

impl ProotFeatures {
    /// Reads the features from `proot --help`.
    #[must_use]
    pub fn from_help(help: &str) -> Self {
        Self {
            kill_on_exit: help.contains("--kill-on-exit"),
            link2symlink: help.contains("--link2symlink"),
            sysvipc: help.contains("--sysvipc"),
        }
    }
}

/// How proot itself is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProotConfig {
    /// The proot program (on Android, `libproot.so` in `nativeLibraryDir`).
    pub program: PathBuf,
    /// proot's loader, when it is not where proot was built to find it
    /// (Android: `libproot-loader.so`).
    pub loader: Option<PathBuf>,
    /// The loader for 32-bit guests, when there is one.
    pub loader32: Option<PathBuf>,
    /// Where proot's own libraries are (Android: talloc, beside proot).
    pub library_dir: Option<PathBuf>,
    /// proot's scratch folder; it must exist and be writable.
    pub tmp_dir: PathBuf,
    pub features: ProotFeatures,
}

/// A host path mounted into the guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind {
    pub host: PathBuf,
    /// Where the guest sees it; `None`: the same path.
    pub guest: Option<String>,
}

impl Bind {
    #[must_use]
    pub fn same(path: impl Into<PathBuf>) -> Self {
        Self {
            host: path.into(),
            guest: None,
        }
    }
}

/// The guest's `PATH`.
pub const GUEST_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";
/// The guest's home folder (it runs as root).
pub const GUEST_HOME: &str = "/root";

/// A program to run in the guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestCommand<'a> {
    /// A path inside the guest, or a name looked up on [`GUEST_PATH`].
    pub program: &'a str,
    pub args: &'a [String],
    /// Inside the guest; `None`: [`GUEST_HOME`].
    pub cwd: Option<&'a str>,
    /// Added to (or replacing) the guest's standard variables.
    pub env: &'a [(String, String)],
    /// `TERM`; `dumb` for commands, a real terminal type for terminals.
    pub term: &'a str,
}

/// What to start on the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// For proot's process only.
    pub env: Vec<(String, String)>,
}

/// Why a command cannot be run in the guest.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GuestError {
    #[error("{0:?} is not a valid environment variable name")]
    VariableName(String),
    #[error("the value of {0} contains a NUL byte")]
    VariableValue(String),
    #[error("{0:?} is not a usable path")]
    Path(String),
    #[error("no program to run")]
    NoProgram,
}

fn host_path(p: &Path) -> Result<String, GuestError> {
    let s = p
        .to_str()
        .ok_or_else(|| GuestError::Path(p.display().to_string()))?;
    if s.is_empty() || s.contains('\0') {
        return Err(GuestError::Path(s.to_owned()));
    }
    Ok(s.to_owned())
}

fn guest_path(s: &str) -> Result<&str, GuestError> {
    if !s.starts_with('/') || s.contains('\0') {
        return Err(GuestError::Path(s.to_owned()));
    }
    Ok(s)
}

fn check_var(key: &str, value: &str) -> Result<(), GuestError> {
    let ok = !key.is_empty()
        && !key.starts_with(|c: char| c.is_ascii_digit())
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok {
        return Err(GuestError::VariableName(key.to_owned()));
    }
    if value.contains('\0') {
        return Err(GuestError::VariableValue(key.to_owned()));
    }
    Ok(())
}

/// The proot command line that runs `command` in `rootfs`.
///
/// # Errors
/// A variable name or path that cannot be passed safely.
pub fn invocation(
    proot: &ProotConfig,
    rootfs: &Path,
    binds: &[Bind],
    command: &GuestCommand<'_>,
) -> Result<Invocation, GuestError> {
    if command.program.is_empty() || command.program.contains('\0') {
        return Err(GuestError::NoProgram);
    }
    let mut args = Vec::new();
    let f = proot.features;
    if f.kill_on_exit {
        args.push("--kill-on-exit".to_owned());
    }
    if f.link2symlink {
        args.push("--link2symlink".to_owned());
    }
    if f.sysvipc {
        args.push("--sysvipc".to_owned());
    }
    args.push("-0".to_owned());
    args.push("-r".to_owned());
    args.push(host_path(rootfs)?);
    for bind in binds {
        let host = host_path(&bind.host)?;
        args.push("-b".to_owned());
        args.push(match &bind.guest {
            Some(g) => format!("{host}:{}", guest_path(g)?),
            None => host,
        });
    }
    args.push("-w".to_owned());
    args.push(guest_path(command.cwd.unwrap_or(GUEST_HOME))?.to_owned());

    // The guest's variables: the standard ones, then the request's, which
    // win (`env` applies them in order).
    let mut vars: Vec<(String, String)> = vec![
        ("HOME".into(), GUEST_HOME.into()),
        ("USER".into(), "root".into()),
        ("LOGNAME".into(), "root".into()),
        ("PATH".into(), GUEST_PATH.into()),
        ("TERM".into(), command.term.into()),
        ("LANG".into(), "C.UTF-8".into()),
    ];
    for (k, v) in command.env {
        check_var(k, v)?;
        vars.retain(|(key, _)| key != k);
        vars.push((k.clone(), v.clone()));
    }
    args.push("/usr/bin/env".to_owned());
    args.push("-i".to_owned());
    args.extend(vars.into_iter().map(|(k, v)| format!("{k}={v}")));
    // A program named like a variable assignment would be read as one.
    if command.program.contains('=') {
        return Err(GuestError::NoProgram);
    }
    args.push(command.program.to_owned());
    args.extend(command.args.iter().cloned());

    let mut env = vec![("PROOT_TMP_DIR".to_owned(), host_path(&proot.tmp_dir)?)];
    if let Some(l) = &proot.loader {
        env.push(("PROOT_LOADER".into(), host_path(l)?));
    }
    if let Some(l) = &proot.loader32 {
        env.push(("PROOT_LOADER_32".into(), host_path(l)?));
    }
    if let Some(d) = &proot.library_dir {
        env.push(("LD_LIBRARY_PATH".into(), host_path(d)?));
    }
    Ok(Invocation {
        program: proot.program.clone(),
        args,
        env,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn config(features: ProotFeatures) -> ProotConfig {
        ProotConfig {
            program: "/apk/lib/libproot.so".into(),
            loader: Some("/apk/lib/libproot-loader.so".into()),
            loader32: None,
            library_dir: Some("/apk/lib".into()),
            tmp_dir: "/data/tmp".into(),
            features,
        }
    }

    fn command<'a>(args: &'a [String], env: &'a [(String, String)]) -> GuestCommand<'a> {
        GuestCommand {
            program: "sh",
            args,
            cwd: None,
            env,
            term: "dumb",
        }
    }

    #[test]
    fn features_come_from_the_help_text() {
        let termux = "  --kill-on-exit  …\n  -l, --link2symlink …\n  --sysvipc …";
        assert_eq!(
            ProotFeatures::from_help(termux),
            ProotFeatures {
                kill_on_exit: true,
                link2symlink: true,
                sysvipc: true
            }
        );
        assert_eq!(
            ProotFeatures::from_help("-0, --root-id"),
            ProotFeatures::default()
        );
    }

    #[test]
    fn the_whole_command_line() {
        let args = vec!["-c".to_owned(), "echo hi".to_owned()];
        let env = vec![("TERM".to_owned(), "vt100".to_owned())];
        let inv = invocation(
            &config(ProotFeatures {
                kill_on_exit: true,
                link2symlink: true,
                sysvipc: false,
            }),
            Path::new("/data/envs/ubuntu"),
            &[
                Bind::same("/dev"),
                Bind {
                    host: "/data/home".into(),
                    guest: Some("/root/shared".into()),
                },
            ],
            &command(&args, &env),
        )
        .unwrap();
        assert_eq!(inv.program, Path::new("/apk/lib/libproot.so"));
        assert_eq!(
            inv.args,
            [
                "--kill-on-exit",
                "--link2symlink",
                "-0",
                "-r",
                "/data/envs/ubuntu",
                "-b",
                "/dev",
                "-b",
                "/data/home:/root/shared",
                "-w",
                "/root",
                "/usr/bin/env",
                "-i",
                "HOME=/root",
                "USER=root",
                "LOGNAME=root",
                "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
                "LANG=C.UTF-8",
                // The request's TERM replaces the standard one.
                "TERM=vt100",
                "sh",
                "-c",
                "echo hi",
            ]
        );
        assert_eq!(
            inv.env,
            [
                ("PROOT_TMP_DIR".to_owned(), "/data/tmp".to_owned()),
                (
                    "PROOT_LOADER".to_owned(),
                    "/apk/lib/libproot-loader.so".to_owned()
                ),
                ("LD_LIBRARY_PATH".to_owned(), "/apk/lib".to_owned()),
            ]
        );
    }

    #[test]
    fn unsafe_input_is_refused() {
        let cfg = config(ProotFeatures::default());
        let root = Path::new("/r");
        let none: [String; 0] = [];
        for (k, v) in [
            ("", "x"),
            ("A=B", "x"),
            ("1A", "x"),
            ("A B", "x"),
            ("OK", "a\0b"),
        ] {
            let env = vec![(k.to_owned(), v.to_owned())];
            assert!(
                invocation(&cfg, root, &[], &command(&none, &env)).is_err(),
                "{k:?}={v:?}"
            );
        }
        let mut c = command(&none, &[]);
        c.cwd = Some("relative");
        assert_eq!(
            invocation(&cfg, root, &[], &c),
            Err(GuestError::Path("relative".into()))
        );
        let mut c = command(&none, &[]);
        c.program = "A=B";
        assert_eq!(invocation(&cfg, root, &[], &c), Err(GuestError::NoProgram));
        let bad_bind = [Bind {
            host: "/h".into(),
            guest: Some("no-slash".into()),
        }];
        assert!(invocation(&cfg, root, &bad_bind, &command(&none, &[])).is_err());
    }
}
