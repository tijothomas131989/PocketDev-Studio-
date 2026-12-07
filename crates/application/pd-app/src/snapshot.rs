//! Immutable state handed to the UI. Snapshots are plain data, so rendering
//! never reaches back into application state.

use pd_core::{Route, Timestamp};
use pd_theme_model::Appearance;

use pd_install::{EnvId, EnvRecord, Phase};

use crate::incidents::Incident;
use crate::sessions::SessionSummary;
use crate::toolchains::ToolchainState;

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
    /// Whether saved settings have been read and can be saved.
    pub settings: SettingsStatus,
    /// Failed checks remembered across runs, oldest first.
    pub incidents: Vec<Incident>,
    /// The last copy or export of the health report.
    pub report: ReportState,
    /// Open terminal sessions, in tab order (not saved).
    pub sessions: Vec<SessionSummary>,
    /// The Runtime Manager's view of the environment's toolchains.
    pub toolchains: ToolchainState,
    /// Installed environments and installations in progress.
    pub environments: Environments,
    /// How far the first-run flow has got (saved with the settings).
    pub first_run: crate::FirstRun,
    /// What the operating system lets the app do in the background, in
    /// [`pd_ports::PermissionKind::ALL`] order (read on Android; empty until
    /// read).
    pub permissions: Vec<pd_ports::PermissionStatus>,
    /// U3: Ubuntu and the Linux foundation, set up item by item.
    pub guided: GuidedSetup,
}

/// The guided set-up (U3): one root file system, item by item.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuidedSetup {
    /// This device can install and run Ubuntu (an installer and a launcher
    /// are attached, and the catalogue offers it).
    pub available: bool,
    pub state: GuidedState,
    /// In [`pd_install::plan`] order; empty until the first run.
    pub items: Vec<GuidedItem>,
}

impl GuidedSetup {
    /// Bytes downloaded and to download, over the items that know.
    #[must_use]
    pub fn bytes(&self) -> (u64, u64) {
        self.items
            .iter()
            .filter_map(|i| i.total.map(|t| (i.received.min(t), t)))
            .fold((0, 0), |(r, t), (ri, ti)| (r + ri, t + ti))
    }
}

/// Where the guided set-up stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum GuidedState {
    /// Not started since launch.
    #[default]
    Idle,
    Running,
    /// Every item installed and checked.
    Done,
    /// Stopped at `item`'s `step`, after the known fixes were tried.
    Failed {
        item: String,
        step: pd_install::StepKind,
        reason: String,
    },
    Cancelled,
}

/// One item of the guided set-up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuidedItem {
    /// [`pd_install::SetupItem::id`].
    pub id: &'static str,
    pub name: &'static str,
    pub status: ItemStatus,
    /// The step running, or the one that failed.
    pub step: Option<pd_install::StepKind>,
    /// Bytes of the download step so far; with `total` once known.
    pub received: u64,
    pub total: Option<u64>,
    /// Packages to download (package items), once known.
    pub files: usize,
    /// One line about the step: a check's output, the fix being tried.
    pub detail: String,
    /// What each finished step found, for the item's details.
    pub results: Vec<String>,
}

/// One item's progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemStatus {
    Waiting,
    Running,
    Done,
    /// Its checks already passed: nothing was installed.
    AlreadyDone,
    Failed,
}

/// What is installed, and what is being installed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Environments {
    /// This device can install (an installer is attached).
    pub available: bool,
    /// Installed environments can be opened as terminals here (proot).
    pub can_open: bool,
    /// The saved registry has been read.
    pub loaded: bool,
    /// In id order.
    pub installed: Vec<EnvRecord>,
    /// Stage 8: where new terminals open and the Runtime Manager looks
    /// (one of `installed`); `None` for the device's own.
    pub default_env: Option<EnvId>,
    /// Installations started since launch, the newest last. A finished one
    /// stays (with its final phase) until the same id is installed again.
    pub jobs: Vec<InstallJob>,
    /// The last removal that failed, for the user.
    pub error: Option<String>,
    /// What can be installed and run here (the catalogue for this device's
    /// architecture), once a launcher is attached.
    pub offers: Vec<Offer>,
    /// Developer-tool set-ups started since launch (Stage 6), one per
    /// environment, the newest last.
    pub setups: Vec<SetupJob>,
}

/// Setting up the Linux foundation in one installed environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupJob {
    pub id: EnvId,
    pub state: SetupState,
}

/// Where a set-up is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupState {
    /// Step `step` (from 1) of `of`.
    Running {
        step: usize,
        of: usize,
        label: String,
    },
    Done,
    Failed {
        /// The step that failed.
        label: String,
        reason: String,
    },
    Cancelled,
}

impl SetupState {
    #[must_use]
    pub const fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
    }
}

/// An environment the catalogue offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub id: EnvId,
    pub name: String,
    pub version: String,
    /// The download's size, when known.
    pub download_bytes: Option<u64>,
}

/// One installation started since launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallJob {
    pub id: EnvId,
    pub name: String,
    pub version: String,
    pub phase: Phase,
}

impl Default for AppSnapshot {
    /// The state before anything has happened: defaults, nothing loaded.
    fn default() -> Self {
        Self::initial()
    }
}

impl AppSnapshot {
    pub(crate) fn initial() -> Self {
        Self {
            revision: 0,
            self_check: SelfCheckState::NotRun,
            appearance: Appearance::default(),
            reduced_motion: false,
            route: Route::Home,
            settings: SettingsStatus::Loading,
            incidents: Vec::new(),
            report: ReportState::Idle,
            sessions: Vec::new(),
            toolchains: ToolchainState::NoEnvironment,
            environments: Environments::default(),
            first_run: crate::FirstRun::Permissions,
            permissions: Vec::new(),
            guided: GuidedSetup::default(),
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

/// Whether settings persist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsStatus {
    /// Saved settings are being read; the defaults show meanwhile.
    Loading,
    /// Saved settings are applied, and changes are saved.
    Saved,
    /// Storage failed: settings apply for this session only.
    NotSaved(String),
}

/// What the user asked to do with the health report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportAction {
    Copy,
    Export,
    /// The Logs view's records (Stage 7).
    CopyLogs,
}

/// Progress of the last report action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportState {
    Idle,
    Working(ReportAction),
    /// Finished; the message says what happened (user-facing).
    Done(ReportAction, String),
    Failed(ReportAction, String),
}
