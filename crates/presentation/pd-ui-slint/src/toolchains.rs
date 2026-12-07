//! Diagnostics presenter for the Runtime Manager: which toolchains the
//! attached environment has, and their versions.

use pd_app::{AppSnapshot, ToolchainState, ToolchainStatus};
use pd_toolchain::Detection;
use slint::{ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, ToolchainRow};

/// One rendered toolchain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainItem {
    pub name: String,
    /// "3.12.1 · python3", "Not found", or why it failed.
    pub detail: String,
    pub found: bool,
    pub failed: bool,
}

impl ToolchainItem {
    fn present(t: &ToolchainStatus) -> Self {
        let (detail, found, failed) = match &t.detection {
            Detection::Found {
                program, version, ..
            } => {
                let detail = match version {
                    Some(v) => format!("{v} · {program}"),
                    None => format!("Version unknown · {program}"),
                };
                (detail, true, false)
            }
            Detection::Missing => ("Not found".to_owned(), false, false),
            Detection::Failed(why) => (why.clone(), false, true),
        };
        Self {
            name: t.name.to_owned(),
            detail,
            found,
            failed,
        }
    }
}

/// What the Toolchains card shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainsViewModel {
    pub status: String,
    /// One line for Home and Settings.
    pub summary: String,
    pub items: Vec<ToolchainItem>,
    pub busy: bool,
    pub can_scan: bool,
}

impl ToolchainsViewModel {
    /// Presenter: pure function of the snapshot.
    #[must_use]
    pub fn present(snapshot: &AppSnapshot) -> Self {
        let (status, items, busy, can_scan) = match &snapshot.toolchains {
            ToolchainState::NoEnvironment => (
                "No environment here can run programs.".to_owned(),
                Vec::new(),
                false,
                false,
            ),
            ToolchainState::NotScanned => ("Not scanned yet".to_owned(), Vec::new(), false, true),
            ToolchainState::Scanning { environment } => {
                (format!("Scanning {environment}…"), Vec::new(), true, false)
            }
            ToolchainState::Done(scan) => {
                let s = scan.finished_at.to_utc_string();
                (
                    format!(
                        "{} of {} found in {} · {} {} UTC",
                        scan.found(),
                        scan.toolchains.len(),
                        scan.environment,
                        &s[..10],
                        &s[11..16]
                    ),
                    scan.toolchains.iter().map(ToolchainItem::present).collect(),
                    false,
                    true,
                )
            }
            ToolchainState::Failed {
                environment,
                reason,
            } => (
                format!("Could not scan {environment}: {reason}"),
                Vec::new(),
                false,
                true,
            ),
        };
        let summary = match &snapshot.toolchains {
            ToolchainState::NoEnvironment => "No environment can run programs".to_owned(),
            ToolchainState::NotScanned => "Not scanned yet · open to scan".to_owned(),
            ToolchainState::Scanning { environment } => format!("Scanning {environment}…"),
            ToolchainState::Done(scan) => format!(
                "{} of {} found in {}",
                scan.found(),
                scan.toolchains.len(),
                scan.environment
            ),
            ToolchainState::Failed { environment, .. } => {
                format!("Could not scan {environment}")
            }
        };
        Self {
            status,
            summary,
            items,
            busy,
            can_scan,
        }
    }

    pub(crate) fn apply(&self, window: &AppWindow) {
        window.set_toolchains_status(SharedString::from(self.status.as_str()));
        window.set_runtimes_summary(SharedString::from(self.summary.as_str()));
        window.set_toolchains_busy(self.busy);
        window.set_toolchains_can_scan(self.can_scan);
        let rows: Vec<ToolchainRow> = self
            .items
            .iter()
            .map(|t| ToolchainRow {
                name: SharedString::from(t.name.as_str()),
                detail: SharedString::from(t.detail.as_str()),
                found: t.found,
                failed: t.failed,
            })
            .collect();
        window.set_toolchains(ModelRc::new(VecModel::from(rows)));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::field_reassign_with_default)]

    use std::time::Duration;

    use pd_app::ToolchainScan;
    use pd_core::Timestamp;
    use pd_toolchain::{Category, Version};

    use super::*;

    fn status(id: &'static str, detection: Detection) -> ToolchainStatus {
        ToolchainStatus {
            id,
            name: pd_toolchain::find(id).unwrap().name,
            category: Category::Language,
            detection,
        }
    }

    #[test]
    fn a_finished_scan_lists_every_toolchain() {
        let mut s = AppSnapshot::default();
        s.toolchains = ToolchainState::Done(ToolchainScan {
            environment: "bash, this device".into(),
            kind: pd_session::EnvironmentKind::Local,
            finished_at: Timestamp::from_unix_millis(1_765_020_795_000),
            elapsed: Duration::from_millis(80),
            toolchains: vec![
                status(
                    "python",
                    Detection::Found {
                        program: "python3".into(),
                        version: Version::parse("3.12.1"),
                        line: "Python 3.12.1".into(),
                    },
                ),
                status("go", Detection::Missing),
                status("node", Detection::Failed("node exited with code 1".into())),
            ],
        });
        let vm = ToolchainsViewModel::present(&s);
        assert!(
            vm.status
                .starts_with("1 of 3 found in bash, this device · "),
            "{}",
            vm.status
        );
        assert!(vm.status.ends_with(" UTC"));
        assert!(vm.can_scan && !vm.busy);
        assert_eq!(vm.items[0].detail, "3.12.1 · python3");
        assert!(vm.items[0].found);
        assert_eq!(vm.items[1].detail, "Not found");
        assert!(!vm.items[1].found && !vm.items[1].failed);
        assert!(vm.items[2].failed);
    }

    #[test]
    fn states_without_results() {
        let mut s = AppSnapshot::default();
        let vm = ToolchainsViewModel::present(&s);
        assert!(!vm.can_scan, "nothing to scan without an environment");
        s.toolchains = ToolchainState::Scanning {
            environment: "gateway".into(),
        };
        let vm = ToolchainsViewModel::present(&s);
        assert!(vm.busy && !vm.can_scan);
        assert_eq!(vm.status, "Scanning gateway…");
        s.toolchains = ToolchainState::Failed {
            environment: "gateway".into(),
            reason: "the connection closed".into(),
        };
        let vm = ToolchainsViewModel::present(&s);
        assert_eq!(vm.status, "Could not scan gateway: the connection closed");
        assert!(vm.can_scan);
    }
}
