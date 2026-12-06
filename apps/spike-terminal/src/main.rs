//! Spike S1.2 benchmark: renders terminal workloads with both renderers on
//! Slint's software renderer (headless, partial repaint of changed regions)
//! and prints per-frame timings as a Markdown table.
//!
//! ```sh
//! cargo run --release -p pd-spike-terminal -- [out-dir]
//! ```
//!
//! `out-dir` (default `target/spike-terminal`) receives a PNG of the same
//! screen drawn by each renderer, for an eye check that they agree.
//!
//! The software renderer is the slowest Slint renderer; phones use the GPU
//! renderers. These numbers rank the two approaches and show where time
//! goes; the decision is confirmed on a mid-range phone (see the report).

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
mod ui {
    slint::include_modules!();
}

mod bench;
mod grid;
mod render;

// A command-line tool: errors go to stderr.
#[allow(clippy::print_stderr)]
fn main() {
    let out = std::env::args().nth(1).map_or_else(
        || std::path::PathBuf::from("target/spike-terminal"),
        Into::into,
    );
    if let Err(e) = bench::run(&out) {
        eprintln!("spike-terminal: {e}");
        std::process::exit(1);
    }
}
