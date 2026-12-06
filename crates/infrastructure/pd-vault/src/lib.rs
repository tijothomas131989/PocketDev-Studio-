//! # pd-vault
//!
//! Database keys at rest (`FOUNDATION_PLAN` §1.2 #14, milestone 0.7). A random
//! 256-bit key is generated once, wrapped by a [`VaultPort`] (the OS key
//! store) and only the wrapped blob is written to disk ([`key_file`]).
//!
//! Vaults:
//! - [`KekVault`]: wraps with AES-256-GCM under a key-encryption key (KEK)
//!   held by a [`KekStore`]. [`FileKekStore`] keeps the KEK in a file
//!   (Linux development and CI only); the Apple Keychain store lives in
//!   `pd-platform-apple` ([`KeychainKekStore`] adapts it, on Apple targets).
//! - Windows DPAPI and the Android Keystore wrap inside the OS; they
//!   implement [`VaultPort`] directly in their platform crates.
//!
//! [`VaultPort`]: pd_ports::VaultPort
#![forbid(unsafe_code)]

mod kek;
pub mod key_file;
#[cfg(target_vendor = "apple")]
mod keychain;

pub use kek::{FileKekStore, KEK_FILE, KekStore, KekVault};
pub use key_file::{KEY_FILE, KeyFileError, load_or_create_key};
#[cfg(target_vendor = "apple")]
pub use keychain::KeychainKekStore;

use std::path::Path;
use std::sync::Arc;

use pd_ports::VaultPort;

/// The vault for the platform this binary runs on:
///
/// | Platform | Vault |
/// |---|---|
/// | Windows | DPAPI (current user) |
/// | macOS, iOS, iPadOS | AES-GCM under a KEK in the Keychain |
/// | Android | Android Keystore (non-exportable AES key) |
/// | Linux and others | AES-GCM under a KEK file in `data_dir` (development only) |
///
/// The web build stores data differently (`pd-platform-web`) and has no
/// `VaultPort`.
#[cfg_attr(
    any(windows, target_vendor = "apple", target_os = "android"),
    allow(unused_variables) // `data_dir` is used by the file fallback only
)]
pub fn platform_vault(data_dir: &Path) -> Arc<dyn VaultPort> {
    #[cfg(windows)]
    return Arc::new(pd_platform_windows::DpapiVault);
    #[cfg(target_vendor = "apple")]
    return Arc::new(KekVault::new(KeychainKekStore));
    #[cfg(target_os = "android")]
    return Arc::new(pd_platform_android::KeystoreVault);
    #[cfg(not(any(windows, target_vendor = "apple", target_os = "android")))]
    return Arc::new(KekVault::new(FileKekStore::new(data_dir)));
}
