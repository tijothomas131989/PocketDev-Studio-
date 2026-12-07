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

use pd_app::{AppCommand, AppController, AppInfo, AppPorts};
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
    let environments = dir.join("environments");
    let proot_tmp = dir.join("proot-tmp");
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
    simulate_insets(&window);
    // Stage 3.5: environments are downloaded, checked and unpacked here.
    controller.attach_installer(Arc::new(pd_installer::LocalInstaller::new(environments)));
    // U5: the Terminal imports scripts from GitHub.
    controller.attach_fetcher(Arc::new(pd_installer::HttpFetch::new()));
    install_from_manifest(&controller);
    attach_dev_proot(&controller, proot_tmp);
    window.run()?;

    // Constitution law 7: cancel and join background work before exiting.
    executor.shutdown(Duration::from_secs(2));
    tracing::info!(target: "pd::app", "exited cleanly");
    Ok(())
}

/// Developer hook: `POCKETDEV_SIMULATE_INSETS="top,bottom"` (logical
/// pixels) draws the window as a phone with system bars over it would, to
/// check the safe area without a device.
fn simulate_insets(window: &pd_ui_slint::ui::AppWindow) {
    let Some(spec) = std::env::var_os("POCKETDEV_SIMULATE_INSETS") else {
        return;
    };
    let parts: Vec<f32> = spec
        .to_string_lossy()
        .split(',')
        .filter_map(|p| p.trim().parse().ok())
        .collect();
    if let [top, bottom] = parts[..] {
        tracing::warn!(target: "pd::ui", "POCKETDEV_SIMULATE_INSETS: top {top}, bottom {bottom}");
        window.set_simulated_inset_top(top);
        window.set_simulated_inset_bottom(bottom);
    } else {
        tracing::warn!(target: "pd::ui", "POCKETDEV_SIMULATE_INSETS: expected \"top,bottom\"");
    }
}

/// Developer hook until the environment catalogue exists (Stage 4):
/// `POCKETDEV_INSTALL_MANIFEST` names a JSON `InstallRequest` to install at
/// startup. Nothing happens without it.
fn install_from_manifest(controller: &AppController) {
    let Some(path) = std::env::var_os("POCKETDEV_INSTALL_MANIFEST").filter(|p| !p.is_empty())
    else {
        return;
    };
    let request = std::fs::read(&path)
        .map_err(|e| e.to_string())
        .and_then(|bytes| {
            serde_json::from_slice::<pd_install::InstallRequest>(&bytes).map_err(|e| e.to_string())
        });
    match request {
        Ok(request) => controller.dispatch(AppCommand::InstallEnvironment(Box::new(request))),
        Err(e) => tracing::warn!(target: "pd::install", "POCKETDEV_INSTALL_MANIFEST: {e}"),
    }
}

/// Developer opt-in (Stage 4): `POCKETDEV_PROOT` names a proot to open
/// installed environments with ("Open terminal" in Diagnostics). The app
/// itself ships proot only on Android: a system proot may be old (Debian's
/// 5.1 leaks host file metadata through `statx`), so it is never picked up
/// on its own.
fn attach_dev_proot(controller: &AppController, tmp_dir: PathBuf) {
    let Some(program) = std::env::var_os("POCKETDEV_PROOT").filter(|p| !p.is_empty()) else {
        return;
    };
    let config = pd_exec::ProotConfig {
        program: program.into(),
        loader: None,
        loader32: None,
        library_dir: None,
        tmp_dir,
        features: pd_exec::ProotFeatures::default(),
    }
    .detect_features();
    match config {
        Ok(config) => {
            tracing::warn!(
                target: "pd::proot",
                "POCKETDEV_PROOT: developer proot {}",
                config.program.display()
            );
            controller.attach_guests(Arc::new(pd_exec::ProotLauncher::new(config)));
        }
        Err(e) => tracing::warn!(target: "pd::proot", "POCKETDEV_PROOT: {e}"),
    }
}
