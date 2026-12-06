<p align="center"><img src="assets/icon/web/icon-192.png" width="128" alt="PocketDev Studio icon"></p>

# PocketDev Studio

A cross-platform, AI-assisted development workstation built with a **Rust core** and
**Slint UI**. It has no garbage collector. Targets: Android, iOS/iPadOS, Windows, macOS and Web.

> Status: **Stage 0 built and green on the full CI matrix** (Linux, Windows, macOS, web, Android emulator, iOS simulator). **Spike S1** results are in `docs/spikes/S1-report.md`. Stage 0 sign-off and spike S1.4 wait on device checks; see `docs/PROGRESS.md`.
> See `docs/FOUNDATION_PLAN.md` for the full plan.
> `docs/PROJECT_SAFETY_PLAN.md`: backups, milestone tags, and the two-tier CI that keeps us inside the Actions budget.

## Quick start
```bash
cargo run -p pocketdev-desktop   # desktop app (Windows / macOS / Linux)
cargo xtask web                  # web build → target/web-dist (serve it with any static server)
cargo xtask ci                   # full quality gate (fmt, clippy, tests, deny, layers, colours)
cargo xtask check-layers         # architecture dependency rule only
cargo xtask check-colors         # no colour literals outside the theme layer
cargo xtask theme-gallery        # render all 20 appearances → target/theme-gallery/*.png
cargo xtask layout-gallery       # render every size class, 200% text, overlay → target/layout-gallery/*.png
```
Linux also needs: `libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-0 libwayland-dev`.

## Layout
- `crates/domain/pd-core`: errors, typed IDs, timestamps, the universal install state machine
- `crates/domain/pd-core`: also the platform capability matrix, the secret redactor, window size classes and routes
- `crates/domain/pd-theme-model`: colour science, the 10 theme families, token derivation and the theme audit
- `themes/*.toml`: the theme family seeds (the single source of truth for every colour)
- `crates/application/pd-ports`: port traits (`Executor`, `SnapshotSink`, `LogReader`, `Clock`, `IdGenerator`, `HealthProbe`, `VaultPort`, `KeyValueStore`, `Clipboard`, `ReportExporter`) and `CancellationToken`
- `crates/application/pd-app`: `AppController` (Command → Snapshot), the startup self-check, saved settings, incident history and the sanitised health report
- `crates/infrastructure/pd-runtime-exec`: Tokio / WebAssembly executors, system clock
- `crates/infrastructure/pd-observability`: redacting `tracing` subscriber and bounded log ring
- `crates/infrastructure/pd-crypto`: AES-256-GCM envelopes, Argon2id, streaming SHA-256, Ed25519, the startup known-answer self-test and the crypto health probes
- `crates/infrastructure/pd-storage`: SQLCipher database (WAL, migrations, FTS5, `sqlite-vec`) behind `KeyValueStore`, the storage health probe, and the folder exporter for health reports
- `crates/infrastructure/pd-vault`: the wrapped database key file and the per-platform vault selection
- `crates/platform/*`: thin OS shims, the only crates allowed audited `unsafe`: Windows DPAPI, Apple Keychain, Android Keystore (JNI) and logcat, static SQLite extensions, and the web store (IndexedDB + WebCrypto)
- `crates/presentation/pd-ui-slint`: the single shared Slint UI, its presenters, the theme layer (`ui/theme/`), the adaptive shell (`ui/shell/`) and screens (`ui/screens/`)
- `apps/desktop`, `apps/mobile`, `apps/web`: composition roots per platform family
- `platforms/*`: native packaging shells (Android Gradle, iOS XcodeGen, macOS, Windows), each with a README
- `spikes/*`: spike S1 experiments (exec probe, terminal renderers, web gateway and client); never shipped, and no product crate may depend on them
- `xtask`: repository automation
- `assets/icon`: transparent app icon sets for every platform
