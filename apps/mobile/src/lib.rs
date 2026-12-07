//! PocketDev Studio — mobile composition root.
//!
//! - **Android:** the NativeActivity loads `libpocketdev_mobile.so` and calls
//!   [`android_main`].
//! - **iOS/iPadOS:** the `pocketdev-ios` binary calls [`run`].

#[cfg(all(target_os = "android", feature = "spikes"))]
mod proot_check;
#[cfg(feature = "spikes")]
pub mod spike_exec;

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

/// The app's private data folder on iOS/iPadOS (inside the app sandbox),
/// and on other targets the CI checks build for.
pub fn default_data_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
        .join("Library")
        .join("Application Support")
        .join("PocketDev Studio")
}

/// Wires adapters, shows the window and runs the event loop until exit.
/// `data_dir` holds the encrypted database and its wrapped key.
pub fn run(data_dir: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let logs = pd_observability::init(ObservabilityConfig::default(), Arc::clone(&clock))?;
    #[cfg(all(target_os = "android", feature = "spikes"))]
    start_spikes(&data_dir);
    let executor = Arc::new(TokioExecutor::new()?);
    // Opened on first use, on a worker (the startup self-check opens it).
    let vault = pd_vault::platform_vault(&data_dir);
    // The app's private folder: "Copy report" is how a report leaves a
    // phone today; a share sheet comes with a later stage.
    let exporter = Arc::new(FolderExporter::new(data_dir.join("reports")));
    #[cfg(target_os = "android")]
    let home = data_dir.join("home");
    #[cfg(target_os = "android")]
    let environments = data_dir.join("environments");
    #[cfg(target_os = "android")]
    let proot_tmp = data_dir.join("proot-tmp");
    // U5: where the system's file picker leaves a chosen script.
    #[cfg(target_os = "android")]
    let picked = data_dir.join("picked");
    #[cfg(all(target_os = "android", feature = "spikes"))]
    let check_dir = data_dir.clone();
    let store = Arc::new(pd_storage::open_app_store(data_dir, vault));

    // U2: the first-run permissions and the foreground service that keeps
    // installs and terminals running in the background.
    #[cfg(target_os = "android")]
    let device = {
        pd_platform_android::log_last_exit();
        Arc::new(pd_platform_android::AndroidDevice::new(
            ACTIVITY.load(std::sync::atomic::Ordering::Acquire),
        ))
    };
    #[cfg_attr(not(target_os = "android"), allow(unused_variables))]
    let (window, controller) = pd_ui_slint::launch(|ui| {
        let controller = AppController::new(AppPorts {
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
                // Tap "Run self-check again" on a real phone to measure it.
                Arc::new(KdfTimingProbe {
                    params: KdfParams::MOBILE,
                    profile: "mobile",
                }),
                Arc::new(StorageProbe { store }),
            ],
        });
        // Before the saved settings are read, so a first run is not
        // skipped as having nothing to ask.
        #[cfg(target_os = "android")]
        controller.attach_device(device.clone(), device.clone());
        controller
    })?;
    // Back on Home sends the app to the background instead of closing it.
    #[cfg(target_os = "android")]
    {
        // U5: haptics, keeping the screen on, and the file picker.
        pd_ui_slint::attach_terminal_device(device.clone(), picked);
        controller.attach_fetcher(Arc::new(pd_installer::HttpFetch::new()));
        window.on_minimize_app(move || device.move_to_back());
    }
    // Android: the system shell, running from the app's own folder (Stage
    // 1.3). The Ubuntu rootfs through proot comes with Stage 4. iOS has no
    // local terminal; the workspace keeps its demo there.
    #[cfg(target_os = "android")]
    {
        if let Err(e) = std::fs::create_dir_all(&home) {
            tracing::warn!(target: "pd::terminal", "home folder: {e}");
        }
        let env: Arc<dyn pd_ports::ExecutionEnvironment> =
            Arc::new(pd_exec::LocalEnvironment::new(pd_pty::NativePty {
                shell: Some("/system/bin/sh".into()),
                home: Some(home.to_string_lossy().into_owned()),
            }));
        controller.attach_environment(env.clone());
        pd_ui_slint::attach_terminal(env);
        // Stage 3.5: environments install into the app's private folder.
        // iOS cannot run what it downloads, so it has no installer.
        controller.attach_installer(Arc::new(pd_installer::LocalInstaller::new(environments)));
        // Stage 4.3: installed root file systems run through the proot this
        // APK ships (built from pinned sources).
        let guests = android_proot(proot_tmp);
        if let Some(launcher) = &guests {
            controller.attach_guests(launcher.clone());
        }
        #[cfg(feature = "spikes")]
        std::thread::spawn(move || proot_check::run_if_requested(&check_dir, guests));
    }
    window.run()?;
    executor.shutdown(Duration::from_secs(2));
    Ok(())
}

