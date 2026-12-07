//! Diagnostics presenter: current health (the latest self-check), incident
//! history, and the state of the last report copy or export.

use pd_app::{AppSnapshot, Incident, ReportAction, ReportState, SelfCheckState, SessionSummary};
use slint::{ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, CheckRow, IncidentRow, SessionRow};

/// One rendered incident.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncidentItem {
    pub check: String,
    pub detail: String,
    /// "Seen 3 times · last 2026-12-06 11:33 UTC".
    pub when: String,
}

/// "2026-12-06T11:33:15.042Z" → "2026-12-06 11:33 UTC".
fn short_time(t: pd_core::Timestamp) -> String {
    let s = t.to_utc_string();
    format!("{} {} UTC", &s[..10], &s[11..16])
}

impl IncidentItem {
    fn present(i: &Incident) -> Self {
        let when = if i.occurrences == 1 {
            format!("Seen once · {}", short_time(i.last_seen))
        } else {
            format!(
                "Seen {} times · first {} · last {}",
                i.occurrences,
                short_time(i.first_seen),
                short_time(i.last_seen)
            )
        };
        Self {
            check: i.check.clone(),
            detail: i.detail.clone(),
            when,
        }
    }
}

/// One rendered open session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionItem {
    pub title: String,
    /// "Running · this device · in front · opened 2026-12-06 11:33 UTC".
    pub detail: String,
    pub live: bool,
}

impl SessionItem {
    fn present(s: &SessionSummary) -> Self {
        let mut state_text = s.state.to_string();
        if let Some(first) = state_text.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        let front = if s.front { " · in front" } else { "" };
        Self {
            title: s.title.clone(),
            detail: format!(
                "{state_text} · {}{front} · opened {}",
                s.environment,
                short_time(s.opened)
            ),
            live: s.state.is_live(),
        }
    }
}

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
    /// Newest first.
    pub incidents: Vec<IncidentItem>,
    /// In tab order.
    pub sessions: Vec<SessionItem>,
    pub report_status: String,
    pub report_busy: bool,
    /// Diagnostics › Logs: the last copy of the shown logs.
    pub log_copy_status: String,
    pub log_copy_busy: bool,
}

/// What the Logs tab says about copying, before anything is copied.
const LOG_COPY_IDLE: &str =
    "Copies the matching records, oldest first. Secrets were masked when they were logged.";

impl SelfCheckViewModel {
    /// Presenter: pure function of the snapshot.
    #[must_use]
    pub fn present(snapshot: &AppSnapshot) -> Self {
        let incidents = snapshot
            .incidents
            .iter()
            .rev()
            .map(IncidentItem::present)
            .collect();
        let (report_status, report_busy) = match &snapshot.report {
            // The Logs view reports its own copies.
            ReportState::Idle
            | ReportState::Done(ReportAction::CopyLogs, _)
            | ReportState::Failed(ReportAction::CopyLogs, _) => (
                "Secrets are masked before a report leaves the app.".to_owned(),
                false,
            ),
            ReportState::Working(ReportAction::CopyLogs) => (
                "Secrets are masked before a report leaves the app.".to_owned(),
                true,
            ),
            ReportState::Working(ReportAction::Copy) => ("Copying the report…".to_owned(), true),
            ReportState::Working(ReportAction::Export) => ("Saving the report…".to_owned(), true),
            ReportState::Done(_, m) => (m.clone(), false),
            ReportState::Failed(ReportAction::Copy, e) => (format!("Copy failed: {e}"), false),
            ReportState::Failed(ReportAction::Export, e) => (format!("Export failed: {e}"), false),
        };
        let (log_copy_status, log_copy_busy) = match &snapshot.report {
            ReportState::Working(ReportAction::CopyLogs) => ("Copying…".to_owned(), true),
            ReportState::Done(ReportAction::CopyLogs, m) => (format!("{m}."), false),
            ReportState::Failed(ReportAction::CopyLogs, e) => (format!("Not copied. {e}."), false),
            _ => (LOG_COPY_IDLE.to_owned(), false),
        };
        let (status, running, checks) = Self::health(snapshot);
        Self {
            status,
            running,
            checks,
            incidents,
            sessions: snapshot.sessions.iter().map(SessionItem::present).collect(),
            report_status,
            report_busy,
            log_copy_status,
            log_copy_busy,
        }
    }

    fn health(snapshot: &AppSnapshot) -> (String, bool, Vec<CheckItem>) {
        match &snapshot.self_check {
            SelfCheckState::NotRun => ("Not run yet".into(), false, Vec::new()),
            SelfCheckState::Running { .. } => ("Running checks…".into(), true, Vec::new()),
            SelfCheckState::Finished(report) => {
                let total = report.checks.len();
                let failed = report.checks.iter().filter(|c| !c.passed).count();
                let status = if failed == 0 {
                    format!("All {total} checks passed")
                } else {
                    format!("{failed} of {total} checks failed")
                };
                let checks = report
                    .checks
                    .iter()
                    .map(|c| CheckItem {
                        name: c.name.to_owned(),
                        detail: c.detail.clone(),
                        passed: c.passed,
                    })
                    .collect();
                (
                    format!("{status}, {}", short_time(report.finished_at)),
                    false,
                    checks,
                )
            }
        }
    }

