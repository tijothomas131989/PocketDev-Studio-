//! Background-work permissions (U2): the rows of the permissions screen,
//! and whether the first run covers the window.

use pd_app::{AppSnapshot, FirstRun, SettingsStatus};
use pd_ports::{PermissionKind, PermissionState, PermissionStatus};
use slint::{ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, PermissionRow};

/// What covers the window on a first run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// The app itself.
    None,
    /// Saved settings are still being read: a returning user should not
    /// see the first-run screen flash by.
    Splash,
    /// The first-run permissions, with Continue.
    Permissions,
    /// The first-run set-up (U3), with "Set up later".
    SetUp,
}

impl Gate {
    const fn code(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Splash => 1,
            Self::Permissions => 2,
            Self::SetUp => 3,
        }
    }
}

/// One permission as the screen shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionItem {
    pub kind: PermissionKind,
    pub title: &'static str,
    pub why: &'static str,
    pub state: &'static str,
    /// 0 allowed, 1 not allowed, 2 cannot be read.
    pub tone: i32,
    /// The button; empty when there is nothing to do.
    pub action: &'static str,
}

impl PermissionItem {
    fn present(p: PermissionStatus) -> Option<Self> {
        let (title, why) = match p.kind {
            PermissionKind::Notifications => (
                "Notifications",
                "Shows the progress of downloads and installs, and keeps them running while you use other apps.",
            ),
            PermissionKind::Battery => (
                "Unrestricted battery use",
                "Stops Android from pausing big downloads and builds when the screen is off.",
            ),
            PermissionKind::Background => (
                "Background use",
                "Lets installs and terminals keep running when you switch apps. Turn on \"Allow background usage\".",
            ),
            PermissionKind::ChildProcesses => (
                "Keep build processes",
                "Android 14 can stop the many programs a build starts. Optional: in Developer options, turn on \"Disable child process restrictions\".",
            ),
        };
        let (state, tone, action) = match (p.state, p.kind) {
            (PermissionState::NotNeeded, _) => return None,
            (PermissionState::Granted, _) => ("Allowed", 0, ""),
            (PermissionState::Denied, PermissionKind::Notifications) => {
                ("Not allowed", 1, "Allow notifications")
            }
            (PermissionState::Denied, PermissionKind::Battery) => {
                ("Not allowed", 1, "Allow unrestricted use")
            }
            (PermissionState::Denied, _) => ("Restricted", 1, "Open app settings"),
            (PermissionState::Unknown, PermissionKind::ChildProcesses) => {
                ("Optional", 2, "Open Developer options")
            }
            (PermissionState::Unknown, _) => ("Can't check", 2, "Open settings"),
        };
        Some(Self {
            kind: p.kind,
            title,
            why,
            state,
            tone,
            action,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionsViewModel {
    pub items: Vec<PermissionItem>,
    /// "2 of 3 allowed", for the card and the Settings row.
    pub summary: String,
    pub gate: Gate,
}

impl PermissionsViewModel {
    /// Presenter: pure function of the snapshot.
    #[must_use]
    pub fn present(snapshot: &AppSnapshot) -> Self {
        let items: Vec<PermissionItem> = snapshot
            .permissions
            .iter()
            .filter_map(|p| PermissionItem::present(*p))
            .collect();
        // Optional rows (child processes) do not count.
        let counted: Vec<&PermissionItem> = items.iter().filter(|i| i.kind.readable()).collect();
        let allowed = counted.iter().filter(|i| i.tone == 0).count();
        let summary = match (counted.len(), allowed) {
            (0, _) => "Nothing to allow on this device".to_owned(),
            (n, a) if a == n => "All allowed".to_owned(),
            (n, a) => format!("{a} of {n} allowed"),
        };
        let asks = !items.is_empty();
        let sets_up = snapshot.guided.available;
        let gate = if matches!(snapshot.settings, SettingsStatus::Loading) {
            if asks || sets_up {
                Gate::Splash
            } else {
                Gate::None
            }
        } else {
            match snapshot.first_run {
                FirstRun::Permissions if asks => Gate::Permissions,
                FirstRun::SetUp if sets_up => Gate::SetUp,
                _ => Gate::None,
            }
        };
        Self {
            items,
            summary,
            gate,
        }
    }

    pub(crate) fn apply(&self, window: &AppWindow) {
        let rows: Vec<PermissionRow> = self
            .items
            .iter()
            .map(|i| PermissionRow {
                kind: PermissionKind::ALL
                    .iter()
                    .position(|&k| k == i.kind)
                    .and_then(|p| i32::try_from(p).ok())
                    .unwrap_or(-1),
                title: i.title.into(),
                why: i.why.into(),
                state: i.state.into(),
                tone: i.tone,
                action: i.action.into(),
            })
            .collect();
        window.set_permission_rows(ModelRc::new(VecModel::from(rows)));
        window.set_permissions_summary(SharedString::from(self.summary.as_str()));
        window.set_first_run_gate(self.gate.code());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(kind: PermissionKind, state: PermissionState) -> PermissionStatus {
        PermissionStatus { kind, state }
    }

    fn phone(battery: PermissionState) -> Vec<PermissionStatus> {
        vec![
            status(PermissionKind::Notifications, PermissionState::Granted),
            status(PermissionKind::Battery, battery),
            status(PermissionKind::Background, PermissionState::Granted),
            status(PermissionKind::ChildProcesses, PermissionState::Unknown),
        ]
    }

    #[test]
    fn nothing_to_ask_shows_the_app() {
        let mut s = AppSnapshot::default();
        assert_eq!(PermissionsViewModel::present(&s).gate, Gate::None);
        s.permissions = PermissionKind::ALL
            .iter()
            .map(|&k| status(k, PermissionState::NotNeeded))
            .collect();
        let vm = PermissionsViewModel::present(&s);
        assert_eq!(vm.gate, Gate::None);
        assert!(vm.items.is_empty());
        assert_eq!(vm.summary, "Nothing to allow on this device");
    }

    #[test]
    fn a_first_run_on_a_phone_asks_after_the_settings_load() {
        let mut s = AppSnapshot {
            permissions: phone(PermissionState::Denied),
            ..AppSnapshot::default()
        };
        assert_eq!(PermissionsViewModel::present(&s).gate, Gate::Splash);

        s.settings = SettingsStatus::Saved;
        let vm = PermissionsViewModel::present(&s);
        assert_eq!(vm.gate, Gate::Permissions);
        assert_eq!(vm.summary, "2 of 3 allowed");
        let battery = &vm.items[1];
        assert_eq!(battery.action, "Allow unrestricted use");
        assert_eq!(battery.tone, 1);
        // Child processes: optional, never counted.
        assert_eq!(vm.items[3].state, "Optional");

        s.first_run = FirstRun::SetUp;
        assert_eq!(
            PermissionsViewModel::present(&s).gate,
            Gate::None,
            "nothing to set up"
        );
        s.guided.available = true;
        assert_eq!(PermissionsViewModel::present(&s).gate, Gate::SetUp);

        s.first_run = FirstRun::Done;
        s.permissions = phone(PermissionState::Granted);
        let vm = PermissionsViewModel::present(&s);
        assert_eq!(vm.gate, Gate::None);
        assert_eq!(vm.summary, "All allowed");
        assert_eq!(vm.items[1].action, "");
    }
}
