//! PocketDev Studio — desktop composition root (Windows, macOS, Linux).
//!
//! The only place where concrete adapters are wired to ports and the UI. Kept
//! deliberately thin: no business logic lives here.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use pd_app::{AppController, AppInfo, AppPorts};
use pd_crypto::{KdfParams, KdfTimingProbe, KnownAnswerProbe};
use pd_observability::ObservabilityConfig;
use pd_ports::Clock;
use pd_runtime_exec::{SystemClock, TokioExecutor};
use pd_storage::{FolderExporter, StorageProbe};
use slint::ComponentHandle as _;

/// Where the database and its wrapped key live. `POCKETDEV_DATA_DIR`
/// overrides it (tests, portable installs); otherwise the per-user,
/// non-roaming application data folder of the OS.
fn data_dir() -> PathBuf {
    let env = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = env("POCKETDEV_DATA_DIR") {
        return dir;
    }
    let base = if cfg!(windows) {
        env("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library").join("Application Support"))
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local").join("share")))
    };
    base.unwrap_or_else(|| PathBuf::from("."))
        .join("PocketDev Studio")
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let logs = pd_observability::init(ObservabilityConfig::default(), Arc::clone(&clock))?;
    let executor = Arc::new(TokioExecutor::new()?);
    // Opened on first use, on a worker (the startup self-check opens it).
    let dir = data_dir();
    let vault = pd_vault::platform_vault(&dir);
    // Reports go to Downloads when there is one, else next to the data.
    let exporter = Arc::new(FolderExporter::downloads_or(dir.join("reports")));
    let store = Arc::new(pd_storage::open_app_store(dir, vault));

    let (window, controller) = pd_ui_slint::launch(|ui| {
        AppController::new(AppPorts {
            executor: executor.clone(),
            clock,
            logs,
            sink: ui.sink,
            clipboard: ui.clipboard,
            exporter,
            store: store.clone(),
            app: AppInfo {
                version: env!("CARGO_PKG_VERSION"),
                platform: pd_core::Platform::current(),
            },
            probes: vec![
                Arc::new(KnownAnswerProbe),
                Arc::new(KdfTimingProbe {
                    params: KdfParams::DESKTOP,
                    profile: "desktop",
                }),
                Arc::new(StorageProbe { store }),
            ],
        })
    })?;
    // The workspace terminal runs the user's shell ($SHELL, or %COMSPEC%);
    // the Runtime Manager scans the same environment.
    let env: Arc<dyn pd_ports::ExecutionEnvironment> =
        Arc::new(pd_exec::LocalEnvironment::new(pd_pty::NativePty::default()));
    controller.attach_environment(env.clone());
    pd_ui_slint::attach_terminal(env);
    window.run()?;

    // Constitution law 7: cancel and join background work before exiting.
    executor.shutdown(Duration::from_secs(2));
    tracing::info!(target: "pd::app", "exited cleanly");
    Ok(())
}
