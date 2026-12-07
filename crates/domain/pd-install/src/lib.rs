//! # pd-install — the installer's rules (domain layer)
//!
//! Everything PocketDev installs (the PRoot Ubuntu root filesystem in
//! Stage 4, toolchains in Stage 9) goes through **one** installer and
//! **one** state machine, so no installer drifts into its own half-broken
//! logic (`docs/FOUNDATION_PLAN.md`, Stage 3.5). This crate holds the rules; the
//! infrastructure crate `pd-installer` does the downloading and unpacking.
//!
//! - [`EnvId`]: a safe identifier, also used as a directory name.
//! - [`Sha256`]: the digest an artifact must have. Nothing is installed
//!   unless the downloaded bytes match it.
//! - [`Artifact`] and [`InstallRequest`]: what to fetch and how to unpack it.
//! - [`archive_path`]: whether an archive entry may be written, and where.
//!   Absolute paths, `..`, and anything else that could land outside the
//!   destination are refused.
//! - [`Progress`]: the state machine. Steps happen in one order only;
//!   anything else is a bug and is refused.
//! - [`EnvRegistry`]: what is installed, persisted by the application.
//!
//! Pure: no I/O, no clock.

#![forbid(unsafe_code)]

mod artifact;
mod path;
mod progress;
mod registry;

pub use artifact::{
    ArchiveFormat, Artifact, EnvId, InstallRequest, InvalidRequest, Limits, Sha256,
};
pub use path::{MAX_PATH, RelPath, UnsafePath, archive_path, windows_safe};
pub use progress::{IllegalTransition, Phase, Progress, Step};
pub use registry::{EnvRecord, EnvRegistry, REGISTRY_FORMAT, RegistryError};

#[cfg(test)]
mod tests;
