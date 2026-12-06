//! PocketDev Studio — desktop composition root (Windows, macOS, Linux).
//!
//! The only place where concrete adapters are wired to ports and the UI. Kept
//! deliberately thin: no business logic lives here.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use slint::ComponentHandle as _;

fn main() -> Result<(), slint::PlatformError> {
    pd_ui_slint::launch()?.run()
}
