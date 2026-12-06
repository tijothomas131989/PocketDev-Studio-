//! Vault port: protects small secrets (database keys) with the operating
//! system's key store, so the secret itself never rests on disk in clear.
//!
//! Key wrapping (`FOUNDATION_PLAN` §1.2 #14): Android Keystore keys cannot be
//! exported, but SQLCipher needs raw key bytes. So a random data key is
//! generated, *wrapped* (encrypted) by a key the OS holds, and only the
//! wrapped blob is stored. Every platform implements the same two calls.

use std::fmt;

use zeroize::Zeroizing;

/// What actually protects wrapped secrets. Shown in Diagnostics; adapters
/// report the weakest guarantee they are sure of, never a hoped-for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultProtection {
    /// A key held by the OS key store that apps cannot export (Android
    /// Keystore, Apple Keychain). It may also be hardware-backed; that is
    /// not claimed until a device check proves it.
    OsKeyStore,
    /// Bound to the signed-in OS user account (Windows DPAPI).
    UserAccount,
    /// A key file protected only by file permissions (Linux development and
    /// CI builds, which have no OS key store). Not a product configuration.
    SoftwareFile,
}

impl VaultProtection {
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::OsKeyStore => "key held by the OS key store",
            Self::UserAccount => "bound to your OS user account",
            Self::SoftwareFile => "key file protected by file permissions only",
        }
    }
}

/// Which backend a vault uses and how strong it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VaultInfo {
    /// For example "Android Keystore" or "Windows DPAPI".
    pub backend: &'static str,
    pub protection: VaultProtection,
}

/// Why a vault operation failed. Messages never contain secret material.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VaultError {
    /// The OS key store cannot be used here (missing, locked, not permitted).
    #[error("the key store is unavailable: {0}")]
    Unavailable(String),
    /// The wrapped blob is damaged, was made for another purpose, or its
    /// wrapping key is gone (for example after an OS reinstall).
    #[error("the wrapped key cannot be unwrapped: {0}")]
    CannotUnwrap(String),
    /// Any other failure reported by the backend.
    #[error("key store error: {0}")]
    Backend(String),
}

/// Wraps and unwraps small secrets with a key the OS protects. Calls may
/// block (key store IPC, JNI): run them on a background worker.
pub trait VaultPort: Send + Sync {
    fn info(&self) -> VaultInfo;

    /// Encrypts `secret` for `purpose` (for example "database"). The result
    /// is safe to store anywhere; only this vault on this device and account
    /// can unwrap it, and only for the same purpose.
    fn wrap(&self, purpose: &str, secret: &[u8]) -> Result<Vec<u8>, VaultError>;

    /// Reverses [`VaultPort::wrap`]. The returned bytes are wiped on drop.
    fn unwrap(&self, purpose: &str, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, VaultError>;
}

impl fmt::Display for VaultInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.backend, self.protection.description())
    }
}
