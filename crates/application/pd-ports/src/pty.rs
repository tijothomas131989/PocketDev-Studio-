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

/// What the Terminal's toolbar and Inspector send to a session's programs
/// (U4). Sent to the whole process group: the shell and what it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessSignal {
    /// `SIGSTOP`: freeze it.
    Pause,
    /// `SIGCONT`.
    Resume,
    /// `SIGINT`, as Ctrl+C.
    Interrupt,
    /// `SIGTERM`.
    Terminate,
    /// `SIGKILL`.
    Kill,
}

/// One process of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessEntry {
    pub pid: u32,
    /// Its command name (`bash`, `python3`).
    pub name: String,
    /// Resident memory, bytes.
    pub memory: u64,
    /// The kernel's one-letter state (`R` running, `S` sleeping, `T`
    /// stopped).
    pub state: char,
}

/// A session's processes, read at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProcessStats {
    /// The session's first process (its shell, or proot).
    pub pid: u32,
    /// CPU time used so far by all of its processes, in milliseconds. Two
    /// readings a second apart give the CPU use.
    pub cpu_ms: u64,
    /// Resident memory of all of them, bytes.
    pub memory: u64,
    /// The device's memory, bytes (for a bar), when known.
    pub memory_total: Option<u64>,
    pub processes: Vec<ProcessEntry>,
    /// The first process's working folder, when readable.
    pub cwd: Option<String>,
    /// The shell's environment variables, sorted by name, when readable.
    /// Values are as the program has them: the UI masks secrets.
    pub env: Vec<(String, String)>,
}

/// A running session. Dropping it ends the program.
pub trait PtySession: Send {
    /// Input for the program (keys, paste, replies).
    fn write(&mut self, bytes: &[u8]) -> Result<(), PtyError>;
    fn resize(&mut self, cols: u16, rows: u16) -> Result<(), PtyError>;
    /// Ends the program now.
    fn kill(&mut self);

    /// Sends `signal` to the session's process group.
    fn signal(&mut self, signal: ProcessSignal) -> Result<(), PtyError> {
        let _ = signal;
        Err(PtyError::Unsupported("signals".into()))
    }

    /// Sends `signal` to one of the session's processes (the Inspector's
    /// kill button). Refused for a process outside the session.
    fn signal_process(&mut self, pid: u32, signal: ProcessSignal) -> Result<(), PtyError> {
        let _ = (pid, signal);
        Err(PtyError::Unsupported("signals".into()))
    }

    /// The first process's id, when the platform has one.
    fn pid(&self) -> Option<u32> {
        None
    }

    /// The session's processes now, where the platform can read them.
    fn stats(&self) -> Option<ProcessStats> {
        None
    }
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
