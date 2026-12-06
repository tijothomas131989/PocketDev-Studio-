<p align="center"><img src="assets/icon/web/icon-192.png" width="128" alt="PocketDev Studio icon"></p>

# PocketDev Studio

A cross-platform, AI-assisted development workstation built with a **Rust core** and
**Slint UI**. It has no garbage collector. Targets: Android, iOS/iPadOS, Windows, macOS and Web.

> Status: **Foundation milestone 0.1** (workspace, architecture enforcement, domain core).
> See `docs/FOUNDATION_PLAN.md` for the full plan.

## Quick start
```bash
cargo run -p pocketdev-desktop   # desktop placeholder window
cargo xtask ci                   # full quality gate (fmt, clippy, tests, deny, layers)
cargo xtask check-layers         # architecture dependency rule only
```
Linux also needs: `libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-0 libwayland-dev`.

## Layout
- `crates/domain/pd-core`: errors, typed IDs, timestamps, the universal install state machine
- `crates/application/pd-ports`: port traits (`Clock`, `IdGenerator`)
- `apps/desktop`: desktop composition root
- `xtask`: repository automation
- `assets/icon`: transparent app icon sets for every platform
