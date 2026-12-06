//! Interactive terminal sessions (a program on a pseudo-terminal).
//!
//! Implemented by `pd-pty` on desktop and Android, and in Stage 1.4 by the
//! web gateway client. Output is pushed to a [`PtyOutput`] from the
//! adapter's own reader thread; the receiver bounds it (a full receiver
//! blocks the reader, so a fast program is slowed down instead of filling
//! memory).

use std::sync::Arc;

/// What to start.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SpawnRequest {
    /// The program; `None` starts the platform's shell.
    pub program: Option<String>,
    pub args: Vec<String>,
    /// Working folder; `None` uses the platform default (home).
    pub cwd: Option<String>,
    /// Extra environment, on top of what the adapter sets (`TERM`, …).
    pub env: Vec<(String, String)>,
    pub cols: u16,
    pub rows: u16,
}

/// Why a session could not be started or used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PtyError {
    /// This platform has no local terminal (iOS, or the web without a
    /// gateway).
    #[error("no terminal is available on this device: {0}")]
    Unsupported(String),
    #[error("the program could not be started: {0}")]
    Spawn(String),
    /// The session has ended or its pipe broke.
    #[error("the session is closed: {0}")]
    Closed(String),
}

/// Receives a session's output, on the adapter's reader thread.
pub trait PtyOutput: Send + Sync {
    /// Bytes the program wrote. May block to apply backpressure.
    fn output(&self, bytes: Vec<u8>);
    /// The program ended (`None`: killed by a signal or unknown).
    fn exited(&self, code: Option<i32>);
}

/// A running session. Dropping it ends the program.
pub trait PtySession: Send {
    /// Input for the program (keys, paste, replies).
    fn write(&mut self, bytes: &[u8]) -> Result<(), PtyError>;
    fn resize(&mut self, cols: u16, rows: u16) -> Result<(), PtyError>;
    /// Ends the program now.
    fn kill(&mut self);
}

/// Starts sessions.
pub trait PtyLauncher: Send + Sync {
    fn spawn(
        &self,
        request: SpawnRequest,
        output: Arc<dyn PtyOutput>,
    ) -> Result<Box<dyn PtySession>, PtyError>;

    /// What a default session runs, for the UI ("bash", "/system/bin/sh").
    fn shell_name(&self) -> String;
}
