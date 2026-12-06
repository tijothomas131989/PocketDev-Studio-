//! Browser executor: tasks run on the page's event loop via `spawn_local`.

use pd_ports::{BoxTask, CancellationToken, Executor, with_cancellation};

/// Executor for WebAssembly builds.
#[derive(Debug, Default)]
pub struct WasmExecutor {
    shutdown: CancellationToken,
}

impl WasmExecutor {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels every running task (page unload or app reset).
    pub fn shutdown(&self) {
        self.shutdown.cancel();
    }
}

impl Executor for WasmExecutor {
    fn spawn(&self, _name: &'static str, task: BoxTask) {
        let token = self.shutdown.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let _ = with_cancellation(task, &token).await;
        });
    }

    fn shutdown_token(&self) -> CancellationToken {
        self.shutdown.clone()
    }
}
