//! # pd-ui-slint — Presentation layer
//!
//! The one Slint UI shared by every platform shell (single-source rule), plus
//! presenters that turn domain data into immutable view models. Presenters
//! are pure functions and are unit tested without a window.

mod environments;
mod guided;
mod logs;
mod navigation;
mod permissions;
mod self_check;
mod shell;
mod sink;
pub mod terminal;
pub mod theme;
mod toolchains;

pub use environments::{EnvironmentAction, EnvironmentItem, EnvironmentsViewModel};
pub use guided::{GuidedViewModel, SetupItemView};
pub use self_check::{CheckItem, IncidentItem, SelfCheckViewModel};
pub use shell::{CapabilityItem, ShellViewModel, UiPorts, launch};
pub use terminal::attach as attach_terminal;
pub use terminal::workspace::attach_terminal_device;
pub use theme::{AppearanceViewModel, FamilyOption};
pub use toolchains::{ToolchainItem, ToolchainsViewModel};

/// Slint-generated UI types. Lint exemptions apply to generated code only.
#[allow(
    missing_debug_implementations,
    clippy::all,
    clippy::pedantic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo,
    clippy::unimplemented,
    clippy::print_stdout,
    clippy::print_stderr,
    clippy::dbg_macro
)]
pub mod ui {
    slint::include_modules!();
}
