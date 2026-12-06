//! The remote gateway's wire protocol, version [`VERSION`].
//!
//! The gateway gives a client that cannot start programs itself (the web
//! app) a machine to run them on. It is a transport for an
//! `ExecutionEnvironment`: one WebSocket connection carries either one
//! interactive terminal or one command run to completion. This crate holds
//! what both ends must agree on; the server (`pd-gateway`) and the web
//! client (`pd-platform-web`) encode it with `serde_json`.
//!
//! ## A connection
//! ```text
//! client                                   server
//!   ── hello {version, token} ─────────────▶   (within the handshake timeout)
//!   ◀──────────── welcome {environment, capabilities}
//!   ── open_terminal {cols, rows, …} ──────▶
//!   ◀═════════ binary: terminal output ═════   (at most WINDOW unacknowledged)
//!   ═════════ binary: keystrokes ══════════▶
//!   ── resize / ack {bytes} ───────────────▶
//!   ◀──────────────────── exit {code}, close
//! or
//!   ── run {program, …, stdin_len} ────────▶
//!   ═══ binary: stdin, stdin_len bytes ════▶
//!   ── cancel (optional) ──────────────────▶
//!   ◀═══ binary: [STDOUT|STDERR] + bytes ═══
//!   ◀──────── result {code, …} or error, close
//! ```
//! Text frames are JSON objects tagged by `type` ([`ClientMessage`],
//! [`ServerMessage`]); binary frames carry bytes. The client may send its
//! first two messages without waiting for `welcome`.
//!
//! ## Flow control
//! The server stops reading a terminal's output once [`WINDOW`] bytes are
//! unacknowledged ([`Credit`]); the client acknowledges what it has handed
//! to its terminal ([`Acks`]). A program that floods its terminal
//! (`cat /dev/urandom`) is slowed to the client's pace, so neither end
//! buffers without bound and Ctrl+C still gets through.

#![forbid(unsafe_code)]

use std::time::Duration;

use pd_ports::{Capabilities, CommandSpec, ExecError, SpawnRequest};

/// The protocol version both ends must speak.
pub const VERSION: u32 = 1;

/// Largest WebSocket message either end accepts.
pub const MAX_MESSAGE: usize = 1 << 20;
/// Output bytes sent per binary frame.
pub const CHUNK: usize = 64 * 1024;
/// Unacknowledged terminal output after which the server stops reading.
pub const WINDOW: u64 = 256 * 1024;
/// The client acknowledges once this much has arrived (a quarter window,
/// so the server rarely stalls on a healthy connection).
pub const ACK_EVERY: u64 = WINDOW / 4;
/// Largest standard input a run may send.
pub const MAX_STDIN: u64 = 1 << 20;
/// Most output kept per stream of a run.
pub const MAX_RUN_OUTPUT: u64 = 8 << 20;
/// Longest a run may ask for.
pub const MAX_RUN_TIMEOUT: Duration = Duration::from_hours(1);
/// Largest terminal side, in cells.
pub const MAX_CELLS: u16 = 1000;
/// Most arguments, environment variables, and the longest of each.
pub const MAX_ARGS: usize = 256;
pub const MAX_ARG_LEN: usize = 32 * 1024;

/// First byte of a binary frame carrying a run's standard output.
pub const STDOUT: u8 = 1;
/// First byte of a binary frame carrying a run's standard error.
pub const STDERR: u8 = 2;

/// What the client sends in text frames.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientMessage {
    /// Must be first.
    Hello { version: u32, token: String },
    /// Makes this connection a terminal.
    OpenTerminal(TerminalRequest),
    /// Makes this connection a command run.
    Run(RunRequest),
    /// The terminal's new size.
    Resize { cols: u16, rows: u16 },
    /// This many more output bytes reached the terminal.
    Ack { bytes: u64 },
    /// Stop the run.
    Cancel,
}

/// What the server sends in text frames.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ServerMessage {
    /// The client is authenticated.
    Welcome {
        version: u32,
        /// What the environment calls itself ("bash").
        environment: String,
        terminals: bool,
        commands: bool,
    },
    /// The terminal's program ended; the connection closes next.
    Exit { code: Option<i32> },
    /// The run ended; its output came before this.
    Result {
        code: Option<i32>,
        truncated: bool,
        elapsed_ms: u64,
    },
    /// The request failed; the connection closes next.
    Error { kind: ErrorKind, message: String },
}

