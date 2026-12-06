//! PocketDev Studio — desktop composition root.
//!
//! The only place where concrete adapters are wired to ports and the UI. Kept
//! deliberately thin: no business logic lives here.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use pd_core::InstallState;

/// Slint-generated UI types. Lint exemptions apply to generated code only.
mod ui {
    #![allow(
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
    slint::include_modules!();
}

use slint::ComponentHandle as _;
use ui::AppWindow;

fn main() -> Result<(), slint::PlatformError> {
    let window = AppWindow::new()?;
    window.set_app_version(env!("CARGO_PKG_VERSION").into());
    window.set_foundation_status(
        format!(
            "Foundation milestone 0.1: domain core online ({} install states, verified state machine)",
            InstallState::ALL.len()
        )
        .into(),
    );
    window.run()
}
