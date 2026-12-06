//! # pd-platform-windows
//!
//! [`DpapiVault`]: wraps secrets with the Windows Data Protection API
//! (`CryptProtectData`). Windows derives the wrapping key from the signed-in
//! user's credentials, so a wrapped blob opens only for that user on that
//! machine (and for that user's roaming profile, by design of DPAPI).
//!
//! Empty on other operating systems.

#[cfg(windows)]
mod dpapi;

#[cfg(windows)]
pub use dpapi::DpapiVault;
