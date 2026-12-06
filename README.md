<p align="center"><img src="assets/icon/web/icon-192.png" width="128" alt="PocketDev Studio icon"></p>

# PocketDev Studio

A cross-platform, AI-assisted development workstation built with a **Rust core** and
**Slint UI**. It has no garbage collector. Targets: Android, iOS/iPadOS, Windows, macOS and Web.

> Status: **Foundation milestone 0.2** (platform shells). See `docs/PROGRESS.md` for evidence.
> See `docs/FOUNDATION_PLAN.md` for the full plan.

## Quick start
```bash
cargo run -p pocketdev-desktop   # desktop app (Windows / macOS / Linux)
cargo xtask web                  # web build → target/web-dist (serve it with any static server)
cargo xtask ci                   # full quality gate (fmt, clippy, tests, deny, layers)
cargo xtask check-layers         # architecture dependency rule only
```
Linux also needs: `libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-0 libwayland-dev`.

## Layout
- `crates/domain/pd-core`: errors, typed IDs, timestamps, the universal install state machine
- `crates/application/pd-ports`: port traits (`Clock`, `IdGenerator`)
- `crates/presentation/pd-ui-slint`: the single shared Slint UI and its presenters
- `apps/desktop`, `apps/mobile`, `apps/web`: composition roots per platform family
- `platforms/*`: native packaging shells (Android Gradle, iOS XcodeGen, macOS, Windows), each with a README
- `xtask`: repository automation
- `assets/icon`: transparent app icon sets for every platform
