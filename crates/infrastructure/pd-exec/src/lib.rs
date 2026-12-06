//! # pd-exec — this device as an `ExecutionEnvironment`
//!
//! [`LocalEnvironment`] opens terminals through `pd-pty` and runs commands
//! to completion with `std::process`:
//! - each stream keeps at most [`CommandSpec::max_output`] bytes (the rest is
//!   counted as truncated), so a chatty command cannot fill memory;
//! - a command is killed when it runs past its timeout or is cancelled;
//! - when the command exits but a process it started keeps its output open,
//!   the result is returned after a short grace period anyway.
//!
//! Each command runs on its own worker thread, so the future never blocks an
//! executor. iOS cannot start programs, and the web has no processes (it
//! uses the gateway's environment instead): both report `Unsupported`.
//!
//! Known limit: killing stops the command itself, not processes it started
//! (that needs process groups, which `std` can create but cannot signal
//! without `unsafe`).
//!
//! [`CommandSpec::max_output`]: pd_ports::CommandSpec::max_output
#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
mod completion;
#[cfg(not(target_arch = "wasm32"))]
mod local;
#[cfg(not(target_arch = "wasm32"))]
mod run;

#[cfg(not(target_arch = "wasm32"))]
pub use local::LocalEnvironment;
