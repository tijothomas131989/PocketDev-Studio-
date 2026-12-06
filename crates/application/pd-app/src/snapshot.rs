//! Immutable state handed to the UI. Snapshots are plain data, so rendering
//! never reaches back into application state.

use pd_core::Timestamp;

/// Everything the UI needs to render, at one point in time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSnapshot {
    /// Increases by one with every published change. Lets the UI ignore
    /// snapshots that arrive out of order.
    pub revision: u64,
    pub self_check: SelfCheckState,
}

impl AppSnapshot {
    pub(crate) fn initial() -> Self {
        Self {
            revision: 0,
            self_check: SelfCheckState::NotRun,
        }
    }
}

/// Lifecycle of the startup self-check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelfCheckState {
    NotRun,
    Running { requested_at: Timestamp },
    Finished(SelfCheckReport),
}

/// Result of one self-check run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfCheckReport {
    pub checks: Vec<CheckResult>,
    pub finished_at: Timestamp,
}

impl SelfCheckReport {
    /// True only if every check passed.
    #[must_use]
    pub fn all_passed(&self) -> bool {
        !self.checks.is_empty() && self.checks.iter().all(|c| c.passed)
    }
}

/// One measured check. `detail` is user-facing and never contains secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub name: &'static str,
    pub passed: bool,
    pub detail: String,
}
