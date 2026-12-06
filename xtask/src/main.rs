//! `cargo xtask <command>`. Repository automation written in Rust, so it runs
//! the same on Windows, macOS and Linux with no shell scripts.
//!
//! Commands:
//! - `check-layers`: enforce the Clean Architecture dependency rule.
//! - `ci`: the full local quality gate (fmt, clippy, tests, layers, deny).
//! - `web`: build the WebAssembly app into `target/web-dist/`.
#![forbid(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)] // a CLI reports to the terminal

mod layers;
mod web;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("check-layers") => check_layers(),
        Some("ci") => ci(),
        Some("web") => web::build(&workspace_root(), &cargo()),
        _ => {
            eprintln!("usage: cargo xtask <check-layers|ci|web>");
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
    println!("ci: all gates passed");
    Ok(())
}

fn cargo() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned())
}
