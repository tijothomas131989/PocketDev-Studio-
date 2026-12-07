//! Diagnostics presenter for installed environments (Stage 3.5): what is
//! installed, what is being installed, and how far it has got; and, from
//! Stage 5, what the catalogue offers to install.

use std::fmt::Write as _;

use pd_app::{AppCommand, AppSnapshot, InstallJob, Offer, SetupState};
use pd_install::{EnvId, EnvRecord, Phase};
use slint::{ModelRc, SharedString, VecModel};

use crate::ui::{AppWindow, EnvironmentRow};

/// What a row's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvironmentAction {
    Install,
    Cancel,
    Remove,
    SetUp,
    TryAgain,
    /// Set up again: updates what an earlier set-up installed.
    Update,
}

impl EnvironmentAction {
    const fn label(self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::Cancel => "Cancel",
            Self::Remove => "Remove",
            Self::SetUp => "Set up",
            Self::TryAgain => "Try again",
            Self::Update => "Update",
        }
    }
}

/// The default-environment button (Stage 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultAction {
    /// Make this the environment new terminals open in.
    Make,
    /// Go back to the device's own.
    Unset,
}

impl DefaultAction {
    const fn label(self) -> &'static str {
        match self {
            Self::Make => "Make default",
            Self::Unset => "Unset default",
        }
    }
}

/// One rendered environment, installed or being installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentItem {
    pub name: String,
    pub detail: String,
    pub busy: bool,
    pub failed: bool,
    pub action: Option<EnvironmentAction>,
    /// "Open terminal": installed, and this device can run it (proot).
    pub open: bool,
    pub default_action: Option<DefaultAction>,
    /// How far a download is, in thousandths, when its size is known.
    pub progress: Option<u16>,
}

/// What the Environments card shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentsViewModel {
    pub status: String,
    pub items: Vec<EnvironmentItem>,
    /// One line for Home and Settings.
    pub summary: String,
}

/// Thousandths done, for a download whose size is known.
fn permille(phase: &Phase) -> Option<u16> {
    match phase {
        Phase::Downloading {
            received,
            total: Some(total),
            ..
        } if *total > 0 => u16::try_from(received.saturating_mul(1000) / total)
            .ok()
            .map(|p| p.min(1000)),
        _ => None,
    }
}

/// `1536` → "1.5 KiB".
fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} bytes");
    }
    #[allow(clippy::cast_precision_loss)] // A rounded size for people.
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

fn progress(phase: &Phase) -> String {
    match phase {
        Phase::Queued => "Waiting to start".to_owned(),
        Phase::Downloading {
            received,
            total,
            resumed_from,
        } => {
            let mut s = match total {
                Some(t) if *t > 0 => format!(
                    "Downloading {} of {} ({}%)",
                    size(*received),
                    size(*t),
                    received.saturating_mul(100) / t
                ),
                _ => format!("Downloading {}", size(*received)),
            };
            if *resumed_from > 0 {
                let _ = write!(s, " · resumed at {}", size(*resumed_from));
            }
            s
        }
        Phase::Verifying => "Checking the SHA-256 digest".to_owned(),
        Phase::Extracting { entries, bytes } => {
            format!("Unpacking: {entries} entries, {}", size(*bytes))
        }
        Phase::Committing => "Putting it in place".to_owned(),
        Phase::Installed => "Installed".to_owned(),
        Phase::Failed {
            step,
            reason,
            rolled_back,
        } => {
            let undo = if *rolled_back {
                " Nothing was changed."
            } else {
                ""
            };
            format!("Failed to {step}: {reason}.{undo}")
        }
        Phase::Cancelled { step } => format!("Cancelled during {step}"),
    }
}

fn job_item(job: &InstallJob) -> EnvironmentItem {
    let busy = job.phase.step().is_some();
    EnvironmentItem {
        name: format!("{} {}", job.name, job.version),
        detail: progress(&job.phase),
        busy,
        failed: matches!(job.phase, Phase::Failed { .. }),
        action: busy.then_some(EnvironmentAction::Cancel),
        open: false,
        default_action: None,
        progress: permille(&job.phase),
    }
}

