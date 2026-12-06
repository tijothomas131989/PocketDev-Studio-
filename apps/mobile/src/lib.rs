//! PocketDev Studio — mobile composition root.
//!
//! - **Android:** the NativeActivity loads `libpocketdev_mobile.so` and calls
//!   [`android_main`].
//! - **iOS/iPadOS:** the `pocketdev-ios` binary calls [`run`].

use std::sync::Arc;
use std::time::Duration;

use pd_app::{AppController, AppPorts};
use pd_crypto::{KdfParams, KdfTimingProbe, KnownAnswerProbe};
use pd_observability::ObservabilityConfig;
use pd_ports::Clock;
use pd_runtime_exec::{SystemClock, TokioExecutor};
use slint::ComponentHandle as _;

/// Wires adapters, shows the window and runs the event loop until exit.
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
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
                // Tap "Run self-check again" on a real phone to measure it.
                Arc::new(KdfTimingProbe {
                    params: KdfParams::MOBILE,
                    profile: "mobile",
                }),
            ],
        })
    })?;
    window.run()?;
    executor.shutdown(Duration::from_secs(2));
    Ok(())
}

/// Android entry point, called by `android-activity` on its own thread.
#[cfg(target_os = "android")]
// SAFETY: `no_mangle` exports the symbol the NativeActivity glue looks up. The
// signature matches android-activity's expected `fn(AndroidApp)`, and no other
// symbol in this library is named `android_main`.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    if slint::android::init(app).is_ok() {
        if let Err(e) = run() {
            // Logged through the redacting ring; logcat output arrives with
            // the Android platform crate.
            tracing::error!(target: "pd::app", "startup failed: {e}");
        }
    }
}
