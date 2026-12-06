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
pub mod self_check;
mod snapshot;

pub use controller::{AppCommand, AppController, AppPorts};
pub use self_check::SelfCheckDepth;
pub use snapshot::{AppSnapshot, CheckResult, SelfCheckReport, SelfCheckState};