/// One line for Home and Settings: what is happening or installed.
fn summary(snapshot: &AppSnapshot) -> String {
    let envs = &snapshot.environments;
    if !envs.available {
        return "Not available on this device".to_owned();
    }
    if let Some(job) = envs.jobs.iter().rev().find(|j| j.phase.step().is_some()) {
        return format!("{} {}: {}", job.name, job.version, progress(&job.phase));
    }
    if !envs.loaded {
        return "Reading…".to_owned();
    }
    let default = envs
        .default_env
        .as_ref()
        .and_then(|id| envs.installed.iter().find(|r| &r.id == id));
    match (envs.installed.len(), default) {
        (0, _) if envs.offers.is_empty() => "Nothing installed".to_owned(),
        (0, _) => "Nothing installed yet · install Ubuntu".to_owned(),
        (n, Some(d)) => format!(
            "{n} installed · new terminals open in {} {}",
            d.name, d.version
        ),
        (1, None) => "1 installed · new terminals open on the device".to_owned(),
        (n, None) => format!("{n} installed · new terminals open on the device"),
    }
}

/// "2026-12-07T14:03:11.120Z" → "2026-12-07 14:03 UTC".
fn utc_minute(t: pd_core::Timestamp) -> String {
    let s = t.to_utc_string();
    format!("{} {} UTC", &s[..10], &s[11..16])
}

/// `default`: `Some(true)` when it is the default, `Some(false)` when it
/// could be made the default, `None` when that cannot change now.
fn installed_item(
    record: &EnvRecord,
    can_remove: bool,
    open: bool,
    default: Option<bool>,
    is_default: bool,
) -> EnvironmentItem {
    let mut detail = format!(
        "{} · {} unpacked · installed {}",
        record.id,
        size(record.unpacked_bytes),
        utc_minute(record.installed_at)
    );
    if is_default {
        detail.insert_str(0, "Default: new terminals open here · ");
    }
    EnvironmentItem {
        name: format!("{} {}", record.name, record.version),
        detail,
        busy: false,
        failed: false,
        action: can_remove.then_some(EnvironmentAction::Remove),
        open,
        default_action: default.map(|d| {
            if d {
                DefaultAction::Unset
            } else {
                DefaultAction::Make
            }
        }),
        progress: None,
    }
}

fn offer_item(offer: &Offer, can_install: bool) -> EnvironmentItem {
    let detail = offer.download_bytes.map_or_else(
        || "Not installed".to_owned(),
        |b| format!("Not installed · {} download", size(b)),
    );
    EnvironmentItem {
        name: format!("{} {}", offer.name, offer.version),
        detail,
        busy: false,
        failed: false,
        action: can_install.then_some(EnvironmentAction::Install),
        open: false,
        default_action: None,
        progress: None,
    }
}

/// The developer tools row under an installed environment (Stage 6).
/// `tools_at`: when an earlier set-up finished (Stage 8 remembers it).
fn tools_item(
    state: Option<&SetupState>,
    tools_at: Option<pd_core::Timestamp>,
    can_run: bool,
) -> EnvironmentItem {
    let (detail, busy, failed, action) = match (state, tools_at) {
        (None, Some(at)) => (
            format!(
                "Set up {}: git, gcc, make, Python and curl. Update installs Ubuntu's fixes.",
                utc_minute(at)
            ),
            false,
            false,
            Some(EnvironmentAction::Update),
        ),
        (None, None) => (
            "git, gcc, make, Python and curl, from Ubuntu's archive".to_owned(),
            false,
            false,
            Some(EnvironmentAction::SetUp),
        ),
        (Some(SetupState::Running { step, of, label }), _) => (
            format!("Step {step} of {of}: {label}"),
            true,
            false,
            Some(EnvironmentAction::Cancel),
        ),
        (Some(SetupState::Done), _) => (
            "Set up: the Toolchains card lists what this environment has".to_owned(),
            false,
            false,
            None,
        ),
        (Some(SetupState::Failed { label, reason }), _) => (
            format!("{label} failed: {reason}"),
            false,
            true,
            Some(EnvironmentAction::TryAgain),
        ),
        (Some(SetupState::Cancelled), _) => (
            "Cancelled. Setting up again carries on where apt stopped.".to_owned(),
            false,
            false,
            Some(EnvironmentAction::SetUp),
        ),
    };
    EnvironmentItem {
        name: "Developer tools".to_owned(),
        detail,
        busy,
        failed,
        // Starting needs a launcher; a running set-up can always be cancelled.
        action: action.filter(|a| can_run || *a == EnvironmentAction::Cancel),
        open: false,
        default_action: None,
        progress: None,
    }
}

