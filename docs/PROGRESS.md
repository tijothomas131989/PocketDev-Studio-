# Milestone progress log

Each entry records what was built and the real evidence that it works.

## 0.1: Workspace & governance (complete)

**Built**
- Cargo workspace (edition 2024, toolchain pinned to 1.97.0) in Clean Architecture layer folders.
- `pd-core` (domain): `PdError`/`ErrorKind`, typed `Id<T>`, `Timestamp`, and the universal
  `InstallState` machine (17 states, one authoritative transition rule).
- `pd-ports` (application): `Clock` and `IdGenerator` ports.
- `pocketdev-desktop` (composition root): minimal Slint window with the transparent icon.
- `xtask`: `check-layers` (dependency rule, core third-party allowlist, lint inheritance,
  hard `#![forbid(unsafe_code)]` for core crates) and `ci` (the full local gate).
- `deny.toml` supply-chain policy; GitHub Actions on Linux/Windows/macOS plus core cross-checks
  for Android, iOS, WASM, Apple Silicon and Windows ARM.
- `CONTRIBUTING.md` (Constitution), ADR 0001 (layers), ADR 0002 (Slint license, pending).

**Evidence (local, Linux x86_64)**
- `cargo xtask ci`: fmt, clippy `-D warnings`, 28 tests, cargo-deny and check-layers all pass.
- Injected violations (`slint` in `pd-ports`, removed `forbid`) were detected; the gate failed.
- `pd-core` + `pd-ports` `cargo check` passes for `wasm32-unknown-unknown`,
  `aarch64-linux-android` and `aarch64-apple-ios`.
- Desktop app launched under Xvfb: `docs/evidence/m0.1-desktop-linux.png`.

**Findings fixed during the milestone**
- Slint-generated code contains `#[allow(unsafe_code)]`, which conflicts with a workspace-level
  `forbid`. Workspace now uses `deny`; core crates hard-`forbid` and xtask enforces it.
- Layer rule bug caught by test: apps could depend on other apps. Fixed.
- cargo-deny flagged the `Unlicense` (Slint tray dependency); reviewed and allowed.

**Not yet verified:** the GitHub Actions workflow has not run (no remote repository yet), and
nothing has run on Windows, macOS, Android or iOS (milestone 0.2).

## Next: 0.2: Platform shells
Android APK, iOS app, Web (trunk) and Windows/macOS launches, with icons wired in.
Needs: a Mac with Xcode, an Android ARM64 phone, a Windows machine/VM.