impl ServerMessage {
    #[must_use]
    pub fn welcome(environment: String, caps: Capabilities) -> Self {
        Self::Welcome {
            version: VERSION,
            environment,
            terminals: caps.terminals,
            commands: caps.commands,
        }
    }

    #[must_use]
    pub fn error(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self::Error {
            kind,
            message: message.into(),
        }
    }
}

/// Why a request failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// The client speaks another protocol version.
    Version,
    /// A message was malformed, out of order or over a limit.
    Protocol,
    /// The environment cannot do this (no terminals, no commands).
    Unsupported,
    /// The program could not be started.
    Spawn,
    Cancelled,
    TimedOut,
    /// Anything else on the server's side.
    Environment,
}

/// An interactive terminal.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalRequest {
    pub cols: u16,
    pub rows: u16,
    /// `None`: the environment's shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
}

impl TerminalRequest {
    #[must_use]
    pub fn from_spawn(request: &SpawnRequest) -> Self {
        Self {
            cols: request.cols.clamp(1, MAX_CELLS),
            rows: request.rows.clamp(1, MAX_CELLS),
            program: request.program.clone(),
            args: request.args.clone(),
        }
    }

    /// The request as the environment takes it.
    ///
    /// # Errors
    /// [`ProtocolError`] when it is over a limit.
    pub fn into_spawn(self) -> Result<SpawnRequest, ProtocolError> {
        check_size(self.cols, self.rows)?;
        check_strings(self.program.iter().chain(&self.args))?;
        Ok(SpawnRequest {
            program: self.program,
            args: self.args,
            cwd: None,
            env: Vec::new(),
            cols: self.cols,
            rows: self.rows,
        })
    }
}

/// A command run to completion.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunRequest {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: Vec<(String, String)>,
    /// Bytes of standard input that follow in binary frames; `None`: empty
    /// input.
    #[serde(default)]
    pub stdin_len: Option<u64>,
    pub timeout_ms: u64,
    pub max_output: u64,
}

impl RunRequest {
    /// The request for `spec`, whose input (if any) follows separately.
    #[must_use]
    pub fn from_spec(spec: &CommandSpec) -> Self {
        Self {
            program: spec.program.clone(),
            args: spec.args.clone(),
            cwd: spec.cwd.clone(),
            env: spec.env.clone(),
            stdin_len: spec.stdin.as_ref().map(|s| s.len() as u64),
            timeout_ms: u64::try_from(spec.timeout.as_millis()).unwrap_or(u64::MAX),
            max_output: spec.max_output as u64,
        }
    }

    /// Checks the limits; returns how many input bytes follow.
    ///
    /// # Errors
    /// [`ProtocolError`] when the request is over a limit.
    pub fn validate(&self) -> Result<Option<usize>, ProtocolError> {
        if self.program.is_empty() {
            return Err(ProtocolError("no program".into()));
        }
        check_strings(
            std::iter::once(&self.program)
                .chain(&self.args)
                .chain(&self.cwd)
                .chain(self.env.iter().flat_map(|(k, v)| [k, v])),
        )?;
        if self.env.len() > MAX_ARGS {
            return Err(ProtocolError("too many environment variables".into()));
        }
        if self
            .env
            .iter()
            .any(|(k, _)| k.is_empty() || k.contains('='))
        {
            return Err(ProtocolError(
                "an environment variable has a bad name".into(),
            ));
        }
        if self.timeout_ms == 0 || self.max_output == 0 {
            return Err(ProtocolError(
                "the timeout and output limit must not be zero".into(),
            ));
        }
        match self.stdin_len {
            Some(n) if n > MAX_STDIN => Err(ProtocolError(format!(
                "standard input is over {MAX_STDIN} bytes"
            ))),
            Some(n) => Ok(Some(
                usize::try_from(n).map_err(|_| ProtocolError("input too large".into()))?,
            )),
            None => Ok(None),
        }
    }

    /// The command as the environment takes it, its timeout and output
    /// limit capped at [`MAX_RUN_TIMEOUT`] and [`MAX_RUN_OUTPUT`].
    #[must_use]
    pub fn into_spec(self, stdin: Option<Vec<u8>>) -> CommandSpec {
        CommandSpec {
            program: self.program,
            args: self.args,
            cwd: self.cwd,
            env: self.env,
            stdin,
            timeout: Duration::from_millis(self.timeout_ms).min(MAX_RUN_TIMEOUT),
            max_output: usize::try_from(self.max_output.min(MAX_RUN_OUTPUT)).unwrap_or(usize::MAX),
        }
    }
}

