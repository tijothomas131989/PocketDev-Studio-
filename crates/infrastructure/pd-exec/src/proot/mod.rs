//! A Linux userland under proot (Stage 4) as an `ExecutionEnvironment`.
//!
//! proot runs the guest's programs with the guest's root file system as
//! `/`, through ptrace: no root rights, no kernel features. On Android it is
//! the only way to run programs from app storage (W^X, ADR 0009): proot
//! itself ships in `nativeLibraryDir`, and its loader maps the guest's
//! programs instead of `exec`ing them. On desktop Linux a system `proot`
//! works the same way, which is how this is tested.
//!
//! Commands go through the same runner as this device's (timeouts, output
//! limits, and stopping proot with every guest process it traced, which are
//! all in its process group). Terminals go through the device's pty.

mod args;
mod prepare;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use pd_ports::{
    CancellationToken, Capabilities, CommandOutput, CommandSpec, ExecError, ExecutionEnvironment,
    PtyError, PtyLauncher as _, PtyOutput, PtySession, SpawnRequest, storage::BoxFuture,
};
use pd_pty::NativePty;
use pd_session::{EnvironmentKind, EnvironmentRef};

pub use args::{
    Bind, GUEST_HOME, GUEST_PATH, GuestCommand, GuestError, Invocation, ProotConfig, ProotFeatures,
    invocation,
};

use crate::completion::completion;
use crate::run::run_blocking;

/// proot works on Linux kernels only.
pub const SUPPORTED: bool = cfg!(any(target_os = "linux", target_os = "android"));

/// One installed root file system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProotGuest {
    /// Stable: the installed environment's id.
    pub id: String,
    /// Shown to the user ("Ubuntu 24.04 base").
    pub name: String,
    pub rootfs: PathBuf,
    pub binds: Vec<Bind>,
}

impl ProotGuest {
    /// The binds every guest needs: devices, processes and the kernel's
    /// view of the system.
    #[must_use]
    pub fn standard_binds() -> Vec<Bind> {
        vec![Bind::same("/dev"), Bind::same("/proc"), Bind::same("/sys")]
    }
}

/// Why a guest cannot be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProotError {
    #[error("proot runs on Linux and Android only")]
    Unsupported,
    #[error("proot was not found at {0}")]
    NoProot(String),
    #[error("{0} is not a root file system (it has no /usr/bin/env)")]
    NotARootfs(String),
    #[error("proot's scratch folder {0}: {1}")]
    TmpDir(String, String),
    #[error("proot could not be started: {0}")]
    Start(String),
}

impl ProotConfig {
    /// A config for `program`, with the features its `--help` lists. The
    /// other fields must be set first: proot may not start without its
    /// library path.
    ///
    /// # Errors
    /// proot is missing or does not start.
    pub fn detect_features(mut self) -> Result<Self, ProotError> {
        if !self.program.is_file() {
            return Err(ProotError::NoProot(self.program.display().to_string()));
        }
        let mut cmd = std::process::Command::new(&self.program);
        cmd.arg("--help");
        if let Some(d) = &self.library_dir {
            cmd.env("LD_LIBRARY_PATH", d);
        }
        let out = cmd
            .output()
            .map_err(|e| ProotError::Start(format!("{}: {e}", self.program.display())))?;
        let help = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        self.features = ProotFeatures::from_help(&help);
        tracing::info!(
            target: "pd::proot",
            "{}: {:?}",
            self.program.display(),
            self.features
        );
        Ok(self)
    }
}

/// A root file system on this device, run through proot.
#[derive(Debug, Clone)]
pub struct ProotEnvironment {
    proot: ProotConfig,
    guest: ProotGuest,
    /// The guest's login shell, found when the environment was opened.
    shell: String,
    pty: NativePty,
}

