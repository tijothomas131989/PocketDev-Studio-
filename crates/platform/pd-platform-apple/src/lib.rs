//! # pd-platform-apple
//!
//! Keychain storage for small secrets on macOS, iOS and iPadOS. `pd-vault`
//! keeps its key-encryption key here (`KeychainKekStore`).
//!
//! Items are generic passwords that never sync to iCloud. On iOS and iPadOS
//! they are readable after the first unlock following a reboot and never
//! leave the device (`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`), so
//! background work can open the database. On macOS they live in the login
//! keychain, which is unlocked with the user's session; per-item access
//! control there needs a signed app with keychain entitlements (later, with
//! distribution signing).
//!
//! Empty on other operating systems.

#[cfg(target_vendor = "apple")]
mod keychain;

#[cfg(target_vendor = "apple")]
pub use keychain::{delete_secret, load_or_create_secret};
