//! Tokio-backed executor for Windows, macOS, Linux, Android and iOS.

use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use pd_core::{ErrorKind, PdError, PdResult};
use pd_ports::{BoxTask, CancellationToken, Executor, Outcome, with_cancellation};
use tokio::runtime::{Builder, Runtime};

/// Runs tasks on a dedicated multi-threaded Tokio runtime.
///
/// Call [`TokioExecutor::shutdown`] when the UI event loop exits: it cancels
/// every task through the shutdown token, then waits up to the timeout for
/// worker threads to finish (Constitution law 7). Dropping the executor does
/// the same with a short timeout.
pub struct TokioExecutor {
    runtime: Mutex<Option<Runtime>>,
    shutdown: CancellationToken,
}

impl fmt::Debug for TokioExecutor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokioExecutor")
            .field(
                "runtime",
                &if self.lock().is_some() {
                    "running"
                } else {
                    "stopped"
                },
            )
            .field("shutdown", &self.shutdown.is_cancelled())
            .finish()
    }
}

impl TokioExecutor {
    /// Starts the runtime with 2–4 worker threads named `pd-worker`.
    pub fn new() -> PdResult<Self> {
        let cores = std::thread::available_parallelism().map_or(2, std::num::NonZero::get);
        let runtime = Builder::new_multi_thread()
            .worker_threads(cores.clamp(2, 4))
            .thread_name("pd-worker")
            .enable_time()
            .build()
            .map_err(|e| {
                PdError::new(
                    ErrorKind::Unavailable,
                    format!("cannot start worker runtime: {e}"),
                )
            })?;
        Ok(Self {
            runtime: Mutex::new(Some(runtime)),
            shutdown: CancellationToken::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Option<Runtime>> {
        // Only `take()` happens under this lock; a poisoned lock is still valid.
        self.runtime.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Cancels all tasks and stops the worker threads, waiting at most
    /// `timeout`. Safe to call more than once.
    pub fn shutdown(&self, timeout: Duration) {
        self.shutdown.cancel();
        let runtime = self.lock().take();
        if let Some(rt) = runtime {
            rt.shutdown_timeout(timeout);
            tracing::debug!(target: "pd::exec", "worker runtime stopped");
        }
    }
}

impl Executor for TokioExecutor {
    fn spawn(&self, name: &'static str, task: BoxTask) {
        let token = self.shutdown.clone();
        let guard = self.lock();
        let Some(rt) = guard.as_ref() else {
            tracing::warn!(target: "pd::exec", task = name, "spawn after shutdown ignored");
            return;
        };
        rt.spawn(async move {
            if with_cancellation(task, &token).await == Outcome::Cancelled {
                tracing::debug!(target: "pd::exec", task = name, "task cancelled");
            }
        });
    }

    fn shutdown_token(&self) -> CancellationToken {
        self.shutdown.clone()
    }
}

impl Drop for TokioExecutor {
    fn drop(&mut self) {
        self.shutdown(Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::time::Instant;

    use pd_ports::boxed;

    use super::*;

    #[test]
    fn slow_task_never_blocks_the_caller() -> PdResult<()> {
        let exec = TokioExecutor::new()?;
        let (tx, rx) = mpsc::channel();
        let caller = std::thread::current().id();
        let started = Instant::now();
        exec.spawn(
            "slow",
            boxed(async move {
                tokio::time::sleep(Duration::from_millis(300)).await;
                let _ = tx.send(std::thread::current().id());
            }),
        );
        // spawn() returns immediately even though the task takes 300 ms.
        assert!(
            started.elapsed() < Duration::from_millis(50),
            "spawn blocked the caller"
        );
        let worker = rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| PdError::internal("task did not finish"))?;
        assert_ne!(worker, caller, "task ran on the caller's thread");
        Ok(())
    }

    #[test]
    fn shutdown_cancels_long_running_tasks_promptly() -> PdResult<()> {
        let exec = Arc::new(TokioExecutor::new()?);
        let token = exec.shutdown_token();
        for _ in 0..8 {
            exec.spawn("forever", boxed(std::future::pending()));
        }
        let started = Instant::now();
        exec.shutdown(Duration::from_secs(2));
        assert!(token.is_cancelled());
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "shutdown waited for pending tasks"
        );
        // Spawning after shutdown is a logged no-op, not a panic.
        exec.spawn("late", boxed(async {}));
        exec.shutdown(Duration::from_secs(1)); // idempotent
        Ok(())
    }
}
