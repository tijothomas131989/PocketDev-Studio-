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
//! - [`catalogue`]: what PocketDev offers to install, pinned (Stage 5).
//! - [`foundation_steps`]: the developer tools set up in a fresh Ubuntu
//!   (Stage 6).
//! - [`GuestFile`]: configuration written into an environment after
//!   unpacking (a root file system's name servers).
//!
//! Pure: no I/O, no clock.

#![forbid(unsafe_code)]

mod artifact;
mod catalogue;
mod foundation;
mod path;
mod progress;
mod registry;

pub use artifact::{
    ArchiveFormat, Artifact, EnvId, GuestFile, InstallRequest, InvalidRequest, Limits,
    MAX_GUEST_FILE, MAX_GUEST_FILES, Sha256,
};
pub use catalogue::{Arch, GUEST_HOSTS, GUEST_RESOLV_CONF, UBUNTU_ID, catalogue, ubuntu};
pub use foundation::{FOUNDATION_PACKAGES, SetupStep, foundation_steps};
pub use path::{MAX_PATH, RelPath, UnsafePath, archive_path, windows_safe};
pub use progress::{IllegalTransition, Phase, Progress, Step};
pub use registry::{EnvRecord, EnvRegistry, REGISTRY_FORMAT, RegistryError};

#[cfg(test)]
mod tests;
