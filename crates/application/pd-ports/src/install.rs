//! The installer port: download, verify, unpack and commit one environment
//! (see `pd-install` for the rules and the state machine).
//!
//! Native builds implement it with `pd-installer`. The web has no file
//! system to install into: it uses the gateway's environment instead.

use std::sync::Arc;

use pd_install::{EnvId, EnvRecord, InstallRequest, InvalidRequest, Phase, Step};

use crate::{BoxFuture, CancellationToken, ExecutionEnvironment};

/// Receives every phase change of one installation, from a worker thread.
pub type ProgressSink = Arc<dyn Fn(&Phase) + Send + Sync>;

/// A finished installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The environment's directory (absolute).
    pub path: String,
    pub download_bytes: u64,
    pub unpacked_bytes: u64,
    pub entries: u64,
    /// Archive entries that cannot exist here and were left out (device
    /// files; symbolic links on Windows).
    pub skipped: u64,
}

/// Why an installation did not finish.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InstallError {
    #[error(transparent)]
    Invalid(#[from] InvalidRequest),
    #[error("{step} failed: {reason}")]
    Failed {
        step: Step,
        reason: String,
        /// Nothing of this attempt is left installed. A download that
        /// broke off is kept, to resume next time.
        rolled_back: bool,
    },
    #[error("cancelled during {step}")]
    Cancelled { step: Step },
    #[error("this environment is already being installed or removed: {0}")]
    Busy(EnvId),
    #[error("installing is not supported here: {0}")]
    Unsupported(String),
}

/// Installs and removes environments.
pub trait Installer: Send + Sync {
    /// Installs `request`, replacing any installed version only once the
    /// new one is complete. On failure the previous version stays.
    fn install(
        &self,
        request: InstallRequest,
        progress: ProgressSink,
        cancel: CancellationToken,
    ) -> BoxFuture<'static, Result<Installed, InstallError>>;

    /// Removes an installed environment. Removing one that is not there is
    /// not an error.
    fn remove(&self, id: EnvId) -> BoxFuture<'static, Result<(), InstallError>>;
}

/// Opens an installed environment as a place to run programs: a root file
/// system through proot (Stage 4). Only where a proot the app ships is
/// available (Android); never on iOS or the web.
pub trait GuestLauncher: Send + Sync {
    /// The environment for `record`, ready for terminals and commands.
    ///
    /// # Errors
    /// Why it cannot run here (not a root file system, say), for the user.
    fn open(&self, record: &EnvRecord) -> Result<Arc<dyn ExecutionEnvironment>, String>;
}
