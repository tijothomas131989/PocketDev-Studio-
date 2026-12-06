//! PocketDev Studio — desktop composition root (Windows, macOS, Linux).
//!
//! The only place where concrete adapters are wired to ports and the UI. Kept
//! deliberately thin: no business logic lives here.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use std::sync::Arc;
use std::time::Duration;

use pd_app::{AppController, AppPorts};
use pd_crypto::{KdfParams, KdfTimingProbe, KnownAnswerProbe};
use pd_observability::ObservabilityConfig;
use pd_ports::Clock;
use pd_runtime_exec::{SystemClock, TokioExecutor};
use slint::ComponentHandle as _;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let logs = pd_observability::init(ObservabilityConfig::default(), Arc::clone(&clock))?;
    let executor = Arc::new(TokioExecutor::new()?);

    let (window, _controller) = pd_ui_slint::launch(|sink| {
        AppController::new(AppPorts {
            executor: executor.clone(),
            clock,
            logs,
            sink,
            probes: vec![
                Arc::new(KnownAnswerProbe),
                Arc::new(KdfTimingProbe {
                    params: KdfParams::DESKTOP,
                    profile: "desktop",
                }),
            ],
        })
    })?;
    window.run()?;

    // Constitution law 7: cancel and join background work before exiting.
    executor.shutdown(Duration::from_secs(2));
    tracing::info!(target: "pd::app", "exited cleanly");
    Ok(())
}
