//! Executor port: where use cases run their background work.
//!
//! Constitution law 5: the UI thread never runs I/O or heavy compute. Use
//! cases hand futures to an [`Executor`]. Infrastructure provides a Tokio
//! adapter (native) and a `spawn_local` adapter (WebAssembly).

use std::future::Future;
use std::pin::Pin;

use crate::cancel::CancellationToken;

/// A boxed background task. `Send` on native targets, where tasks move
/// between worker threads; WebAssembly is single-threaded, so it is not required there.
#[cfg(not(target_arch = "wasm32"))]
pub type BoxTask = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;
/// A boxed background task (WebAssembly: single-threaded, no `Send`).
#[cfg(target_arch = "wasm32")]
pub type BoxTask = Pin<Box<dyn Future<Output = ()> + 'static>>;

/// Runs background tasks off the UI thread.
pub trait Executor: Send + Sync {
    /// Starts `task`. `name` identifies it in logs and diagnostics. The
    /// executor cancels the task at shutdown if it is still running.
    fn spawn(&self, name: &'static str, task: BoxTask);

    /// Token cancelled when the executor shuts down. Long-running tasks
    /// should derive child tokens from it.
    fn shutdown_token(&self) -> CancellationToken;
}

/// Boxes a future into a [`BoxTask`].
#[cfg(not(target_arch = "wasm32"))]
pub fn boxed<F: Future<Output = ()> + Send + 'static>(f: F) -> BoxTask {
    Box::pin(f)
}

/// Boxes a future into a [`BoxTask`].
#[cfg(target_arch = "wasm32")]
pub fn boxed<F: Future<Output = ()> + 'static>(f: F) -> BoxTask {
    Box::pin(f)
}
