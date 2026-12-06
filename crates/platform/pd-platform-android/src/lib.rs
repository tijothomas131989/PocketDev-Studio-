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
//! Empty on other operating systems.

#[cfg(target_os = "android")]
mod keystore;
#[cfg(target_os = "android")]
pub mod logcat;

#[cfg(target_os = "android")]
pub use keystore::KeystoreVault;
