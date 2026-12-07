//! # pd-app — Application layer
//!
//! Use cases and the [`AppController`], the single entry point the UI talks to.
//!
//! The flow is one-directional (Constitution law 5, zero main-thread blocking):
//!
//! ```text
//! UI callback ──AppCommand──▶ AppController::dispatch  (returns immediately)
//!                                   │ spawns on Executor
//!                                   ▼
//!                             use case (worker)
//!                                   │
//! UI render ◀──AppSnapshot── SnapshotSink::publish
//! ```
#![forbid(unsafe_code)]

mod controller;
pub mod incidents;
pub mod logs;
pub mod report;
pub mod self_check;
pub mod sessions;
pub mod settings;
mod snapshot;
pub mod terminal;
pub mod toolchains;

pub use controller::{AppCommand, AppController, AppPorts, work_notice};
pub use incidents::Incident;
pub use logs::{AreaSummary, LevelFilter, LogFilter, LogLine, LogView};
pub use report::{AppInfo, HealthReport};
pub use self_check::SelfCheckDepth;
pub use sessions::SessionSummary;
pub use settings::{FirstRun, Settings};
pub use snapshot::{
    AppSnapshot, CheckResult, Environments, GuidedItem, GuidedSetup, GuidedState, InstallJob,
    ItemStatus, Offer, ReportAction, ReportState, SelfCheckReport, SelfCheckState, SettingsStatus,
    SetupJob, SetupState,
};
pub use toolchains::{ToolchainScan, ToolchainState, ToolchainStatus};
