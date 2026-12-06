//! `cargo xtask <command>`. Repository automation written in Rust, so it runs
//! the same on Windows, macOS and Linux with no shell scripts.
//!
//! Commands:
//! - `check-layers`: enforce the Clean Architecture dependency rule.
//! - `check-colors`: no colour literals in `.slint` files outside the theme layer.
//! - `ci`: the full local quality gate (fmt, clippy, tests, deny, layers, colours).
//! - `theme-gallery [DIR]`: render all 20 appearances to PNG for human review.
//! - `layout-gallery [DIR]`: render every window size class, 200% text and
//!   the quick-actions overlay to PNG for human review.
//! - `web`: build the WebAssembly app into `target/web-dist/`.
#![forbid(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)] // a CLI reports to the terminal

mod colors;
mod layers;
mod web;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("check-layers") => check_layers(),
        Some("check-colors") => check_colors(),
        Some("ci") => ci(),
        Some("theme-gallery") => gallery("theme_gallery", true, args.get(1).map(String::as_str)),
        Some("layout-gallery") => gallery("layout_gallery", false, args.get(1).map(String::as_str)),
        Some("web") => web::build(&workspace_root(), &cargo()),
        _ => {
            eprintln!(
                "usage: cargo xtask <check-layers|check-colors|ci|theme-gallery [DIR]|layout-gallery [DIR]|web>"
            );
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("xtask: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn workspace_root() -> PathBuf {
    // xtask/Cargo.toml lives one level below the workspace root.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

fn check_layers() -> Result<(), String> {
    let root = workspace_root();
    let output = Command::new(cargo())
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .current_dir(&root)
        .output()
        .map_err(|e| format!("failed to run cargo metadata: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let packages = layers::load_packages(&output.stdout, &root)?;
    let violations = layers::check(&packages);
    if violations.is_empty() {
        println!(
            "check-layers: OK ({} crates, dependency rule holds)",
            packages.len()
        );
        Ok(())
    } else {
        for v in &violations {
            eprintln!("  ✗ {v}");
        }
        Err(format!("{} architecture violation(s)", violations.len()))
    }
}

fn ci() -> Result<(), String> {
    let steps: &[(&str, &[&str])] = &[
        ("format", &["fmt", "--all", "--check"]),
        (
            "clippy",
            &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        ),
        ("tests", &["test", "--workspace", "--all-targets"]),
        ("doc tests", &["test", "--workspace", "--doc"]),
        (
            "supply chain (cargo-deny)",
            &["deny", "--log-level", "error", "check"],
        ),
    ];
    for (name, args) in steps {
        println!("── {name}: cargo {}", args.join(" "));
        let status = Command::new(cargo())
            .args(*args)
            .current_dir(workspace_root())
            .status()
            .map_err(|e| format!("{name}: could not start cargo: {e}"))?;
        if !status.success() {
            return Err(format!("{name} failed"));
        }
    }
    println!("── architecture layers");
    check_layers()?;
    println!("── theme colours");
    check_colors()?;
    println!("ci: all gates passed");
    Ok(())
}

fn check_colors() -> Result<(), String> {
    match colors::check(&workspace_root()) {
        Ok(n) => {
            println!(
                "check-colors: OK ({n} .slint file(s) outside {} use theme tokens only)",
                colors::THEME_DIR
            );
            Ok(())
        }
        Err(problems) => {
            for p in &problems {
                eprintln!("  ✗ {p}");
            }
            Err(format!(
                "{} hard-coded colour(s); use PocketDevTheme tokens",
                problems.len()
            ))
        }
    }
}

/// Runs a `pd-ui-slint` gallery example. The layout gallery needs a debug
/// build: it taps real controls, found through Slint's debug metadata.
fn gallery(example: &str, release: bool, out: Option<&str>) -> Result<(), String> {
    let root = workspace_root();
    let default_dir = format!("target/{}", example.replace('_', "-"));
    let out = out.map_or_else(|| root.join(&default_dir), PathBuf::from);
    let mut cmd = Command::new(cargo());
    cmd.arg("run");
    if release {
        cmd.arg("--release");
    }
    let status = cmd
        .args(["-p", "pd-ui-slint", "--example", example, "--"])
        .arg(&out)
        .current_dir(&root)
        .status()
        .map_err(|e| format!("could not start cargo: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{example} failed"))
    }
}

fn cargo() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned())
}
