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

## 0.3: Executor and observability (complete for Linux and Web; other platforms via CI)

**Built**
- `pd_core::redact`: a dependency-free secret redactor covering PEM private keys, URL
  passwords, Bearer/Basic/Token values, sensitive `key=value` and JSON keys, and 17 token
  formats plus JWTs. It is idempotent, keeps `vault://` references, is UTF-8 safe, and
  includes a runtime `self_test()` corpus whose samples are assembled at runtime.
- `pd-ports`: `Executor` + `BoxTask` (`Send` on native, not on wasm), `SnapshotSink<S>`,
  `LogReader`/`LogRecord`/`LogLevel`, and a std-only hierarchical `CancellationToken` with
  leak-free waiters and `with_cancellation`.
- `pd-app`: `AppController` (Command → Snapshot, revisioned, idempotent dispatch) and the
  startup self-check use case (executor latency, redaction corpus, log pipeline probe,
  clock plausibility).
- `pd-runtime-exec`: `TokioExecutor` (2–4 `pd-worker` threads, cancel-then-join shutdown),
  `WasmExecutor` (`spawn_local`), `SystemClock` (`Date.now()` on the web).
- `pd-observability`: redact-before-store `tracing` layer, bounded `LogRing`, stderr or
  browser console output, panic hook, third-party noise cap.
- `pd-ui-slint`: `SlintSnapshotSink` (view model computed off the UI thread, stale revisions
  dropped) and the self-check panel with a spinner and a re-run button.
- ADR 0003; `clippy.toml` allows panic/unwrap/expect in tests only.

**Evidence (local)**
- `cargo xtask ci`: all gates pass (71 tests, 10 crates, layers OK). Clippy is also clean for
  `wasm32-unknown-unknown`, `aarch64-apple-ios` and `x86_64-pc-windows-gnu`.
- End-to-end test (real Tokio executor, real subscriber, real controller): all 4 checks pass,
  and the probe line is stored as `password=[REDACTED]`.
- `spawn()` returns in under 50 ms while the task takes 300 ms, and the task runs on a
  different thread. Shutdown cancels 8 never-ending tasks in under 1 s.
- Linux desktop: self-check passes at startup; stderr shows the redacted probe
  (`docs/evidence/m0.3-desktop-linux.png`).
- Web (Chromium): self-check passes at startup (276 ms latency, single-threaded). Clicking
  "Run self-check again" runs a second check through the full UI → worker → UI round trip
  (`docs/evidence/m0.3-web-chromium-rerun.png`).

**Bugs found by tests and fixed**
- Re-redacting already-redacted text corrupted the `[REDACTED]` marker (idempotence test).
- winit DEBUG output flooded the log ring in debug builds; third-party targets are now
  capped at WARN.
- Self-check rows were centered; tabular rows are now start-aligned per the alignment rules.

**CI (first run on GitHub, milestone 0.2 commit)**
- Passed: `apple` (iOS simulator app built with Xcode, the first real iOS build), macOS gate,
  web bundle, supply chain, and every core cross-target.
- Failed: `android`. The workflow read `ANDROID_NDK_LATEST_HOME` through the `env`
  expression context, which cannot see runner variables. Fixed in this milestone.

**CI follow-ups (milestone 0.3)**
- `android` next failed in Slint's `i-slint-backend-android-activity` build script: "No
  Android platforms found". It compiles Java helpers and needs `android.jar`. The workflow now
  exports `ANDROID_JAR`, using the newest `$ANDROID_HOME/platforms/android-*`. The job then
  passed: cargo-ndk built arm64-v8a and x86_64, and Gradle packaged the debug APK (uploaded
  as an artifact). This is the first real Android build.
- On a cold cache, the Linux and Windows gates compile the full Slint/winit stack twice (clippy
  check, then the test build), which takes more than 20 minutes. Every job now has a 60-minute
  `timeout-minutes`, so a real hang fails within a bounded time.

**Deferred:** the platform font-scale bridge moves to 0.5, where the adaptive layout uses it.
Logcat and Apple unified-logging sinks wait for the `crates/platform/*` FFI crates.

## 0.4: Theme engine (complete; CI run pending for the commit)

**Built**
- `pd-theme-model` (domain, dependency-free math):
  - sRGB/OKLab/OKLCH conversion with gamut mapping, and WCAG contrast;
  - `ThemeFamily` (10), `ThemeMode` (Light/Dark only), `Appearance`;
  - the `theme_tokens!` set of 93 semantic tokens: 3-stop backgrounds, surfaces, top bar,
    navigation, cards A/B/C, typography, accent, FAB, controls, statuses, code, terminal with
    16 ANSI colours, and glass;
  - `ThemeTokens::derive`, with a contrast solver;
  - the `audit` / `audit_all` rules (ADR 0004).
