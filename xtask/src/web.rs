//! `cargo xtask web`: builds the WebAssembly thin client into `target/web-dist/`.
//!
//! Steps: cargo build (wasm32, `web-release` profile) → wasm-bindgen (`--target web`) →
//! copy `apps/web/static` and the web icon set. The wasm-bindgen CLI must
//! match the exact version pinned in the workspace `Cargo.toml`, because a
//! mismatch produces glue code that fails at runtime.

use std::fs;
use std::path::Path;
use std::process::Command;

const TARGET: &str = "wasm32-unknown-unknown";
const PROFILE: &str = "web-release";

pub fn build(root: &Path, cargo: &str) -> Result<(), String> {
    let pinned = pinned_wasm_bindgen_version(root)?;
    let installed = installed_wasm_bindgen_version()?;
    if installed != pinned {
        return Err(format!(
            "wasm-bindgen CLI {installed} does not match the pinned crate {pinned}. \\
             Install it with: cargo install --locked wasm-bindgen-cli --version {pinned}"
        ));
    }

    println!("── cargo build -p pocketdev-web --target {TARGET} --profile {PROFILE}");
    run(Command::new(cargo)
        .args([
            "build",
            "-p",
            "pocketdev-web",
            "--target",
            TARGET,
            "--profile",
            PROFILE,
        ])
        .current_dir(root))?;

    let dist = root.join("target/web-dist");
    if dist.exists() {
        fs::remove_dir_all(&dist).map_err(|e| format!("cannot clean {}: {e}", dist.display()))?;
    }
    let wasm = root.join(format!("target/{TARGET}/{PROFILE}/pocketdev_web.wasm"));
    println!("── wasm-bindgen --target web");
    run(Command::new("wasm-bindgen")
        .arg("--target")
        .arg("web")
        .arg("--no-typescript")
        .arg("--out-dir")
        .arg(&dist)
        .arg(&wasm))?;

    copy_dir(&root.join("apps/web/static"), &dist)?;
    copy_dir(&root.join("assets/icon/web"), &dist.join("icons"))?;

    let size = fs::metadata(dist.join("pocketdev_web_bg.wasm")).map_or(0, |m| m.len());
    println!("web: built {} ({:.1} MiB wasm)", dist.display(), mib(size));
    Ok(())
}

#[allow(clippy::cast_precision_loss)] // display only
fn mib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let status = cmd
        .status()
        .map_err(|e| format!("cannot start {cmd:?}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{cmd:?} failed with {status}"))
    }
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| format!("cannot create {}: {e}", to.display()))?;
    let entries = fs::read_dir(from).map_err(|e| format!("cannot read {}: {e}", from.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if path.is_file() {
            fs::copy(&path, to.join(entry.file_name()))
                .map_err(|e| format!("cannot copy {}: {e}", path.display()))?;
        }
    }
    Ok(())
}

fn pinned_wasm_bindgen_version(root: &Path) -> Result<String, String> {
    let text = fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let table: toml::Table = text
        .parse()
        .map_err(|e| format!("invalid Cargo.toml: {e}"))?;
    parse_exact_pin(
        table
            .get("workspace")
            .and_then(|w| w.get("dependencies"))
            .and_then(|d| d.get("wasm-bindgen"))
            .and_then(toml::Value::as_str),
    )
}

fn parse_exact_pin(spec: Option<&str>) -> Result<String, String> {
    match spec.and_then(|s| s.strip_prefix('=')) {
        Some(v) if !v.is_empty() => Ok(v.to_owned()),
        _ => Err("workspace wasm-bindgen must be pinned exactly, e.g. \"=0.2.130\"".to_owned()),
    }
}

fn installed_wasm_bindgen_version() -> Result<String, String> {
    let out = Command::new("wasm-bindgen")
        .arg("--version")
        .output()
        .map_err(|e| {
            format!(
                "wasm-bindgen CLI not found ({e}); install: cargo install --locked wasm-bindgen-cli"
            )
        })?;
    // Output format: "wasm-bindgen 0.2.130"
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .nth(1)
        .map(str::to_owned)
        .ok_or_else(|| "unexpected `wasm-bindgen --version` output".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_pin_is_required() {
        assert_eq!(parse_exact_pin(Some("=0.2.130")), Ok("0.2.130".to_owned()));
        assert!(parse_exact_pin(Some("0.2")).is_err());
        assert!(parse_exact_pin(Some("=")).is_err());
        assert!(parse_exact_pin(None).is_err());
    }
}
