//! # pd-platform-android
//!
//! [`KeystoreVault`]: wraps secrets with an AES-256-GCM key that lives in
//! the Android Keystore and cannot be exported (`FOUNDATION_PLAN` §1.2 #14).
//! Calls go through JNI to the platform's `java.security` / `javax.crypto`
//! APIs; there is no Java code of our own.
//!
//! [`logcat`]: writes log lines to logcat, so `adb logcat` (and the CI
//! emulator run) can see the app's redacted log.
//!
//! [`native_exec`]: finds `nativeLibraryDir`, the only app location Android
//! 10+ lets an app execute programs from (spike S1.1). Pure parsing, so it
//! builds and is tested on every OS.
//!
//! The JNI parts are empty on other operating systems.

pub mod native_exec;

#[cfg(target_os = "android")]
mod keystore;
#[cfg(target_os = "android")]
pub mod logcat;

#[cfg(target_os = "android")]
pub use keystore::KeystoreVault;
