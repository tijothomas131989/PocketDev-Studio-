use std::path::Path;
use std::sync::Arc;

use pd_ports::{
    CancellationToken, Capabilities, CommandOutput, CommandSpec, ExecError, ExecutionEnvironment,
    PtyError, PtyLauncher as _, PtyOutput, PtySession, SpawnRequest, storage::BoxFuture,
};
use pd_pty::NativePty;
use pd_session::{EnvironmentKind, EnvironmentRef};

use crate::completion::completion;
use crate::run::run_blocking;

/// This device: its shell in terminals, its programs for commands.
#[derive(Debug, Clone, Default)]
pub struct LocalEnvironment {
    pty: NativePty,
}

/// iOS apps cannot start other programs.
const CAN_RUN: bool = !cfg!(target_os = "ios");

impl LocalEnvironment {
    /// Terminals use `pty`'s shell and home folder; commands start in that
    /// home folder unless they name one.
    #[must_use]
    pub fn new(pty: NativePty) -> Self {
        Self { pty }
    }
}

impl ExecutionEnvironment for LocalEnvironment {
    fn describe(&self) -> EnvironmentRef {
        let shell = self.pty.default_shell();
        let name = Path::new(&shell)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("shell")
            .to_owned();
        EnvironmentRef {
            key: "local".into(),
            kind: EnvironmentKind::Local,
            name,
        }
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            terminals: CAN_RUN,
            commands: CAN_RUN,
        }
    }

    fn open_terminal(
        &self,
        request: SpawnRequest,
        output: Arc<dyn PtyOutput>,
    ) -> Result<Box<dyn PtySession>, PtyError> {
        if !CAN_RUN {
            return Err(PtyError::Unsupported(
                "iOS apps cannot start programs".into(),
            ));
        }
        self.pty.spawn(request, output)
    }

    fn run(
        &self,
        spec: CommandSpec,
        cancel: CancellationToken,
    ) -> BoxFuture<'static, Result<CommandOutput, ExecError>> {
        if !CAN_RUN {
            return Box::pin(std::future::ready(Err(ExecError::Unsupported(
                "iOS apps cannot start programs".into(),
            ))));
        }
        let (done, completer) = completion();
        let home = self.pty.home.clone();
        let program = spec.program.clone();
        let started = std::thread::Builder::new()
            .name("pd-exec".into())
            .spawn(move || completer.complete(run_blocking(spec, &cancel, home.as_deref())));
        match started {
            Ok(_) => Box::pin(done),
            Err(e) => Box::pin(std::future::ready(Err(ExecError::Environment(format!(
                "no worker thread for {program}: {e}"
            ))))),
        }
    }
}