    pub(crate) fn apply(&self, window: &AppWindow) {
        window.set_self_check_status(SharedString::from(self.status.as_str()));
        window.set_health_summary(SharedString::from(self.status.as_str()));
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
        let incidents: Vec<IncidentRow> = self
            .incidents
            .iter()
            .map(|i| IncidentRow {
                check: SharedString::from(i.check.as_str()),
                detail: SharedString::from(i.detail.as_str()),
                when: SharedString::from(i.when.as_str()),
            })
            .collect();
        window.set_incidents(ModelRc::new(VecModel::from(incidents)));
        let sessions: Vec<SessionRow> = self
            .sessions
            .iter()
            .map(|s| SessionRow {
                title: SharedString::from(s.title.as_str()),
                detail: SharedString::from(s.detail.as_str()),
                live: s.live,
            })
            .collect();
        window.set_sessions(ModelRc::new(VecModel::from(sessions)));
        window.set_report_status(SharedString::from(self.report_status.as_str()));
        window.set_report_busy(self.report_busy);
        window.set_log_copy_status(SharedString::from(self.log_copy_status.as_str()));
        window.set_log_copy_busy(self.log_copy_busy);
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
            ..AppSnapshot::default()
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
    fn sessions_say_what_they_are_doing() {
        use pd_session::{EnvironmentKind, SessionState};
        let mut s = snapshot(SelfCheckState::NotRun);
        s.sessions = vec![
            SessionSummary {
                title: "bash 1".into(),
                environment: EnvironmentKind::Local,
                state: SessionState::Running,
                opened: Timestamp::EPOCH,
                front: true,
            },
            SessionSummary {
                title: "build".into(),
                environment: EnvironmentKind::RemoteGateway,
                state: SessionState::Exited(Some(1)),
                opened: Timestamp::EPOCH,
                front: false,
            },
        ];
        let vm = SelfCheckViewModel::present(&s);
        assert_eq!(
            vm.sessions[0].detail,
            "Running · this device · in front · opened 1970-01-01 00:00 UTC"
        );
        assert!(vm.sessions[0].live);
        assert_eq!(
            vm.sessions[1].detail,
            "Ended with code 1 · remote (gateway) · opened 1970-01-01 00:00 UTC"
        );
        assert!(!vm.sessions[1].live);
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
        assert_eq!(vm.status, "1 of 3 checks failed, 1970-01-01 00:00 UTC");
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
        assert_eq!(vm.status, "All 2 checks passed, 1970-01-01 00:00 UTC");
    }

    #[test]
    fn incidents_are_newest_first_with_counts() {
        let mut s = snapshot(SelfCheckState::NotRun);
        let at = Timestamp::from_unix_millis;
        s.incidents = vec![
            Incident {
                check: "Old".into(),
                detail: "x".into(),
                first_seen: at(0),
                last_seen: at(0),
                occurrences: 1,
            },
            Incident {
                check: "New".into(),
                detail: "y".into(),
                first_seen: at(60_000),
                last_seen: at(1_796_556_795_042),
                occurrences: 3,
            },
        ];
        let vm = SelfCheckViewModel::present(&s);
        assert_eq!(vm.incidents[0].check, "New");
        assert_eq!(
            vm.incidents[0].when,
            "Seen 3 times · first 1970-01-01 00:01 UTC · last 2026-12-06 11:33 UTC"
        );
        assert_eq!(vm.incidents[1].when, "Seen once · 1970-01-01 00:00 UTC");
    }

    #[test]
    fn report_states_read_as_sentences() {
        let mut s = snapshot(SelfCheckState::NotRun);
        assert!(!SelfCheckViewModel::present(&s).report_busy);
        s.report = ReportState::Working(ReportAction::Export);
        let vm = SelfCheckViewModel::present(&s);
        assert!(vm.report_busy);
        assert_eq!(vm.report_status, "Saving the report…");
        s.report = ReportState::Failed(ReportAction::Copy, "no clipboard".into());
        assert_eq!(
            SelfCheckViewModel::present(&s).report_status,
            "Copy failed: no clipboard"
        );
    }

    #[test]
    fn copying_logs_reports_in_the_logs_tab_only() {
        let mut s = snapshot(SelfCheckState::NotRun);
        let idle = SelfCheckViewModel::present(&s);
        s.report = ReportState::Working(ReportAction::CopyLogs);
        let vm = SelfCheckViewModel::present(&s);
        // One report action at a time: the report buttons wait too.
        assert!(vm.log_copy_busy && vm.report_busy);
        assert_eq!(vm.report_status, idle.report_status);
        s.report = ReportState::Done(ReportAction::CopyLogs, "3 log records copied".into());
        assert_eq!(
            SelfCheckViewModel::present(&s).log_copy_status,
            "3 log records copied."
        );
        s.report = ReportState::Failed(ReportAction::CopyLogs, "No log records match".into());
        assert_eq!(
            SelfCheckViewModel::present(&s).log_copy_status,
            "Not copied. No log records match."
        );
    }
}
