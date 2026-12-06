//! Spike S1.2: a minimal terminal screen and three Slint renderers. The
//! benchmark binary (`src/main.rs`) measures them; the web gateway spike
//! (S1.3) reuses the screen and renderer C in the browser.

// Renderers hold Slint models and font handles, which have no useful
// `Debug` output.
#![allow(missing_debug_implementations)]

/// Slint-generated UI types. Lint exemptions apply to generated code only.
#[allow(
    missing_debug_implementations,
    clippy::all,
    clippy::pedantic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo,
    clippy::print_stdout,
    clippy::print_stderr
)]
pub mod ui {
    slint::include_modules!();
}

pub mod grid;
pub mod render;
