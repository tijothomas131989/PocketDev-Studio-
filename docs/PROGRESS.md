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

## 0.2: Platform shells (partial: Web and Linux verified; others written, awaiting hardware/CI)

**Built**
- `pd-core::platform`: `Platform`, `Capability`, `Support` encode the honesty matrix as
  data, with tests (iOS never claims local execution, Web never claims processes or
  raw sockets, PRoot emulation only on Android).
- `pd-ui-slint` (presentation): the single shared Slint UI plus a pure, tested presenter
  (`ShellViewModel`). Every shell shows its platform's capability list; touch-first
  platforms get 48 px rows.
- Composition roots: `apps/desktop` (Windows/macOS/Linux), `apps/mobile` (Android cdylib
  via NativeActivity + iOS binary), `apps/web` (WASM, `wasm-bindgen(start)`).
- `cargo xtask web`: reproducible web build (`web-release` profile, exact wasm-bindgen pin
  check, static files + icons) into `target/web-dist/`.
- Platform shells: `platforms/android` (Gradle 8.14.3 wrapper, AGP 8.10.1, NativeActivity,
  transparent adaptive icon, TV launcher), `platforms/ios` (XcodeGen project, Rust pre-build
  script, asset catalog), `platforms/macos` (Info.plist, icns), `platforms/windows`
  (icon embedded by `winresource`).
- CI jobs: `web` (bundle artifact), `android` (cargo-ndk + Gradle APK artifact),
  `apple` (macOS check + iOS simulator `xcodebuild`).

**Evidence (local)**
- `cargo xtask ci`: all gates pass (40 tests, 7 crates, layers OK).
- Web: loads in headless Chromium with no page errors; the canvas fills the viewport at
  390×844 and 1100×760 (`docs/evidence/m0.2-web-*.png`).
- Linux desktop launched under Xvfb (`docs/evidence/m0.2-desktop-linux.png`).
- `cargo check` passes for the full app on `x86_64-pc-windows-gnu`,
  `aarch64-apple-darwin`, `aarch64-apple-ios` and `aarch64-apple-ios-sim`.

**Findings fixed during the milestone**
- Release `strip` removed the wasm `target_features` section; the web build now has its own
  `web-release` profile.
- winit writes the preferred window size as an inline canvas style, so the app did not fill the
  browser. The page now sizes the canvas with `!important` viewport units.

**Blocked / not verified**
- **Android:** the environment's network policy blocks `dl.google.com` (Android SDK, NDK, and
  Google Maven artifacts redirect there). Slint's Android backend needs `android.jar` even
  for `cargo check`, so neither the Rust library nor the APK was built here. The CI `android`
  job builds it on GitHub runners.
- **iOS, macOS, Windows:** not linked or run (no Mac/Windows here). CI `apple` and the
  `gate` matrix cover builds once the repository is pushed.
- **CI** has not run yet (no remote repository).

**Open decision:** iOS App Store icons cannot be transparent (see `platforms/ios/README.md`).

## Next: 0.3: Executor + observability
`Executor` port (Tokio / WASM adapters), Command→Snapshot UI bridge, `tracing` with a
secret-redaction layer and ring-buffer sink, platform font-scale bridge.