/// A message broke the protocol's rules.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("protocol error: {0}")]
pub struct ProtocolError(pub String);

/// Checks a terminal size.
///
/// # Errors
/// When a side is 0 or over [`MAX_CELLS`].
pub fn check_size(cols: u16, rows: u16) -> Result<(), ProtocolError> {
    if (1..=MAX_CELLS).contains(&cols) && (1..=MAX_CELLS).contains(&rows) {
        Ok(())
    } else {
        Err(ProtocolError(format!("bad terminal size {cols}x{rows}")))
    }
}

fn check_strings<'a>(mut strings: impl Iterator<Item = &'a String>) -> Result<(), ProtocolError> {
    let mut count = 0usize;
    strings.try_for_each(|s| {
        count += 1;
        if count > MAX_ARGS + 2 {
            Err(ProtocolError("too many arguments".into()))
        } else if s.len() > MAX_ARG_LEN {
            Err(ProtocolError(format!(
                "an argument is over {MAX_ARG_LEN} bytes"
            )))
        } else if s.contains('\0') {
            Err(ProtocolError("an argument contains a NUL byte".into()))
        } else {
            Ok(())
        }
    })
}

impl From<&ExecError> for ErrorKind {
    fn from(e: &ExecError) -> Self {
        match e {
            ExecError::Unsupported(_) => Self::Unsupported,
            ExecError::Spawn(_) => Self::Spawn,
            ExecError::Cancelled => Self::Cancelled,
            ExecError::TimedOut(_) => Self::TimedOut,
            ExecError::Environment(_) => Self::Environment,
        }
    }
}

/// The client's view of a server `error` for a run.
#[must_use]
pub fn exec_error(kind: ErrorKind, message: String, timeout: Duration) -> ExecError {
    match kind {
        ErrorKind::Unsupported => ExecError::Unsupported(message),
        ErrorKind::Spawn => ExecError::Spawn(message),
        ErrorKind::Cancelled => ExecError::Cancelled,
        ErrorKind::TimedOut => ExecError::TimedOut(timeout),
        ErrorKind::Version | ErrorKind::Protocol | ErrorKind::Environment => {
            ExecError::Environment(message)
        }
    }
}

/// The server's count of unacknowledged terminal output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Credit {
    in_flight: u64,
}

impl Credit {
    /// Whether more output may be sent now.
    #[must_use]
    pub fn may_send(&self) -> bool {
        self.in_flight < WINDOW
    }

    /// `n` bytes were sent.
    pub fn sent(&mut self, n: usize) {
        self.in_flight = self.in_flight.saturating_add(n as u64);
    }

    /// The client acknowledged `n` bytes.
    ///
    /// # Errors
    /// When it acknowledges more than was sent (a broken or hostile client).
    pub fn acked(&mut self, n: u64) -> Result<(), ProtocolError> {
        self.in_flight = self
            .in_flight
            .checked_sub(n)
            .ok_or_else(|| ProtocolError("acknowledged more than was sent".into()))?;
        Ok(())
    }

    #[must_use]
    pub fn in_flight(&self) -> u64 {
        self.in_flight
    }
}

/// The client's count of output not yet acknowledged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Acks {
    pending: u64,
}

impl Acks {
    /// `n` bytes reached the terminal; returns an `ack` to send, if one is
    /// due.
    pub fn delivered(&mut self, n: usize) -> Option<ClientMessage> {
        self.pending = self.pending.saturating_add(n as u64);
        (self.pending >= ACK_EVERY).then(|| ClientMessage::Ack {
            bytes: std::mem::take(&mut self.pending),
        })
    }
}

/// Splits a run's output into tagged binary frames of at most [`CHUNK`]
/// bytes after the tag.
pub fn output_frames(tag: u8, bytes: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
    bytes.chunks(CHUNK).map(move |c| {
        let mut frame = Vec::with_capacity(c.len() + 1);
        frame.push(tag);
        frame.extend_from_slice(c);
        frame
    })
}

#[cfg(test)]
mod tests;
