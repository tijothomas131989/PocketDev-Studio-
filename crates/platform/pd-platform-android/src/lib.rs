//! # pd-platform-android
//!
//! [`KeystoreVault`]: wraps secrets with an AES-256-GCM key that lives in
//! the Android Keystore and cannot be exported (`FOUNDATION_PLAN` §1.2 #14).
//! Calls go through JNI to the platform's `java.security` / `javax.crypto`
//! APIs; there is no Java code of our own.
//!
//! Empty on other operating systems.

#[cfg(target_os = "android")]
mod keystore;

#[cfg(target_os = "android")]
pub use keystore::KeystoreVault;