/// The first shell the guest has, as a guest path.
fn guest_shell(rootfs: &Path) -> Option<String> {
    ["/usr/bin/bash", "/bin/bash", "/usr/bin/sh", "/bin/sh"]
        .into_iter()
        .find(|p| inside(rootfs, p).is_some_and(|p| p.is_file()))
        .map(str::to_owned)
}

/// `guest` as a host path under `rootfs`, following the guest's own
/// symbolic links (usr-merged systems link `/bin` to `usr/bin`) without
/// leaving the root file system.
fn inside(rootfs: &Path, guest: &str) -> Option<PathBuf> {
    let mut at = PathBuf::from("/");
    let mut parts: Vec<String> = guest
        .split('/')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .rev()
        .collect();
    let mut links = 0;
    while let Some(part) = parts.pop() {
        if part == "." {
            continue;
        }
        if part == ".." {
            at.pop();
            continue;
        }
        let next = at.join(&part);
        let host = rootfs.join(next.strip_prefix("/").ok()?);
        match std::fs::read_link(&host) {
            Ok(target) => {
                links += 1;
                if links > 40 {
                    return None;
                }
                let target = target.to_str()?.to_owned();
                if target.starts_with('/') {
                    at = PathBuf::from("/");
                }
                parts.extend(
                    target
                        .split('/')
                        .filter(|p| !p.is_empty())
                        .map(str::to_owned)
                        .rev(),
                );
            }
            Err(_) => at = next,
        }
    }
    Some(rootfs.join(at.strip_prefix("/").ok()?))
}

impl ProotEnvironment {
    /// Opens `guest` with `proot`.
    ///
    /// # Errors
    /// Not Linux or Android, proot missing, or not a root file system.
    pub fn new(proot: ProotConfig, mut guest: ProotGuest) -> Result<Self, ProotError> {
        if !SUPPORTED {
            return Err(ProotError::Unsupported);
        }
        if !proot.program.is_file() {
            return Err(ProotError::NoProot(proot.program.display().to_string()));
        }
        let rootfs = guest.rootfs.display().to_string();
        if !inside(&guest.rootfs, "/usr/bin/env").is_some_and(|p| p.is_file()) {
            return Err(ProotError::NotARootfs(rootfs));
        }
        let shell = guest_shell(&guest.rootfs).ok_or(ProotError::NotARootfs(rootfs))?;
        std::fs::create_dir_all(&proot.tmp_dir)
            .map_err(|e| ProotError::TmpDir(proot.tmp_dir.display().to_string(), e.to_string()))?;
        prepare::prepare(&mut guest);
        tracing::info!(
            target: "pd::proot",
            "{} at {}: shell {shell}",
            guest.id,
            guest.rootfs.display()
        );
        Ok(Self {
            proot,
            guest,
            shell,
            pty: NativePty::default(),
        })
    }

    #[must_use]
    pub fn guest(&self) -> &ProotGuest {
        &self.guest
    }

    fn invocation(&self, command: &GuestCommand<'_>) -> Result<Invocation, GuestError> {
        invocation(&self.proot, &self.guest.rootfs, &self.guest.binds, command)
    }
}

/// Opens installed environments through one proot build.
#[derive(Debug, Clone)]
pub struct ProotLauncher {
    proot: ProotConfig,
}

impl ProotLauncher {
    #[must_use]
    pub fn new(proot: ProotConfig) -> Self {
        Self { proot }
    }
}

impl pd_ports::GuestLauncher for ProotLauncher {
    fn open(
        &self,
        record: &pd_install::EnvRecord,
    ) -> Result<Arc<dyn ExecutionEnvironment>, String> {
        let guest = ProotGuest {
            id: record.id.to_string(),
            // The name already carries the release ("Ubuntu 24.04 LTS").
            name: record.name.clone(),
            rootfs: PathBuf::from(&record.path),
            binds: ProotGuest::standard_binds(),
        };
        ProotEnvironment::new(self.proot.clone(), guest)
            .map(|e| Arc::new(e) as Arc<dyn ExecutionEnvironment>)
            .map_err(|e| e.to_string())
    }
}