/// One row: what it shows, the command its button sends, the environment
/// its "Open terminal" opens, and the command its default button sends.
type Row = (
    EnvironmentItem,
    Option<AppCommand>,
    Option<EnvId>,
    Option<AppCommand>,
);

/// The rows in display order. Shared by the presenter and the click
/// handlers, so an index always means the same row.
fn rows(snapshot: &AppSnapshot) -> Vec<Row> {
    let envs = &snapshot.environments;
    let mut rows = Vec::new();
    // Jobs that are running, failed or cancelled; a finished install shows
    // as installed below.
    for job in envs
        .jobs
        .iter()
        .filter(|j| !matches!(j.phase, Phase::Installed))
    {
        let item = job_item(job);
        let command = item
            .action
            .map(|_| AppCommand::CancelInstall(job.id.clone()));
        rows.push((item, command, None, None));
    }
    let busy = |id| {
        envs.jobs
            .iter()
            .any(|j| &j.id == id && j.phase.step().is_some())
    };
    for record in &envs.installed {
        // Not while it is being replaced, nor before the registry is read.
        let can_remove = envs.available && envs.loaded && !busy(&record.id);
        // Not while a new version is being swapped in.
        let open = envs.can_open && !busy(&record.id);
        let is_default = envs.default_env.as_ref() == Some(&record.id);
        // Made default only where it can run, and once the registry is read
        // (the choice is saved in it).
        let default = (envs.loaded && (is_default || open)).then_some(is_default);
        let item = installed_item(record, can_remove, open, default, is_default);
        let command = item
            .action
            .map(|_| AppCommand::RemoveEnvironment(record.id.clone()));
        let default_command = item.default_action.map(|a| {
            AppCommand::SetDefaultEnvironment(match a {
                DefaultAction::Make => Some(record.id.clone()),
                DefaultAction::Unset => None,
            })
        });
        rows.push((
            item,
            command,
            open.then(|| record.id.clone()),
            default_command,
        ));
        // Developer tools, for what the catalogue offers (an Ubuntu: the
        // set-up uses apt).
        if envs.offers.iter().any(|o| o.id == record.id) && !busy(&record.id) {
            let state = envs
                .setups
                .iter()
                .find(|j| j.id == record.id)
                .map(|j| &j.state);
            let item = tools_item(state, record.tools_at, envs.can_open);
            let command = item.action.map(|a| match a {
                EnvironmentAction::Cancel => AppCommand::CancelSetup(record.id.clone()),
                _ => AppCommand::SetUpFoundation(record.id.clone()),
            });
            rows.push((item, command, None, None));
        }
    }
    // What the catalogue offers, unless installed or being installed. A
    // failed or cancelled install can be started again from here.
    for offer in &envs.offers {
        if envs.installed.iter().any(|r| r.id == offer.id) || busy(&offer.id) {
            continue;
        }
        let item = offer_item(offer, envs.available);
        let command = item
            .action
            .map(|_| AppCommand::InstallFromCatalogue(offer.id.clone()));
        rows.push((item, command, None, None));
    }
    rows
}

impl EnvironmentsViewModel {
    /// Presenter: pure function of the snapshot.
    #[must_use]
    pub fn present(snapshot: &AppSnapshot) -> Self {
        let envs = &snapshot.environments;
        let items: Vec<EnvironmentItem> = rows(snapshot).into_iter().map(|(i, ..)| i).collect();
        let status = if let Some(error) = &envs.error {
            error.clone()
        } else if !envs.available {
            "This device does not install environments.".to_owned()
        } else if !envs.loaded {
            "Reading the list of installed environments…".to_owned()
        } else if envs.installed.is_empty() && !envs.offers.is_empty() {
            "Nothing installed yet. Install Ubuntu to get a Linux terminal on this device."
                .to_owned()
        } else if envs.installed.is_empty() {
            "No environments installed.".to_owned()
        } else {
            match envs.installed.len() {
                1 => "1 environment installed".to_owned(),
                n => format!("{n} environments installed"),
            }
        };
        Self {
            status,
            summary: summary(snapshot),
            items,
        }
    }

