//! Self-check presenter and the Slint snapshot sink.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use pd_app::{AppSnapshot, SelfCheckState};
use pd_ports::SnapshotSink;
use slint::{ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, CheckRow};

/// One rendered check row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckItem {
    pub name: String,
    pub detail: String,
    pub passed: bool,
}

/// What the self-check panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfCheckViewModel {
    pub status: String,
    pub running: bool,
    pub checks: Vec<CheckItem>,
}

impl SelfCheckViewModel {
    /// Presenter: pure function of the snapshot.
    #[must_use]
    pub fn present(snapshot: &AppSnapshot) -> Self {
        match &snapshot.self_check {
            SelfCheckState::NotRun => Self {
                status: "Not run yet".into(),
                running: false,
                checks: Vec::new(),
            },
            SelfCheckState::Running { .. } => Self {
                status: "Running checks…".into(),
                running: true,
                checks: Vec::new(),
            },
            SelfCheckState::Finished(report) => {
                let total = report.checks.len();
                let failed = report.checks.iter().filter(|c| !c.passed).count();
                let status = if failed == 0 {
                    format!("All {total} checks passed")
                } else {
                    format!("{failed} of {total} checks failed")
                };
                Self {
                    status,
                    running: false,
                    checks: report
                        .checks
                        .iter()
                        .map(|c| CheckItem {
                            name: c.name.to_owned(),
                            detail: c.detail.clone(),
                            passed: c.passed,
                        })
                        .collect(),
                }
            }
        }
    }

    pub(crate) fn apply(&self, window: &AppWindow) {
        window.set_self_check_status(SharedString::from(self.status.as_str()));
        window.set_self_check_running(self.running);
        let rows: Vec<CheckRow> = self
            .checks
            .iter()
            .map(|c| CheckRow {
                name: SharedString::from(c.name.as_str()),
                detail: SharedString::from(c.detail.as_str()),
                passed: c.passed,
            })
            .collect();
        window.set_checks(ModelRc::new(VecModel::from(rows)));
    }
}

/// Delivers snapshots from worker threads to the Slint UI thread.
///
/// The view model is computed on the publishing thread, so the UI thread only
/// copies values into properties. Out-of-order snapshots (lower revision than
/// one already shown) are dropped.
pub(crate) struct SlintSnapshotSink {
    window: slint::Weak<AppWindow>,
    shown_revision: Arc<AtomicU64>,
}

impl SlintSnapshotSink {
    pub(crate) fn new(window: slint::Weak<AppWindow>) -> Self {
        Self {
            window,
            shown_revision: Arc::new(AtomicU64::new(0)),
        }
    }
}

impl SnapshotSink<AppSnapshot> for SlintSnapshotSink {
    fn publish(&self, snapshot: AppSnapshot) {
        let vm = SelfCheckViewModel::present(&snapshot);
        let revision = snapshot.revision;
        let shown = Arc::clone(&self.shown_revision);
        let window = self.window.clone();
        let posted = slint::invoke_from_event_loop(move || {
            // Accept only newer snapshots (UI thread is the single writer).
            if shown.fetch_max(revision, Ordering::AcqRel) >= revision {
                return;
            }
            if let Some(w) = window.upgrade() {
                vm.apply(&w);
            }
        });
        if posted.is_err() {
            tracing::debug!(target: "pd::ui", "UI event loop gone; snapshot {revision} dropped");
        }
    }
}

#[cfg(test)]
mod tests {
    use pd_app::{CheckResult, SelfCheckReport};
    use pd_core::Timestamp;

    use super::*;

    fn snapshot(state: SelfCheckState) -> AppSnapshot {
        AppSnapshot {
            revision: 1,
            self_check: state,
        }
    }

    fn check(name: &'static str, passed: bool) -> CheckResult {
        CheckResult {
            name,
            passed,
            detail: "d".into(),
        }
    }

    #[test]
    fn running_shows_spinner_and_no_rows() {
        let vm = SelfCheckViewModel::present(&snapshot(SelfCheckState::Running {
            requested_at: Timestamp::EPOCH,
        }));
        assert!(vm.running);
        assert!(vm.checks.is_empty());
    }

    #[test]
    fn finished_summarises_failures_honestly() {
        let report = SelfCheckReport {
            checks: vec![check("a", true), check("b", false), check("c", true)],
            finished_at: Timestamp::EPOCH,
        };
        let vm = SelfCheckViewModel::present(&snapshot(SelfCheckState::Finished(report)));
        assert_eq!(vm.status, "1 of 3 checks failed");
        assert!(!vm.running);
        assert_eq!(vm.checks.len(), 3);
        assert!(!vm.checks[1].passed);
    }

    #[test]
    fn all_passed_summary() {
        let report = SelfCheckReport {
            checks: vec![check("a", true), check("b", true)],
            finished_at: Timestamp::EPOCH,
        };
        let vm = SelfCheckViewModel::present(&snapshot(SelfCheckState::Finished(report)));
        assert_eq!(vm.status, "All 2 checks passed");
    }
}
