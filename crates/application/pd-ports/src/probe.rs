//! Health probes: self-contained checks that infrastructure adapters offer
//! to the startup self-check (for example the cryptography known-answer
//! tests). The composition root decides which probes exist on a platform.

/// How expensive a probe is to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeCost {
    /// Milliseconds and little memory: runs at every startup.
    Light,
    /// Noticeable time or memory (for example a real key derivation): runs
    /// only when the user asks for a full self-check.
    Heavy,
}

/// The result of one probe. `detail` is user-facing and never holds secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeReport {
    pub passed: bool,
    pub detail: String,
}

use crate::storage::BoxFuture;

/// A check run on a background worker, never on the UI thread.
///
/// `run` is asynchronous so that probes of asynchronous backends (IndexedDB
/// on the web) can do real work; native probes simply finish in one poll.
pub trait HealthProbe: Send + Sync {
    /// Short display name, for example "Cryptography self-test".
    fn name(&self) -> &'static str;

    fn cost(&self) -> ProbeCost {
        ProbeCost::Light
    }

    fn run(&self) -> BoxFuture<'_, ProbeReport>;
}
