//! iOS simulator builds: embeds the simulated entitlements
//! (`platforms/ios/Simulator.entitlements`) in the `pocketdev-ios` binary, as
//! Xcode does when it links an app. Without them the simulator's Keychain
//! refuses the app (errSecMissingEntitlement, -34018). Other targets are
//! untouched; device builds get entitlements from code signing.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let plist = manifest.join("../../platforms/ios/Simulator.entitlements");
    println!("cargo::rerun-if-changed={}", plist.display());

    let target = std::env::var("TARGET").unwrap_or_default();
    if !matches!(
        target.as_str(),
        "aarch64-apple-ios-sim" | "x86_64-apple-ios"
    ) {
        return;
    }
    let plist = plist.canonicalize().unwrap_or(plist);
    let section = |name: &str, path: &std::path::Path| {
        println!(
            "cargo::rustc-link-arg-bin=pocketdev-ios=-Wl,-sectcreate,__TEXT,{name},{}",
            path.display()
        );
    };
    section("__entitlements", &plist);

    // Newer simulator runtimes read the DER form; `derq` (part of macOS)
    // converts it the same way Xcode does.
    let der = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default()).join("entitlements.der");
    let converted = Command::new("derq")
        .args(["query", "-f", "xml", "-i"])
        .arg(&plist)
        .arg("-o")
        .arg(&der)
        .arg("--raw")
        .status()
        .is_ok_and(|s| s.success());
    if converted {
        section("__ents_der", &der);
    } else {
        println!("cargo::warning=derq not found: only the XML entitlements are embedded");
    }
}
