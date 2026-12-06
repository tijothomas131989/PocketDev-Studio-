//! Where programs run: an [`ExecutionEnvironment`] opens interactive
//! terminals and runs commands to completion.
//!
//! Implementations: this device (`pd-exec`, Stage 2.2), the web's remote
//! gateway (Stage 2.4), and later PRoot and SSH. Use cases (the Runtime
//! Manager, the installer) depend on this trait only, so they work the same
//! wherever the programs actually are.

use std::sync::Arc;
use std::time::Duration;

use pd_session::EnvironmentRef;

use crate::CancellationToken;
use crate::pty::{PtyError, PtyOutput, PtySession, SpawnRequest};
use crate::storage::BoxFuture;

/// Output kept per stream by default.
pub const DEFAULT_MAX_OUTPUT: usize = 1 << 20;
/// Longest a command runs by default.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_mins(2);

/// What an environment can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Capabilities {
    /// Interactive terminals ([`ExecutionEnvironment::open_terminal`]).
    pub terminals: bool,
    /// Commands run to completion ([`ExecutionEnvironment::run`]).
    pub commands: bool,
}

/// A command run to completion, its output captured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    /// Added to the environment's variables.
    pub env: Vec<(String, String)>,
    /// Written to standard input, which is then closed. `None`: empty input.
    pub stdin: Option<Vec<u8>>,
    /// The command is killed after this long.
    pub timeout: Duration,
    /// Bytes kept per stream; the rest is counted, not kept.
    pub max_output: usize,
}

impl CommandSpec {
    /// `program` with `args`, the default timeout and output limit.
    #[must_use]
    pub fn new(program: impl Into<String>, args: &[&str]) -> Self {
        Self {
            program: program.into(),
            args: args.iter().map(|&a| a.to_owned()).collect(),
            cwd: None,
            env: Vec::new(),
            stdin: None,
            timeout: DEFAULT_TIMEOUT,
            max_output: DEFAULT_MAX_OUTPUT,
        }
    }
}

/// How a command ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    /// The exit code; `None` when it was killed by a signal.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Some output was dropped at [`CommandSpec::max_output`].
    pub truncated: bool,
    pub elapsed: Duration,
}

impl CommandOutput {
    /// Ended with code 0.
    #[must_use]
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// Why a command did not produce a [`CommandOutput`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExecError {
    #[error("this environment cannot run commands: {0}")]
    Unsupported(String),
    #[error("the program could not be started: {0}")]
    Spawn(String),
    #[error("the command was cancelled")]
    Cancelled,
    #[error("the command ran longer than {0:?} and was stopped")]
    TimedOut(Duration),
    #[error("the environment failed: {0}")]
    Environment(String),
}

/// A place where programs run.
pub trait ExecutionEnvironment: Send + Sync {
    /// Which environment this is.
    fn describe(&self) -> EnvironmentRef;

    fn capabilities(&self) -> Capabilities;

    /// Opens an interactive terminal (a shell unless `request` names a
    /// program). Output goes to `output` until the program ends.
    ///
    /// # Errors
    /// [`PtyError::Unsupported`] when [`Capabilities::terminals`] is off.
    fn open_terminal(
        &self,
        request: SpawnRequest,
        output: Arc<dyn PtyOutput>,
    ) -> Result<Box<dyn PtySession>, PtyError>;

    /// Runs a command to completion. Cancelling `cancel` stops it.
    fn run(
        &self,
        spec: CommandSpec,
        cancel: CancellationToken,
    ) -> BoxFuture<'static, Result<CommandOutput, ExecError>>;
}