/// The proot packaged in `nativeLibraryDir`, as a launcher for installed
/// environments; `None` (and why, in the log) when this APK has none.
#[cfg(target_os = "android")]
fn android_proot(tmp_dir: PathBuf) -> Option<Arc<dyn pd_ports::GuestLauncher>> {
    let native =
        match pd_platform_android::native_exec::native_library_dir("libpocketdev_mobile.so") {
            Ok(dir) => dir,
            Err(e) => {
                tracing::warn!(target: "pd::proot", "no native library folder: {e}");
                return None;
            }
        };
    let program = native.join("libproot.so");
    if !program.is_file() {
        tracing::info!(target: "pd::proot", "this APK has no proot: installed environments cannot run here");
        return None;
    }
    let config = pd_exec::ProotConfig {
        program,
        loader: Some(native.join("libproot-loader.so")),
        loader32: None,
        // talloc is linked into proot.
        library_dir: None,
        tmp_dir,
        features: pd_exec::ProotFeatures::default(),
    }
    .detect_features();
    match config {
        Ok(config) => Some(Arc::new(pd_exec::ProotLauncher::new(config))),
        Err(e) => {
            tracing::warn!(target: "pd::proot", "proot does not start: {e}");
            None
        }
    }
}

/// Spike S1.1 (feature `spikes`, CI builds only): runs the exec experiments
/// on their own thread when `debug.pocketdev.spike` asks for them.
#[cfg(all(target_os = "android", feature = "spikes"))]
fn start_spikes(data_dir: &std::path::Path) {
    let data_dir = data_dir.to_path_buf();
    std::thread::spawn(move || {
        let work_dir = data_dir.join("spike-exec");
        if !spike_exec::requested(&data_dir) {
            return;
        }
        match pd_platform_android::native_exec::native_library_dir("libpocketdev_mobile.so") {
            Ok(native_dir) => {
                let paths = spike_exec::SpikePaths {
                    native_dir,
                    work_dir,
                };
                tracing::info!(target: "pd::spike", "{}", spike_exec::context_line(&paths));
                for outcome in spike_exec::run_all(&paths) {
                    tracing::info!(target: "pd::spike", "{}", outcome.line());
                }
            }
            Err(e) => tracing::warn!(target: "pd::spike", "spike exec: no native dir: {e}"),
        }
        tracing::info!(target: "pd::spike", "spike exec: done");
    });
}

/// The `NativeActivity` (`AndroidApp::activity_as_ptr`), for the system
/// dialogs the first run opens. Set by `android_main` before `run`.
#[cfg(target_os = "android")]
static ACTIVITY: std::sync::atomic::AtomicPtr<std::ffi::c_void> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

/// Android entry point, called by `android-activity` on its own thread.
#[cfg(target_os = "android")]
// SAFETY: `no_mangle` exports the symbol the NativeActivity glue looks up. The
// signature matches android-activity's expected `fn(AndroidApp)`, and no other
// symbol in this library is named `android_main`.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    // The app's internal storage (/data/data/<package>/files): private to
    // the app and removed on uninstall.
    // Always set on real devices; if not, storage reports the failure in
    // Diagnostics instead of guessing a shared location.
    let data_dir = app.internal_data_path().unwrap_or_else(default_data_dir);
    ACTIVITY.store(app.activity_as_ptr(), std::sync::atomic::Ordering::Release);
    if slint::android::init(app).is_ok() {
        if let Err(e) = run(data_dir) {
            // Logged through the redacting ring; logcat output arrives with
            // the Android platform crate.
            tracing::error!(target: "pd::app", "startup failed: {e}");
        }
    }
    // The activity is gone (its event loop ended). Android may keep this
    // process and start the activity in it again, but Slint and the app's
    // services start once per process: end it, so the next launch starts
    // fresh instead of hanging on a blank screen.
    std::process::exit(0);
}
