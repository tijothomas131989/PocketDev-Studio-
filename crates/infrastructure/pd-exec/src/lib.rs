//! # pd-exec — this device as an `ExecutionEnvironment`
//!
//! [`LocalEnvironment`] opens terminals through `pd-pty` and runs commands
//! to completion with `std::process`:
//! - each stream keeps at most [`CommandSpec::max_output`] bytes (the rest is
//!   counted as truncated), so a chatty command cannot fill memory;
//! - a command is killed when it runs past its timeout or is cancelled,
//!   together with every process it started (`pd-platform-process`: a
//!   process group on Unix, a Job Object on Windows);
//! - when the command exits but a process it started keeps its output open,
//!   the result is returned after a short grace period anyway.
//!
//! Each command runs on its own worker thread, so the future never blocks an
//! executor. iOS cannot start programs, and the web has no processes (it
//! uses the gateway's environment instead): both report `Unsupported`.
//!
//! [`ProotEnvironment`] (Stage 4) runs a Linux root file system through
//! proot, with the same runner.
//!
//! A process that leaves the command's group on purpose (`setsid`, as
//! daemons do) is not stopped.
//!
//! [`CommandSpec::max_output`]: pd_ports::CommandSpec::max_output
#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
mod completion;
#[cfg(not(target_arch = "wasm32"))]
mod local;
#[cfg(not(target_arch = "wasm32"))]
pub mod proot;
#[cfg(not(target_arch = "wasm32"))]
mod run;

#[cfg(not(target_arch = "wasm32"))]
pub use local::LocalEnvironment;
#[cfg(not(target_arch = "wasm32"))]
pub use proot::{
    ProotConfig, ProotEnvironment, ProotError, ProotFeatures, ProotGuest, ProotLauncher,
};