fn host_string(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

impl ExecutionEnvironment for ProotEnvironment {
    fn describe(&self) -> EnvironmentRef {
        EnvironmentRef {
            key: format!("proot:{}", self.guest.id),
            kind: EnvironmentKind::Proot,
            name: self.guest.name.clone(),
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            terminals: true,
            commands: true,
        }
    }

    fn open_terminal(
        &self,
        request: SpawnRequest,
        output: Arc<dyn PtyOutput>,
    ) -> Result<Box<dyn PtySession>, PtyError> {
        let login = ["-l".to_owned()];
        let (program, args) = match &request.program {
            Some(p) => (p.as_str(), request.args.as_slice()),
            None => (self.shell.as_str(), &login[..]),
        };
        let mut env = vec![
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
            ("TERM_PROGRAM".to_owned(), "PocketDev".to_owned()),
        ];
        env.extend(request.env.iter().cloned());
        let inv = self
            .invocation(&GuestCommand {
                program,
                args,
                cwd: request.cwd.as_deref(),
                env: &env,
                term: "xterm-256color",
            })
            .map_err(|e| PtyError::Spawn(e.to_string()))?;
        self.pty.spawn(
            SpawnRequest {
                program: Some(host_string(&inv.program)),
                args: inv.args,
                cwd: None,
                env: inv.env,
                cols: request.cols,
                rows: request.rows,
            },
            output,
        )
    }

    fn run(
        &self,
        spec: CommandSpec,
        cancel: CancellationToken,
    ) -> BoxFuture<'static, Result<CommandOutput, ExecError>> {
        let inv = match self.invocation(&GuestCommand {
            program: &spec.program,
            args: &spec.args,
            cwd: spec.cwd.as_deref(),
            env: &spec.env,
            term: "dumb",
        }) {
            Ok(inv) => inv,
            Err(e) => return Box::pin(std::future::ready(Err(ExecError::Spawn(e.to_string())))),
        };
        let program = spec.program.clone();
        let host = CommandSpec {
            program: host_string(&inv.program),
            args: inv.args,
            cwd: None,
            env: inv.env,
            ..spec
        };
        let (done, completer) = completion();
        let started = std::thread::Builder::new()
            .name("pd-proot".into())
            .spawn(move || completer.complete(run_blocking(host, &cancel, None)));
        match started {
            Ok(_) => Box::pin(done),
            Err(e) => Box::pin(std::future::ready(Err(ExecError::Environment(format!(
                "no worker thread for {program}: {e}"
            ))))),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    #[cfg(unix)]
    use super::*;

    #[cfg(unix)]
    #[test]
    fn guest_paths_follow_links_without_leaving_the_root() {
        let root = std::env::temp_dir().join(format!("pd-proot-inside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("usr/bin")).unwrap();
        std::fs::write(root.join("usr/bin/bash"), b"").unwrap();
        std::os::unix::fs::symlink("usr/bin", root.join("bin")).unwrap();
        // An absolute link means the guest's root, not the host's.
        std::os::unix::fs::symlink("/usr/bin/bash", root.join("usr/bin/sh")).unwrap();
        std::os::unix::fs::symlink("../../../../../../etc", root.join("usr/up")).unwrap();
        std::os::unix::fs::symlink("loop", root.join("loop")).unwrap();

        assert_eq!(inside(&root, "/bin/bash"), Some(root.join("usr/bin/bash")));
        assert_eq!(
            inside(&root, "/usr/bin/sh"),
            Some(root.join("usr/bin/bash"))
        );
        assert_eq!(
            inside(&root, "/usr/up/passwd"),
            Some(root.join("etc/passwd"))
        );
        assert_eq!(inside(&root, "/loop"), None);
        assert_eq!(guest_shell(&root).as_deref(), Some("/usr/bin/bash"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
