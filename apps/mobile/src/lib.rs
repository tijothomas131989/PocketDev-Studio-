//! PocketDev Studio — mobile composition root.
//!
//! - **Android:** the NativeActivity loads `libpocketdev_mobile.so` and calls
//!   [`android_main`].
//! - **iOS/iPadOS:** the `pocketdev-ios` binary calls [`run`].

use slint::ComponentHandle as _;

/// Creates the shell window and runs the event loop until the app exits.
pub fn run() -> Result<(), slint::PlatformError> {
    pd_ui_slint::launch()?.run()
}

/// Android entry point, called by `android-activity` on its own thread.
#[cfg(target_os = "android")]
// SAFETY: `no_mangle` exports the symbol the NativeActivity glue looks up. The
// signature matches android-activity's expected `fn(AndroidApp)`, and no other
// symbol in this library is named `android_main`.
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    // Errors cannot be shown before the UI exists. Structured logging to
    // logcat arrives with the observability layer in milestone 0.3.
    if slint::android::init(app).is_ok() {
        let _ = run();
    }
}
