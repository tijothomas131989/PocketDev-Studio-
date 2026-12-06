//! Immutable state handed to the UI. Snapshots are plain data, so rendering
//! never reaches back into application state.

use pd_core::{Route, Timestamp};
use pd_theme_model::Appearance;

/// Everything the UI needs to render, at one point in time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSnapshot {
    /// Increases by one with every published change. Lets the UI ignore
    /// snapshots that arrive out of order.
    pub revision: u64,
    pub self_check: SelfCheckState,
    /// The active theme family and Light/Dark mode.
    pub appearance: Appearance,
    /// Replace animations with instant changes (accessibility setting).
    pub reduced_motion: bool,
    /// The current top-level destination (the single navigation model:
    /// bottom bar, rail and drawer all show and change this one value).
    pub route: Route,
}

impl AppSnapshot {
    pub(crate) fn initial() -> Self {
        Self {
            revision: 0,
            self_check: SelfCheckState::NotRun,
            appearance: Appearance::default(),
            reduced_motion: false,
            route: Route::Home,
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