- `themes/*.toml`: the ten families of Constitution §6.2, five OKLCH seeds per mode, each stop
  named after the Constitution's wording.
- `pd-ui-slint/build.rs`:
  - reads and validates the theme files (unknown or duplicate family, wrong name, missing file,
    translucent seed);
  - derives all 20 appearances and **fails the build on any audit issue**;
  - generates the `PocketDevTheme` Slint global and a static Rust token table with its setter.
- `ui/theme/`: gradient brushes, `PdMotion` (reduced motion), `PdMetrics`, and themed
  components:
  - cards A/B/C, top bar (single centred title), primary button and switch with keyboard focus
    rings;
  - family swatch, text field, status pill;
  - busy indicator replacing std `Spinner`, whose colour bypassed the theme.
- `pd-app`:
  - `SetThemeFamily`, `SetThemeMode` and `SetReducedMotion` commands; they are synchronous and
    publish only on real change;
  - `AppSnapshot.appearance` and `reduced_motion`.
- `pd-ui-slint`:
  - `AppearanceViewModel` presenter;
  - `ThemeAnimator`, a 240 ms OKLab tween that is instant under reduced motion and retargets
    mid-flight;
  - `ScreenUpdate` sink;
  - appearance card: 10 swatches, Dark switch, Reduced-motion switch;
  - a state card (tap counter and text field) that must survive switches;
  - code and terminal previews.
- `xtask`: `check-colors` (in `ci` and the CI gate) and `theme-gallery [DIR]`, which renders
  all 20 appearances headlessly with the software renderer, plus a contact sheet.
- CI:
  - new `theme-gallery` job (PNG artifact);
  - `pd-theme-model` added to the cross-target check;
  - setup-java and upload-artifact moved to v5 (Node 20 deprecation).

**Evidence (local)**
- `cargo xtask ci`: all gates pass. 101 tests, 11 crates, layers OK, check-colors OK. Clippy is
  clean for `wasm32-unknown-unknown`, `aarch64-apple-ios` and `x86_64-pc-windows-gnu`.
- Build-time audit: all 20 appearances pass every rule. A unit test re-audits the compiled
  table, and another re-derives it from the TOML files to catch a stale build.
- Headless end-to-end test on a real Slint window:
  - switches through all 20 appearances; each frame's top-left pixel matches the token, ±2 per
    channel;
  - a tap count of 7 and the text "keep me" survive every switch;
  - **real pointer taps**, located by accessible label, change family and mode;
  - an animated switch shows in-between frames and lands exactly on the target;
  - the appearance card and every swatch fit a 320 px window.
- Human-eye review of the gallery: every light appearance is light and tinted, every dark one
  keeps its family hue, and the 3-stop gradients are visible
  (`docs/evidence/m0.4-theme-gallery-contact-sheet.png`,
  `m0.4-gallery-imperial-gold-light.png`, `m0.4-gallery-pure-violet-dark.png`).
- Web (Chromium):
  - tap counter, text entry, Arctic Cyan, then Light: the 120 ms frame is caught mid-animation
    (`m0.4-web-switch-mid-animation.png`), and the final frame keeps "Tapped 2 times" and the
    typed text (`m0.4-web-arctic-cyan-light-state-kept.png`);
  - a 320 px phone width fits (`m0.4-web-320px.png`).

**Bugs found and fixed**
- The first audit run reported 58 issues (ADR 0004). They were fixed by tinting light surfaces
  with their own hue, mixing less accent into dark ones, and spreading close seeds.
- **Taps were swallowed** by `FocusScope` (`focus-on-click` defaults to true) placed above the
  `TouchArea`. The headless test had dispatched commands directly, so it missed this; the web
  check caught it. The `TouchArea` now sits on top, and the test taps real pointer
  coordinates. It was confirmed to fail with the old order.
- The two switches side by side overflowed a 320 px window. They are now stacked, the content
  width is pinned to the scroll view, and there is a regression test.
- Code line 1 stretched across the card; it is now start-aligned.

**Notes**
- Headless Chromium's DPR emulation reports `devicePixelContentBoxSize` in CSS pixels
  (480 at DPR 2), so winit sizes the canvas at half resolution and the page looks cut off.
  This is an emulation artefact: a plain `ResizeObserver` shows the same 480. It needs
  confirming on a real HiDPI browser or phone.
- The default appearance is Pure Violet · Dark until settings persist (0.8).
- Open decisions are unchanged: iOS icon alpha, Slint licence (ADR 0002), commit author.

## Next: 0.5: Adaptive layout
`WindowSizeClass` breakpoints, one navigation model across bottom bar, rail and drawer, the
`PocketDevTopBar` single-title rule, platform font scale up to 2.0, no persisted overlays, and
a resize-across-breakpoints test.