    /// The command for a click on row `index` of what `snapshot` shows.
    #[must_use]
    pub fn action_at(snapshot: &AppSnapshot, index: usize) -> Option<AppCommand> {
        rows(snapshot)
            .into_iter()
            .nth(index)
            .and_then(|(_, c, ..)| c)
    }

    /// The command for the default button on row `index`.
    #[must_use]
    pub fn default_at(snapshot: &AppSnapshot, index: usize) -> Option<AppCommand> {
        rows(snapshot).into_iter().nth(index).and_then(|(.., d)| d)
    }

    /// The environment to open for "Open terminal" on row `index`.
    #[must_use]
    pub fn open_at(snapshot: &AppSnapshot, index: usize) -> Option<EnvId> {
        rows(snapshot)
            .into_iter()
            .nth(index)
            .and_then(|(_, _, o, _)| o)
    }

    pub(crate) fn apply(&self, window: &AppWindow) {
        window.set_environments_status(SharedString::from(self.status.as_str()));
        let rows: Vec<EnvironmentRow> = self
            .items
            .iter()
            .map(|e| EnvironmentRow {
                name: SharedString::from(e.name.as_str()),
                detail: SharedString::from(e.detail.as_str()),
                busy: e.busy,
                failed: e.failed,
                action: SharedString::from(e.action.map_or("", EnvironmentAction::label)),
                open: e.open,
                default_action: SharedString::from(
                    e.default_action.map_or("", DefaultAction::label),
                ),
                progress: e.progress.map_or(-1.0, |p| f32::from(p) / 1000.0),
            })
            .collect();
        window.set_environments(ModelRc::new(VecModel::from(rows)));
        window.set_environments_summary(SharedString::from(self.summary.as_str()));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::field_reassign_with_default)]

    use pd_core::Timestamp;
    use pd_install::{EnvId, Sha256, Step};

    use super::*;

    fn id(s: &str) -> EnvId {
        EnvId::new(s).unwrap()
    }

    fn record(name: &str) -> EnvRecord {
        EnvRecord {
            id: id(name),
            name: name.to_owned(),
            version: "1.0".into(),
            path: format!("/data/envs/{name}"),
            url: "https://example.com/a.tar.gz".into(),
            sha256: Sha256::from_hex(&"ab".repeat(32)).unwrap(),
            download_bytes: 1000,
            unpacked_bytes: 3 * 1024 * 1024,
            installed_at: Timestamp::from_unix_millis(1_765_020_795_000),
            tools_at: None,
        }
    }

    fn job(name: &str, phase: Phase) -> InstallJob {
        InstallJob {
            id: id(name),
            name: name.to_owned(),
            version: "2.0".into(),
            phase,
        }
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(size(10), "10 bytes");
        assert_eq!(size(1536), "1.5 KiB");
        assert_eq!(size(3 * 1024 * 1024), "3.0 MiB");
    }

    #[test]
    fn running_jobs_come_first_and_can_be_cancelled() {
        let mut s = AppSnapshot::default();
        s.environments.available = true;
        s.environments.loaded = true;
        s.environments.installed = vec![record("alpine"), record("debian")];
        s.environments.jobs = vec![
            job(
                "alpine",
                Phase::Downloading {
                    received: 512 * 1024,
                    total: Some(1024 * 1024),
                    resumed_from: 256 * 1024,
                },
            ),
            job("old", Phase::Installed),
        ];
        let vm = EnvironmentsViewModel::present(&s);
        assert_eq!(vm.status, "2 environments installed");
        assert_eq!(vm.items.len(), 3, "the installed job is not shown twice");
        assert_eq!(
            vm.items[0].detail,
            "Downloading 512.0 KiB of 1.0 MiB (50%) · resumed at 256.0 KiB"
        );
        assert!(vm.items[0].busy);
        assert_eq!(vm.items[0].action, Some(EnvironmentAction::Cancel));
        // Not removable while a new version is being installed.
        assert_eq!(vm.items[1].action, None);
        assert_eq!(vm.items[2].action, Some(EnvironmentAction::Remove));
        assert!(
            vm.items[2]
                .detail
                .starts_with("debian · 3.0 MiB unpacked · installed ")
        );
        assert_eq!(
            EnvironmentsViewModel::action_at(&s, 0),
            Some(AppCommand::CancelInstall(id("alpine")))
        );
        assert_eq!(EnvironmentsViewModel::action_at(&s, 1), None);
        assert_eq!(
            EnvironmentsViewModel::action_at(&s, 2),
            Some(AppCommand::RemoveEnvironment(id("debian")))
        );
        assert_eq!(EnvironmentsViewModel::action_at(&s, 3), None);
        // Nothing opens without a launcher.
        assert!(vm.items.iter().all(|i| !i.open));
        assert_eq!(EnvironmentsViewModel::open_at(&s, 2), None);

        s.environments.can_open = true;
        let vm = EnvironmentsViewModel::present(&s);
        assert!(!vm.items[0].open, "a job is not an environment yet");
        assert!(!vm.items[1].open, "alpine is being replaced");
        assert!(vm.items[2].open);
        assert_eq!(EnvironmentsViewModel::open_at(&s, 1), None);
        assert_eq!(EnvironmentsViewModel::open_at(&s, 2), Some(id("debian")));
    }

    #[test]
    fn failures_say_what_happened() {
        let mut s = AppSnapshot::default();
        s.environments.available = true;
        s.environments.loaded = true;
        s.environments.jobs = vec![
            job(
                "a",
                Phase::Failed {
                    step: Step::Verify,
                    reason: "the SHA-256 digest does not match".into(),
                    rolled_back: true,
                },
            ),
            job(
                "b",
                Phase::Cancelled {
                    step: Step::Download,
                },
            ),
        ];
        let vm = EnvironmentsViewModel::present(&s);
        assert_eq!(vm.status, "No environments installed.");
        assert_eq!(
            vm.items[0].detail,
            "Failed to verify: the SHA-256 digest does not match. Nothing was changed."
        );
        assert!(vm.items[0].failed && !vm.items[0].busy);
        assert_eq!(vm.items[0].action, None);
        assert_eq!(vm.items[1].detail, "Cancelled during download");
    }

    #[test]
    fn nothing_can_be_removed_before_the_list_is_read() {
        let mut s = AppSnapshot::default();
        let vm = EnvironmentsViewModel::present(&s);
        assert_eq!(vm.status, "This device does not install environments.");
        s.environments.available = true;
        s.environments.installed = vec![record("alpine")];
        let vm = EnvironmentsViewModel::present(&s);
        assert_eq!(vm.status, "Reading the list of installed environments…");
        assert_eq!(vm.items[0].action, None);
        s.environments.error = Some("The list cannot be read".into());
        assert_eq!(
            EnvironmentsViewModel::present(&s).status,
            "The list cannot be read"
        );
    }

    #[test]
    fn the_catalogue_offers_what_is_not_installed() {
        let mut s = AppSnapshot::default();
        s.environments.available = true;
        s.environments.loaded = true;
        s.environments.can_open = true;
        s.environments.offers = vec![Offer {
            id: id("ubuntu-24-04"),
            name: "Ubuntu 24.04 LTS".into(),
            version: "24.04.5".into(),
            download_bytes: Some(30_028_293),
        }];
        let vm = EnvironmentsViewModel::present(&s);
        assert_eq!(
            vm.status,
            "Nothing installed yet. Install Ubuntu to get a Linux terminal on this device."
        );
        assert_eq!(vm.items.len(), 1);
        assert_eq!(vm.items[0].name, "Ubuntu 24.04 LTS 24.04.5");
        assert_eq!(vm.items[0].detail, "Not installed · 28.6 MiB download");
        assert_eq!(vm.items[0].action, Some(EnvironmentAction::Install));
        assert!(!vm.items[0].open);
        assert_eq!(
            EnvironmentsViewModel::action_at(&s, 0),
            Some(AppCommand::InstallFromCatalogue(id("ubuntu-24-04")))
        );

        // While it installs, the job's row replaces the offer.
        s.environments.jobs = vec![job("ubuntu-24-04", Phase::Verifying)];
        let vm = EnvironmentsViewModel::present(&s);
        assert_eq!(vm.items.len(), 1);
        assert_eq!(vm.items[0].action, Some(EnvironmentAction::Cancel));

        // After a failure, both: what went wrong, and a way to try again.
        s.environments.jobs = vec![job(
            "ubuntu-24-04",
            Phase::Failed {
                step: Step::Download,
                reason: "no network".into(),
                rolled_back: true,
            },
        )];
        let vm = EnvironmentsViewModel::present(&s);
        assert_eq!(vm.items.len(), 2);
        assert_eq!(vm.items[1].action, Some(EnvironmentAction::Install));

        // Once installed, it is offered no more (its developer tools are).
        s.environments.jobs.clear();
        s.environments.installed = vec![record("ubuntu-24-04")];
        let vm = EnvironmentsViewModel::present(&s);
        assert_eq!(vm.items.len(), 2);
        assert_eq!(vm.items[1].name, "Developer tools");
        assert_eq!(vm.items[0].action, Some(EnvironmentAction::Remove));
        assert!(vm.items[0].open);
    }

    #[test]
    fn developer_tools_follow_their_set_up() {
        let ubuntu = id("ubuntu-24-04");
        let mut s = AppSnapshot::default();
        s.environments.available = true;
        s.environments.loaded = true;
        s.environments.can_open = true;
        s.environments.installed = vec![record("ubuntu-24-04"), record("other")];
        s.environments.offers = vec![Offer {
            id: ubuntu.clone(),
            name: "Ubuntu 24.04 LTS".into(),
            version: "24.04.5".into(),
            download_bytes: None,
        }];
        let vm = EnvironmentsViewModel::present(&s);
        // Ubuntu, its tools, then the environment the catalogue does not
        // know (no tools row: its package manager is unknown).
        assert_eq!(vm.items.len(), 3);
        assert_eq!(vm.items[1].name, "Developer tools");
        assert_eq!(vm.items[1].action, Some(EnvironmentAction::SetUp));
        assert_eq!(
            EnvironmentsViewModel::action_at(&s, 1),
            Some(AppCommand::SetUpFoundation(ubuntu.clone()))
        );
        assert_eq!(vm.items[2].name, "other 1.0");

        let at = |state: SetupState| {
            let mut s = s.clone();
            s.environments.setups = vec![pd_app::SetupJob {
                id: ubuntu.clone(),
                state,
            }];
            (
                EnvironmentsViewModel::present(&s).items[1].clone(),
                EnvironmentsViewModel::action_at(&s, 1),
            )
        };
        let (running, command) = at(SetupState::Running {
            step: 2,
            of: 3,
            label: "Installing 6 packages".into(),
        });
        assert_eq!(running.detail, "Step 2 of 3: Installing 6 packages");
        assert!(running.busy);
        assert_eq!(command, Some(AppCommand::CancelSetup(ubuntu.clone())));
        let (failed, command) = at(SetupState::Failed {
            label: "Installing 6 packages".into(),
            reason: "exit code 100: E: no network".into(),
        });
        assert_eq!(
            failed.detail,
            "Installing 6 packages failed: exit code 100: E: no network"
        );
        assert!(failed.failed);
        assert_eq!(failed.action, Some(EnvironmentAction::TryAgain));
        assert_eq!(command, Some(AppCommand::SetUpFoundation(ubuntu.clone())));
        let (done, command) = at(SetupState::Done);
        assert_eq!(done.action, None);
        assert_eq!(command, None);

        // Without a launcher, nothing can be set up.
        s.environments.can_open = false;
        assert_eq!(EnvironmentsViewModel::present(&s).items[1].action, None);
    }

    #[test]
    fn the_default_is_marked_and_can_be_changed() {
        let mut s = AppSnapshot::default();
        s.environments.available = true;
        s.environments.loaded = true;
        s.environments.can_open = true;
        s.environments.installed = vec![record("alpine"), record("debian")];
        s.environments.default_env = Some(id("debian"));
        let vm = EnvironmentsViewModel::present(&s);
        assert_eq!(vm.items[0].default_action, Some(DefaultAction::Make));
        assert_eq!(vm.items[1].default_action, Some(DefaultAction::Unset));
        assert!(
            vm.items[1]
                .detail
                .starts_with("Default: new terminals open here · debian · "),
            "{}",
            vm.items[1].detail
        );
        assert!(!vm.items[0].detail.contains("Default"));
        assert_eq!(
            EnvironmentsViewModel::default_at(&s, 0),
            Some(AppCommand::SetDefaultEnvironment(Some(id("alpine"))))
        );
        assert_eq!(
            EnvironmentsViewModel::default_at(&s, 1),
            Some(AppCommand::SetDefaultEnvironment(None))
        );

        // Where nothing can run, only the default can be unset; before the
        // registry is read, nothing changes.
        s.environments.can_open = false;
        let vm = EnvironmentsViewModel::present(&s);
        assert_eq!(vm.items[0].default_action, None);
        assert_eq!(vm.items[1].default_action, Some(DefaultAction::Unset));
        s.environments.loaded = false;
        assert_eq!(EnvironmentsViewModel::default_at(&s, 1), None);
    }

    #[test]
    fn an_earlier_set_up_is_remembered_and_can_be_updated() {
        let ubuntu = id("ubuntu-24-04");
        let mut s = AppSnapshot::default();
        s.environments.available = true;
        s.environments.loaded = true;
        s.environments.can_open = true;
        let mut r = record("ubuntu-24-04");
        r.tools_at = Some(Timestamp::from_unix_millis(1_796_652_000_000));
        s.environments.installed = vec![r];
        s.environments.offers = vec![Offer {
            id: ubuntu.clone(),
            name: "Ubuntu 24.04 LTS".into(),
            version: "24.04.5".into(),
            download_bytes: None,
        }];
        let tools = &EnvironmentsViewModel::present(&s).items[1];
        assert_eq!(tools.action, Some(EnvironmentAction::Update));
        assert!(
            tools.detail.starts_with("Set up 2026-12-07 "),
            "{}",
            tools.detail
        );
        assert_eq!(
            EnvironmentsViewModel::action_at(&s, 1),
            Some(AppCommand::SetUpFoundation(ubuntu))
        );
    }

    #[test]
    fn downloads_show_a_bar_and_home_shows_one_line() {
        let mut s = AppSnapshot::default();
        assert_eq!(
            EnvironmentsViewModel::present(&s).summary,
            "Not available on this device"
        );
        s.environments.available = true;
        assert_eq!(EnvironmentsViewModel::present(&s).summary, "Reading…");
        s.environments.loaded = true;
        assert_eq!(
            EnvironmentsViewModel::present(&s).summary,
            "Nothing installed"
        );

        // A download of known size has a bar; one of unknown size does not.
        s.environments.jobs = vec![job(
            "ubuntu",
            Phase::Downloading {
                received: 3 * 1024 * 1024,
                total: Some(12 * 1024 * 1024),
                resumed_from: 0,
            },
        )];
        let vm = EnvironmentsViewModel::present(&s);
        assert_eq!(vm.items[0].progress, Some(250));
        assert_eq!(
            vm.summary,
            "ubuntu 2.0: Downloading 3.0 MiB of 12.0 MiB (25%)"
        );
        s.environments.jobs[0].phase = Phase::Downloading {
            received: 10,
            total: None,
            resumed_from: 0,
        };
        assert_eq!(EnvironmentsViewModel::present(&s).items[0].progress, None);
        s.environments.jobs[0].phase = Phase::Verifying;
        assert_eq!(EnvironmentsViewModel::present(&s).items[0].progress, None);

        // Installed: how many, and where new terminals open.
        s.environments.jobs.clear();
        s.environments.installed = vec![record("ubuntu")];
        assert_eq!(
            EnvironmentsViewModel::present(&s).summary,
            "1 installed · new terminals open on the device"
        );
        s.environments.default_env = Some(id("ubuntu"));
        assert_eq!(
            EnvironmentsViewModel::present(&s).summary,
            "1 installed · new terminals open in ubuntu 1.0"
        );
    }
}
