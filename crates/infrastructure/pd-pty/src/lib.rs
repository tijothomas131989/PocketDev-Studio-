//! # pd-pty — native terminal sessions
//!
//! [`NativePty`] implements [`pd_ports::PtyLauncher`] with `portable-pty`:
//! `openpty` on Linux, macOS and Android, `ConPTY` on Windows. Each session
//! has one reader thread that pushes output to the session's
//! [`pd_ports::PtyOutput`], then waits for the program and reports how it
//! ended. Dropping the session kills the program.
//!
//! Programs see `TERM=xterm-256color` and `COLORTERM=truecolor`, which is
//! what `pd-terminal` implements. On the web there is no PTY; the launcher
//! reports [`pd_ports::PtyError::Unsupported`].
#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
mod procfs;

#[cfg(not(target_arch = "wasm32"))]
pub use native::NativePty;

/// The launcher for platforms without a local PTY (the web).
#[cfg(target_arch = "wasm32")]
#[derive(Debug, Default, Clone, Copy)]
pub struct NativePty;

#[cfg(target_arch = "wasm32")]
impl pd_ports::PtyLauncher for NativePty {
    fn spawn(
        &self,
        _: pd_ports::SpawnRequest,
        _: std::sync::Arc<dyn pd_ports::PtyOutput>,
    ) -> Result<Box<dyn pd_ports::PtySession>, pd_ports::PtyError> {
        Err(pd_ports::PtyError::Unsupported(
            "browsers cannot start programs".into(),
        ))
    }

    fn shell_name(&self) -> String {
        String::new()
    }
}
