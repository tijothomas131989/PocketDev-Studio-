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

## 0.4: Theme engine (complete)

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

**CI (commit 6e71a22)**
- 12 of 13 jobs passed, including the new `theme-gallery` job, the Windows and macOS gates (the
  headless theme test ran on both), Android, the iOS simulator build and the web bundle.
- The **Linux gate failed** in `theme_engine_end_to_end`: at 320 px the Appearance card was
  309 px wide at x=18.5, overflowing the window. This was a real layout bug, not a flaky test. The
  runner's default font is DejaVu Sans, wider than the Inter font found locally, and a row that
  cannot wrap made the page column wider than the window. It was reproduced locally by pointing
  `FONTCONFIG_FILE` at a config that prefers DejaVu Sans (same numbers: x=18.5, w=309). A probe
  on the 0.4 commit showed the whole column at 309 px; the four-pill status row is the only fixed
  row of that width, so it is the likely trigger. Fixed in 0.5 (see below) and covered by a
  stricter test.

## 0.5: Adaptive layout and navigation (complete)

**Built**
- `pd-core::layout` (domain): `WindowSizeClass` (Compact < 600 ≤ Medium < 840 ≤ Expanded <
  1200 ≤ Large < 1600 ≤ Extra large), the chrome each class uses, workspace pane counts,
  `Route` (Home, Workspace, Appearance, Diagnostics, About) and `MAX_FONT_SCALE = 2.0`.
- `pd-app`: `AppCommand::Navigate` and `AppSnapshot.route`, the single navigation model. It is
  synchronous and publishes only on a real change.
- Slint shell (`ui/shell/`, `ui/screens/`; ADR 0005):
  - `PocketDevBottomNavigation` (Compact, fixed slots, measured icon-only fallback),
    `PocketDevNavigationRail` (Medium) and `PocketDevNavigationDrawer` (Expanded and wider,
    collapsible from the top bar), all built from one `NavItem` with line icons;
  - `PocketDevTopBar`: the only page title, centred, wraps then elides; leading drawer toggle
    and trailing quick actions;
  - the content area is one element at every size; the Workspace positions its code,
    terminal and inspector panes (1, 2 or 3 across) instead of re-creating them;
  - `CodeSurface` and `TerminalSurface`: start-aligned exception components;
  - Quick actions bottom sheet: the first transient overlay, Slint-local only, closed by size
    class changes, navigation, the scrim and Escape;
  - five screens: Home (layout status, state card), Workspace, Appearance, Diagnostics
    (self-check, capability matrix) and About (with the Slint attribution widget);
  - arrow keys on navigation items move between destinations (keyboard and TV D-pad).
- Text scale: Slint 1.19 already reports the OS text size on Android, iOS, Windows and Linux,
  so the deferred font-scale bridge needed no platform FFI. `PdType` clamps body text to
  100–200 % and grows headings by pixels rather than ratio. Every text uses it; no fixed
  font sizes remain.
- `xtask layout-gallery [DIR]`: renders every size class, each Compact screen, 200 % text and
  the open overlay. Its PNGs are uploaded by the CI gallery job.

**Evidence (local)**
- `cargo xtask ci`: all gates pass. 107 tests, 11 crates, layers OK, check-colors OK
  (9 `.slint` files outside the theme layer).
- New headless end-to-end test `adaptive_layout_end_to_end`, on a real Slint window:
  - Slint and Rust classify both sides of every breakpoint identically (320 to 2560 px);
  - exactly one chrome per class, the one the domain rule names, and one page title;
  - tap counter, typed text and route survive a 10-step resize sweep across every class;
  - all chromes mark the same route (accessibility "selected" state);
  - the overlay stays open within a class but closes on a class change, on navigation, on a
    scrim tap and on Escape; a sheet action works and closes the sheet;
  - arrow keys move between destinations and wrap around; the drawer collapses and expands;
  - workspace panes are stacked, side by side, or three across, as the class says;
  - at 320 px with 100 %, 143 %, 200 % and 300 % (clamped to 200 %) text, no drawn element on
    any screen leaves the window.
- Both UI test files pass with Inter and with DejaVu Sans (the CI runner's font).
- Human-eye review of the layout gallery: `docs/evidence/m0.5-compact-screens-200pct-overlay.png`,
  `m0.5-medium-rail.png`, `m0.5-expanded-workspace-2-panes.png`,
  `m0.5-extra-large-workspace-3-panes.png`.
- Web (Chromium, real wasm build): tap the counter twice and type text at 360 px, then resize
  to 720 (rail), 1280 (drawer) and back to 360. The state is kept, and a bottom-bar tap opens
  Workspace (`m0.5-web-state-across-sizes.png`, `m0.5-web-large-drawer.png`).
- Desktop (Linux, Xvfb): launches at 960 px in the Expanded layout with the drawer; self-check
  passes.

**Bugs found and fixed**
- The 0.4 Linux CI overflow (above): the status pills now sit in two rows of two, and in one
  column from 150 % text. At 200 % text with DejaVu Sans, two pills side by side need 303 px,
  measured with a full element dump rather than guessed.
- The top bar had only a minimum height, so the vertical layout stretched it to about 300 px;
  it now has an exact height.
- At 200 % text the page title elided to "PocketDev…"; headings now scale by pixels and the
  title may wrap.
- The Slint attribution logo stretched to the card width; it is capped at 240 px.
- In the three-pane workspace the inspector's lines spread over the full pane height; they are
  now top-aligned.
- "Workspace" did not fit a 72 px bottom-bar slot at 100 % text; its navigation label is now
  "Code" (the page title stays "Workspace").

**CI (commit 0c981c2)**: all 13 jobs green. This includes the Linux gate (the 0.4 overflow
fix, tested with the runner's DejaVu Sans), the Windows and macOS gates (both headless UI
tests), Android, the iOS simulator build, web, and the gallery job, which now also uploads
`layout-gallery`.

**Notes**
- Rotating a physical device and changing the OS text size on a device are still unverified:
  the headless test drives the same path through `Window.default-font-size`.
- After a tap, the navigation item keeps a visible focus ring (the tap focuses it so arrow keys
  work). Showing the ring only for keyboard focus is a polish item.
- TV focus traversal inside screens arrives with each screen; the chrome supports it now.

## 0.6: `pd-crypto` (complete except the on-phone timing, which needs a device)

**Built** (ADR 0006)
- `pd-crypto` (infrastructure, `#![forbid(unsafe_code)]`), on RustCrypto `aes-gcm` 0.10,
  `argon2` 0.5, `sha2` 0.11 and `ed25519-dalek` 3, with OS randomness from `getrandom`:
  - AES-256-GCM `encrypt`/`decrypt`: a versioned envelope (version, random 96-bit nonce,
    ciphertext, tag) whose version byte is authenticated;
  - Argon2id `derive_key` with `KdfParams::MOBILE` (19 MiB × 2) and `DESKTOP` (64 MiB × 3),
    serialisable and validated against an OWASP floor;
  - SHA-256: one-shot, incremental `Sha256Stream` and `sha256_reader` (64 KiB chunks);
  - Ed25519 sign and strict verify;
  - startup known-answer self-test (FIPS 180-2, NIST CAVP GCM, RFC 9106, RFC 8032), cached.
    If it fails, every keyed operation is refused (fail closed);
  - secret types `AeadKey`, `SecretBytes` and `SigningKey`: zeroised on drop, and none of
    `Debug`, `Display`, `Clone`, `Copy` or `Serialize`.
- `pd-ports::HealthProbe` (light or heavy). `pd-app` runs light probes at startup and every
  probe on "Run self-check again"; a panicking probe is reported as failed.
- Probes: "Cryptography self-test" everywhere; "Key derivation speed" (Argon2id with that
  platform's profile) on desktop and mobile. There is no timing probe on web, where Argon2
  would block the UI thread.
- `cargo run --release -p pd-crypto --example kdf_timing [runs]` times both profiles.
- CI: the core cross-target job also checks `pd-crypto`, and has a new 32-bit
  `armv7-linux-androideabi` row.

**Evidence (local)**
- `cargo xtask ci`: all gates pass. 124 tests, 12 crates, `cargo deny` clean, layers OK.
- Test vectors: every known answer matches. Each was first cross-checked against OpenSSL 3
  (Python `cryptography` and `hashlib`), and a test proves each comparison detects a wrong
  answer. AES-GCM rejects every single-bit change to an envelope, a wrong key and truncation.
- No secret type implements `Debug` or `Display`: `tests/no_secret_leaks.rs` checks this at
  compile time, with a positive control. Adding `#[derive(Debug)]` to `SecretBytes` made it
  fail, as intended.
- Cross-target `cargo check` of the core and crypto crates passes for armv7 and aarch64
  Android, iOS, macOS and Windows. The wasm web build passes.
- Web (Chromium, real wasm build): "Cryptography self-test" passes at startup
  (`docs/evidence/m0.6-web-crypto-self-test-wasm.png`).
- Desktop (Linux, Xvfb, release): "Run self-check again" adds "Key derivation speed: Argon2id
  desktop profile (64 MiB × 3 passes): 158 ms", 6 of 6 checks pass
  (`m0.6-desktop-full-self-check-kdf-timing.png`).
- Argon2id timing (`kdf_timing`, release, 7 runs, Xeon 2.1 GHz container, one core per
  derivation):

  | Profile | Cost | Min | Median | Max |
  |---|---|---|---|---|
  | mobile | 19 MiB × 2 | 17 ms | 17 ms | 27 ms |
  | desktop | 64 MiB × 3 | 138 ms | 148 ms | 171 ms |

**Bugs found and fixed**
- `cargo deny` flagged RUSTSEC-2026-0620 in `curve25519-dalek` 4.1.3 (from `ed25519-dalek` 2).
  Upgraded to `ed25519-dalek` 3.0 (`curve25519-dalek` 5.1, patched) instead of waiving it;
  every RFC 8032 vector still passes, and `sha2` moved to 0.11 so only one copy is built.
- The wasm build caught a 64-bit assumption (`1 << 36` as `usize`); it is now a
  `MessageTooLong` error, and CI checks a 32-bit Android target.
- Diagnostics: the self-check names did not line up (the status label took a share of the
  spare width). The status column is now fixed, and the card is titled "Self-check" because it
  also shows on-request results.

**CI (commit c1b61e2)**: all 14 jobs green. This includes the Linux, Windows and macOS gates
(which run the KATs and the no-leak test), `cargo-deny`, Android, iOS, web (wasm with
`getrandom`'s `wasm_js` backend), and `pd-crypto` cross-checks on aarch64 and 32-bit armv7
Android, iOS, macOS and Windows on ARM.

**Still open**
- Argon2 timing on a low-end phone (the gate) needs a physical device; this environment has
  no Android emulator. On the phone: Health › Run self-check again › "Key derivation speed".
  A typical low-end phone is roughly 5–10× slower per core than this container, so an estimated
  85–170 ms for the mobile profile (not measured); the probe fails above 2 s.

## 0.7: Vault and encrypted storage (complete; iOS verified on the simulator in run 47671922587)

**Built** (ADR 0007)
- `pd-ports`: `VaultPort` (`wrap`, `unwrap`, `info`) and an async `KeyValueStore`.
  `HealthProbe::run` now returns a future, and `pd-app` reports a probe that panics, whether
  while creating its future or while running it, as failed.
- `pd-storage`: `EncryptedDb` on SQLCipher 4.20.0 (SQLite 3.54.1, OpenSSL built from source)
  with FTS5, and `sqlite-vec` 0.1.9 compiled in.
  - Opening checks the cipher, then the key. A wrong key reports "does not match"; the file is
    never recreated.
  - WAL, `synchronous = FULL`, foreign keys on.
  - Migrations through `user_version`; a file with a newer schema is refused.
  - `status()` runs `cipher_integrity_check`, `quick_check`, and FTS5 and vec0 smoke queries.
  - `LazyStore` opens the database on first use, off the UI thread. The "Encrypted storage"
    probe reports all of the above.
- `pd-vault`:
  - the wrapped key file (`pocketdev.key`, versioned, names its backend), written atomically
    and unwrapped again before use;
  - never creates a new key when data exists;
  - data folder 0700.
- Vault per platform:

  | Platform | Vault | Crate |
  |---|---|---|
  | Android | non-exportable Keystore AES-GCM key (JNI) | `pd-platform-android` |
  | iOS, macOS | Keychain KEK (not synced) + AES-GCM | `pd-platform-apple` |
  | Windows | DPAPI | `pd-platform-windows` |
  | Linux | KEK file (0600) | `pd-vault` |

- `pd-platform-sqlite`: registers `sqlite-vec` as a static auto-extension. It is the stack's
  only new `unsafe` block, with the real C signature and a written safety argument.
- Web (`pd-platform-web`): IndexedDB records sealed with AES-256-GCM under a non-extractable
  WebCrypto key; namespace and key are authenticated; a write counts only once its
  transaction commits. The web probe does a real put, raw-record inspection, get and delete.
- Android logs now go to logcat (tag `PocketDev`), with one line per self-check result.
- CI:
  - the Android job boots an x86_64 API 34 emulator and runs the app twice
    (`platforms/android/ci-smoke.sh`);
  - the Apple job now builds the simulator app ad-hoc signed and runs it twice on a simulator
    (`platforms/ios/ci-smoke.sh`).

**Evidence (local)**
- `cargo xtask ci`: all gates pass. 137 tests, 19 crates, `cargo deny` clean, layers OK.
- Gate tests (`pd-storage/tests/encrypted_db.rs`, real files):
  - **Unreadable without the key:** no plaintext marker and no namespace in the database or
    WAL file, and no SQLite header. Plain SQLite gets `NotADatabase`; a wrong key gets
    "does not match"; the right key still reads the value.
  - **Integrity:** passes on a clean file. A byte flipped inside page 2 is caught
    (SQLCipher: "hmac check failed for pgno=2").
  - **Status:** WAL, schema 1, FTS5 match and vec0 nearest-neighbour queries pass, and leave
    no tables behind.
  - **Newer schema:** refused, not downgraded.
  - **Full stack:** across a restart the value comes back. With the key file deleted, the
    store reports "missing" instead of making a new database.
- Vault tests: purpose binding, tampering, a foreign KEK and truncated files are all
  rejected, and the KEK file is 0600.
- Desktop (Linux, Xvfb, release), two launches on the same data folder:
  - "Encrypted storage: PASS: SQLCipher 4.20.0 (openssl), WAL, schema 1, integrity OK,
    FTS5 + vector search OK; key: Software key file (key file protected by file permissions
    only)";
  - screenshots `m0.7-desktop-storage-first-run.png`, `m0.7-desktop-storage-restart.png`.
- Web (Chromium, real wasm build):
  - The data key is an AES-GCM 256 `CryptoKey`, `extractable: false`. `exportKey` is refused
    (`InvalidAccessError`), and the same key survives a reload.
  - The probe passes: "IndexedDB, AES-256-GCM (WebCrypto, non-extractable key): encrypted
    write, read and delete OK" (`m0.7-web-storage-health.png`).

**CI**
- Commit 11539c7: all 14 jobs green.
  - Windows: `dpapi::tests::round_trip_and_purpose_binding`.
  - macOS: `keychain::tests::create_reload_and_delete`.
  - The storage gate tests pass on Linux, Windows and macOS.
- Commit ebd79ce: all 14 jobs green, including the **Android emulator** run. Both launches log:
  - "Cryptography self-test: PASS";
  - "Encrypted storage: PASS (SQLCipher 4.20.0 (openssl), WAL, schema 1, integrity OK,
    FTS5 + vector search OK; key: Android Keystore (key held by the OS key store))".

  The second launch reopened the existing database. In the app's private folder,
  `pocketdev.db`, its WAL files and the 84-byte `pocketdev.key` are all `-rw-------`.
- Commit 0d8b20c (iOS simulator run): **not run** at the time (GitHub billing). It ran later,
  with the 0.8 code: see "CI: the first full run after billing" in the 0.8 section.

**Bugs found and fixed**
- `sqlite-vec` was registered after the connection opened (auto-extensions only reach later
  connections). Registration now happens before every open.
- The Keychain create closure could have stored an empty secret if key generation failed. The
  key is now generated before the Keychain is touched.
- The data folder was 0755 and the database files 0644. The folder is now 0700, and a test
  checks it.
- The Android emulator could not boot: the runner had 4.4 GB free and the emulator needs
  7.4 GB. The job now frees disk first.
- `cargo deny` rejected `sqlcipher-src`'s licences ("blessing", WTFPL). An exception now
  covers that crate only.

**Still open**
- iOS: verified on the simulator (run 47671922587, with the 0.8 code). Not yet on a device.
- Physical devices: not tested yet. Hardware backing (StrongBox, Secure Enclave) is not
  claimed.
- Settings are not stored yet; that is 0.8.

## 0.8: Settings persistence and Stage 0 sign-off (built and verified locally; sign-off waits on CI and devices)

**Built** (ADR 0008)
- Settings (theme family, Light/Dark, reduced motion):
  - one atomic record, `settings/ui.v1`, through `KeyValueStore`: SQLCipher on native,
    IndexedDB + WebCrypto on the web;
  - restored on cold start, with no theme animation at launch;
  - saved by a single writer task that keeps only the newest value, and only after saved
    data has been read;
  - a choice made before the restore finishes wins;
  - a storage failure is shown on Themes ("Not saved: …") and is never fatal.
- Diagnostics:
  - **Current health** (the latest self-check only) and **Incident history** are separate
    cards;
  - incidents are failed checks merged per check (count, first and last seen), capped at
    50, and stored in `diagnostics/incidents.v1`;
  - **Copy report** and **Export** produce a sanitised report (`.txt` and `.json`,
    `format: 1`). Every string is redacted again, and logs are limited to the last 50
    warnings and errors.
- New ports: `Clipboard` (asynchronous; a refusal is reported, never claimed as a copy) and
  `ReportExporter`.
  - Native: the window's own clipboard, and `FolderExporter` (atomic writes to Downloads or
    `<data>/reports`; names containing a path are refused).
  - Web: `WebClipboard` (`navigator.clipboard`) and `DownloadExporter` (Blob downloads).
- `Timestamp::to_utc_string` (RFC 3339, tested against known instants, including 2100, which
  is not a leap year, and dates before 1970).
- The Android and iOS smoke tests also require "settings restored" on both launches.

**Evidence (local)**
- `cargo xtask ci`: all gates pass. 161 tests, `cargo deny` clean, layers OK (19 crates),
  colours OK. Clippy is clean for `wasm32-unknown-unknown` too.
- New tests:
  - **Settings:** every one of the 40 appearance × reduced-motion combinations round-trips;
    the stored form is pinned; bad parts fall back one setting at a time.
  - **Controller:**
    - saved values are restored on start, and the restore writes nothing;
    - eleven rapid changes give one writer and one write of the last value;
    - a choice made before the restore wins, and nothing is written early;
    - a storage failure leaves the session working;
    - incidents survive a restart through the store;
    - copy and export work, and a second request while one is running is ignored.
  - **Report:** an `sk-ant-` key, a Bearer token and `GITHUB_TOKEN=` reach neither format;
    the JSON parses with `serde_json`.
  - **Real-stack end-to-end** (Tokio executor, redacting logger, log ring): the copied report
    has both sections and masks `api_key="…"`.
  - **Exporter:** files are written atomically; a name containing a path is refused.
- **Desktop** (Linux, Xvfb, release build, its own data folder):
  1. Chose Emerald Forest, then Light, then reduced motion; the status read "Saved on this
     device, encrypted" (`m0.8-desktop-theme-chosen-saved.png`).
  2. Killed the process and started again. The log said "settings restored (saved values)",
     and the first frame was Emerald Forest · Light (`m0.8-desktop-cold-start-restored.png`).
     No data file contains "emerald" or "theme.family".
  3. **Copy report**: `xclip -o` returned the 20-line report.
  4. **Export**: wrote `pocketdev-health-….txt` and `.json`, and the JSON parses
     (`m0.8-health-report-sample.txt`, `.json`; `m0.8-desktop-health-current-history-report.png`).
  5. Hid `pocketdev.key`:
     - Current health shows "Encrypted storage: FAIL … key file is missing";
     - Incident history records it;
     - Themes says "Not saved: …" (`m0.8-desktop-lost-key-incident.png`,
       `m0.8-desktop-lost-key-not-saved.png`);
     - no new key or database was created.

     With the key restored, the saved appearance came back.
  6. Keyboard: Tab moves a visible focus ring through Copy → Export → the top bar, and
     Return activates the focused button.
- **Web** (Chromium, wasm release build):
  - Arctic Cyan · Light survived a reload ("settings restored (saved values)",
    `m0.8-web-restored-after-reload.png`).
  - The IndexedDB record `settings/ui.v1` is 90 bytes with no plaintext.
  - The browser clipboard received the 749-character report.
  - Export produced two downloads, and the JSON says `"platform": "Web"`.
  - A refused clipboard write shows "Copy failed: the browser refused: NotAllowedError …"
    (`m0.8-web-copy-refused-reported.png`).
- Theme gallery re-rendered: all 20 appearances (`m0.8-theme-gallery-20-appearances.png`).

**Bugs found and fixed**
- **Web copy did nothing while the app said "copied".** Slint's web backend has no clipboard.
  Fixed with a browser clipboard adapter, and by making the port asynchronous so failures
  surface.
- **Wrapped check details were covered by the "Run self-check again" button.** An explicit
  `min-height` on the row layout made it ignore the wrapped text's height. The minimum height
  is now on the status column.
- **The Home screen still said "milestone 0.6".**

**CI (commit 181c52f): not run** at first (GitHub billing).

### CI: the first full run after billing (2026-12-06)
The repository was made public, so GitHub-hosted runners are free. Full runs (Tier 2, started
by hand):

| Run | Commit | Result |
|---|---|---|
| 47668580297 | 5ea8e98 | 14 of 15 jobs passed: the Windows and macOS gates, Android emulator, all cross-targets, the theme gallery, web and supply chain. **`apple` failed**: the app's output never reached the log, so the cause was invisible. |
| 47669969509 | 8bf87e6 | Same 14 passed. The smoke script now writes the app's output to files, and the diagnostics showed the real failure: the app started and rendered, but the **Keychain refused it: errSecMissingEntitlement (-34018)**. Storage reported "Encrypted storage: FAIL … settings will not be saved" and did not fall back to plaintext. |
| **47671922587** | **0ed85c0** | **All 15 jobs passed.** |

**The iOS fix (0ed85c0).** Xcode embeds simulated entitlements (an application identifier and a
Keychain access group) when it links a simulator app. Cargo links our executable, so nothing
added them. `apps/mobile/build.rs` now embeds `platforms/ios/Simulator.entitlements` in
simulator builds only. Device builds get their entitlements from real code signing and are
unchanged.

**iOS simulator result (iPhone 16e), both launches:**
- "Cryptography self-test: PASS";
- "Encrypted storage: PASS (SQLCipher 4.20.0 (openssl), WAL, schema 1, integrity OK, FTS5 +
  vector search OK; key: Apple Keychain (key held by the OS key store))";
- "self-check passed".

Launch 2 reopened the existing database with the Keychain-held key. The data container holds
`pocketdev.db`, its WAL files and the 81-byte `pocketdev.key`. Both launches log "settings
restored (first run: defaults)": nothing changes the theme in this test, so nothing was saved.
Restoring a saved choice is verified on desktop, web and the Android emulator.

### Stage 0 sign-off: the roadmap's Every-Build Checklist

| Checklist item | Stage 0 status | Evidence |
|---|---|---|
| Build, clippy (`-D warnings`), tests, Slint compilation across targets | **Pass.** The full 15-job matrix is green on 0ed85c0: the Linux, Windows and macOS gates, all cross-targets, the Android emulator and the iOS simulator. | run 47671922587; `cargo xtask ci` (161 tests); wasm clippy |
| Adaptive UI, centre alignment: phone, tablet multi-pane, desktop, TV focus, 200% text, one title, no stuck overlays | **Pass in the headless test and on desktop and web.** Not yet on a physical phone, tablet or TV. Arrow keys move between destinations (D-pad); Tab and Return traverse and activate controls inside screens. D-pad traversal inside screens on a real TV is not tested. | `adaptive_layout` test; 0.5 evidence; 0.8 keyboard run |
| 20-appearance theme audit | **Pass.** WCAG, ΔE and dark-hue tests for all 20; the gallery reviewed by eye again in 0.8; `check-colors` finds no hard-coded colours. | `theme_engine` test; `m0.8-theme-gallery-20-appearances.png` |
| Diagnostics and truthfulness: worker threads, no UI freeze, current health separate from incident history, sanitised `.txt`/`.json` copy and export | **Pass** on desktop and web. Phones export to the app's private folder; "Copy report" is the way out until a share sheet exists. | controller and end-to-end tests; 0.3 executor timing; 0.8 desktop and web runs |
| Security and privacy: SQLCipher, OS keystore, `pd-crypto` self-tests, `before_tool_callback` gates, no plaintext secrets | **Pass where it applies.** SQLCipher and crypto self-tests on every run; DPAPI and Keychain tested in CI; Android Keystore on the emulator. `before_tool_callback`: **not applicable** in Stage 0 (there are no agent tools yet; it starts with the agent stages). Redaction is tested on logs, reports and exports. | 0.6 and 0.7 evidence; report tests |
| Honest verification | **Pass.** Every claim above has a test, log or screenshot; what is not verified is listed below. | this log |

**Stage 0 is not signed off yet.** Still needed:
1. ~~A green full matrix including the iOS simulator~~: done (run 47671922587).
2. Physical devices (FOUNDATION_PLAN: needs your hardware):
   - an Android phone: Argon2 timing, Keystore, a cold-start restore after changing the theme;
   - Stage 1 on the Android phone: the workspace terminal on `/system/bin/sh` (the
     `pd::terminal` "terminal draw" line from the log), touch scrolling, long-press selection,
     and the extra-keys row with the on-screen keyboard up;
   - an iPhone or iPad;
   - Windows and macOS runs of the app itself (their tests already pass in CI);
   - TV D-pad inside screens.
3. Open decisions (yours): the iOS icon alpha, the Slint licence (ADR 0002), and the commit
   author identity.

## Project safety and CI budget (2026-12-06)
GitHub Actions stopped starting jobs: this private repository used about 2,125 billed minutes
from 1 to 6 December (14 full 14-job runs; macOS bills at 10×). `docs/PROJECT_SAFETY_PLAN.md`
records the plan:
- CI now has two tiers: Linux-only on every push, and a full run (Windows, macOS, iOS
  simulator, Android emulator) started by hand once per milestone;
- docs-only pushes no longer trigger CI;
- an opt-in pre-push hook runs `cargo xtask ci`;
- milestone tags `m0.1`–`m0.8` are planned as restore points. The cloud session cannot
  push tags (refused, HTTP 403); the plan lists the commands.

Update: the repository is now **public**, so Actions minutes are free. The first full run
then passed in all 15 jobs (run 47671922587, after two iOS fixes).

Still needed from you: a mirror clone on your own computer, pushing the tags, and protecting
`main`.

## S1: Spikes (three answered, one waiting on a device)
Full report: `docs/spikes/S1-report.md`; decisions: ADR 0009. Spike code lives in `spikes/`, a
new layer: a spike may use anything, and `check-layers` rejects any product crate that depends on
one. The Android experiments sit behind the mobile app's `spikes` feature, which only the CI APK
enables.

| Spike | Result | Evidence |
|---|---|---|
| S1.1 Android W^X | **Answered.** On Android 14: a packaged program runs from `nativeLibraryDir`; the same file in writable storage is refused (EACCES); proot runs from `nativeLibraryDir` as fake root; **the refused file runs through proot**. proot start-up: median 204 ms (emulator). | full CI runs 47676037911 and 47677980386 (15/15 jobs each) |
| S1.2 Terminal renderer | **Answered: one raster image per row (renderer C).** Exact grid. Typing frame p95 0.16–0.25 ms; streaming close to the best. Slint `Text` drifts off the grid unless corrected and always draws ligatures (`-->`). | `docs/evidence/s1.2-benchmark.md`, `s1.2-renderer-*.png` |
| S1.3 Web gateway | **Answered.** A real `bash` runs in the browser through the Slint/wasm client. Keystroke echo median 0.9–1.0 ms on loopback. Wrong token, input before auth and a foreign `Origin` (HTTP 403) are refused. | `spikes/gateway/tests/session.rs`; `spikes/web-terminal/scripts/run-e2e.sh`; `s1.3-web-terminal.png` |
| S1.4 iOS on device | **Waiting on you**: needs a Mac, an iPhone and an Apple ID. Steps and checklist are in the report. The simulator passes in CI. | — |

**Bugs and surprises found**
- Termux's proot also needs `libandroid-shmem.so`. The first emulator run could not link proot
  until it was packaged as well.
- Slint `Text` uses the font's fractional advance (8.4 px on an 8 px grid), so runs drift; fixed
  for the comparison with `letter-spacing`.
- `ab_glyph`'s `pt_to_px_scale` assumes 96 dpi points; em-based scaling is needed to match Slint.
- A cross-origin test page on `about:blank` never reached the gateway, because Chromium dropped
  it first. The test now uses a real second origin (`http://localhost:8080`), and the gateway
  logs the refused origin.
- The disk allowance filled up (57 GB of build output). Cross-target build caches were cleared.

**Local gate:** `cargo xtask ci` passes (23 crates; layer and colour checks now cover `spikes/`).

**CI:** full run 47677980386 on commit ff9effe: all 15 jobs green. The spike
crates build and pass on the Linux, Windows and macOS gates, and the Android experiments repeat
with the same results (proot start-up median 264 ms this run, 204 ms before: the emulator varies).

**Still open:** phone measurements (proot start-up on ARM64, terminal frame times), S1.4 on an
iPhone, and the Stage 0 device checks listed above.

## Stage 1: Terminal foundation
Plan (each step: build, tests, CI, a record here):

| Step | What | Status |
|---|---|---|
| 1.1 | Terminal model: `pd-terminal` (domain) | **Done** (CI run 47681495667 green) |
| 1.2 | Renderer C in `pd-ui-slint`: `TerminalSurface`, theme palette, scale factor, cursor, selection, faster blending, frame-time probe | **Done** (full CI run 47683484959: every job green; the gallery job was cancelled by the 1.3 push and passed in 1.3's run) |
| 1.3 | Local sessions: `pd-pty` (infrastructure) and a terminal screen on desktop; Android `/system/bin/sh` | **Done** (full CI run 47685562497: 14/14 jobs green, including the gallery, the Android APK and emulator run with `pd-pty`, and the iOS, macOS and Windows checks) |
| 1.4 | Web: bind the terminal to the remote session (gateway protocol from S1.3) | **Done** (full CI run 47704554707: 14/14 green, including the web e2e; Android passed on a re-run after a Maven Central 429) |
| 1.5 | Input on every platform: keyboard, touch selection, paste, extra-keys row on phones | **Done** (full CI run 47706440921: 14/14 green; touch still needs a phone check) |

### 1.1 Terminal model (2026-12-06)
`crates/domain/pd-terminal`, decided in ADR 0010.
- **Choice: our own screen on `vte`.** `alacritty_terminal` 0.26 does not build for the web
  (`polling does not support this target OS`), and the web client needs the same model.
- **Features:**
  - primary and alternate screens, and a 10,000-line scrollback ring with a viewport that stays
    put while output arrives;
  - scroll regions, origin mode, insert mode, tabs;
  - SGR with 16, 256 and true colour (`;` and `:` forms), wide characters, the DEC
    line-drawing set;
  - cursor shapes, mouse, focus and bracketed-paste modes;
  - damage tracking for renderer C;
  - selection (cell, word, line), kept on its text while output scrolls;
  - key, paste, mouse and focus encoding (xterm).
- **Safety:**
  - sizes, scrollback, replies and titles are bounded;
  - OSC 52 (clipboard) and title or window reports are ignored;
  - paste removes control characters, so pasted text cannot break out of bracketed paste.
- **Checks:**
  - 65 tests, including a randomised 60,000-piece stream with resizes, scrolling and selection,
    which checks that the cursor stays on screen and wide characters keep their spacers;
  - builds for `wasm32-unknown-unknown`, added to the cross-target CI job;
  - **differential test against tmux:** real programs run in tmux, their raw output is
    replayed through `pd-terminal`, and the screen text and cursor must match:
    - the programs: `ls --color`, `less` (also scrolled), `vim` (open, edit, split, quit),
      `top` and a scroll region;
    - 11 of 11 match;
    - this now runs in the Linux CI gate.
- **Found on the way:**
  - The first tmux run differed on vim, but that was the harness: tmux ran without a UTF-8
    locale, so vim wrote raw bytes. With `LANG=C.UTF-8`, it matches.
  - tmux reports a pending wrap as column 80; our model keeps xterm's last-column-plus-flag.
    These are the same state.
- **Known gaps** (ADR 0010):
  - combining marks are dropped;
  - rows are not re-wrapped on resize;
  - DCS (Sixel) is ignored.

**Local gate:** `cargo xtask ci` passes (24 crates).

### 1.2 Terminal renderer (2026-12-06)
`pd_ui_slint::terminal`, decided in ADR 0011.
- **What it draws:**
  - one image per row, at the window's scale factor and shown pixel for pixel;
  - the theme's terminal palette, following theme transitions frame by frame;
  - bold, dim, underline, strike-through, inverse, hidden and reverse video;
  - the selection, and block, underline and bar cursors (an outline without focus; blinking
    redraws one row);
  - a missing glyph as a box of the right width.
- **What it redraws:**
  - only damaged rows, plus the rows the cursor left and entered;
  - scrolls move images in the model and are not redrawn.
- **Speed** (`docs/evidence/stage1.2-renderer-benchmark.md`): 2.0–4.2× faster than the spike's
  renderer C on the same output. Typing costs 20–42 µs per frame; the slowest case, a full
  200×60 redraw, takes 6.6 ms.
- **Frame-time probe:** the renderer keeps the last 240 drawing times. The workspace terminal
  logs `terminal draw: p50 …, p95 …` (target `pd::terminal`) every 240 updates. That line is
  what to read on a phone.
- **In the app:** the Workspace screen's terminal is now the real renderer, showing a demo
  transcript until 1.3 connects a session.
  - It fits its grid to the pane at every size class: 38 columns at 360 px, more on wider
    windows.
  - Screen readers get the screen text.
- **Checks:**
  - 15 pixel and behaviour tests;
  - `examples/terminal_snapshot.rs` renders the renderer alone (`docs/evidence/stage1.2-terminal-2x.png`);
  - the layout gallery shows it in the app (`docs/evidence/stage1.2-workspace-1024.png`);
  - the web app still builds for wasm32.
- **Found on the way:**
  - The demo's line-drawing box looked broken in the gallery, but a pixel dump showed the
    renderer was right: the transcript's middle line was one cell wider than its top and
    bottom.
  - The layout test finds the pane by the accessible label "Terminal", so the caption stays
    "Terminal".
  - The disk allowance filled up again; the release, wasm and Android build caches were
    cleared.
- **Known gaps:** no fallback font for CJK or emoji (drawn as boxes), and italics are drawn
  upright.

**Local gate:** `cargo xtask ci` passes.

### 1.3 Local sessions (2026-12-06)
- **Port** (`pd-ports`): `PtyLauncher` starts a program in a pseudo-terminal; `PtySession`
  writes, resizes and kills it; `PtyOutput` receives its output and its exit.
- **Adapter** (`crates/infrastructure/pd-pty`, on `portable-pty`):
  - `openpty` on Linux, macOS and Android, `ConPTY` on Windows; on the web it returns
    `Unsupported`;
  - the shell is `$SHELL` (else `/bin/sh`), `%COMSPEC%` on Windows, `/system/bin/sh` on Android;
  - sets `TERM=xterm-256color`, `COLORTERM=truecolor` and `TERM_PROGRAM`;
  - one reader thread per session; the program is killed when the session is dropped.
- **Console** (`pd_ui_slint::terminal::console`): joins a session to a `pd_terminal::Terminal`.
  - The reader thread leaves output in an inbox **bounded at 1 MiB**. When it is full the
    reader waits, so a program that floods the terminal slows down instead of filling memory.
  - The UI thread is woken once per batch (`invoke_from_event_loop`), not once per read.
  - When the program ends, the screen says so, and Enter starts a new shell.
- **Input:** keys go through `terminal::keys::map_key` and `pd_terminal`'s xterm encoding.
  - Ctrl+Shift+C / ⌘C copies the selection.
  - Ctrl+Shift+V / ⌘V pastes, as bracketed paste when the program asked for it.
  - Shift+PageUp/PageDown scrolls the history; the mouse wheel scrolls it too.
  - Ctrl+Tab leaves the terminal.
  - Pressing and dragging selects; a double click selects a word.
  - Focus changes are reported to programs that ask for them.
- **Apps:** the desktop app attaches the local shell. Android attaches `/system/bin/sh` with
  `HOME` in the app's data directory. iOS keeps the demo transcript (no local programs there); the web connects in 1.4.
- **Checks:**
  - `pd-pty`: 6 tests against real programs (a shell evaluates input; the program sees
    `TERM` and the size; exit codes; dropping a session ends the program; a missing program
    is an error; the default shell exists);
  - console: 8 tests (backpressure, batching, exit, restart);
  - key mapping: 5 tests;
  - `tests/terminal_input.rs`: end to end through the window with a fake shell. It clicks
    into the terminal, types `ls`, Enter and Up, and checks the shell received
    `ls\r\x1b[A`. It also checks the shell's output reaches the screen and that Enter
    restarts it after exit.
  - **The real desktop app** under Xvfb with a real `bash` (`docs/evidence/stage1.3-desktop-bash.png`):
    - `echo pd-$((6*7))` printed `pd-42`;
    - colours and `ls --color` show, and a long command wraps;
    - `vi` opened full screen, and after `:q` the shell's screen came back;
    - `exit` showed the message, and Enter started a new shell.
  - `pd-pty` was added to the cross-target CI checks (Android, iOS, macOS, Windows, wasm32).
- **Found on the way:**
  - Clicks never reached the terminal. The pane's layout used `alignment: start`, so the
    grid stayed at its minimum height; the bottom half of the pane was not part of it, and
    the test clicked there. The grid now fills the pane.
  - The workspace used Slint's deprecated `viewport-width/height`; it now uses
    `content-width/height`.
- **Still to do** (1.5): mouse reporting to programs, touch selection, the extra-keys row.

**Local gate:** `cargo xtask ci` passes (25 crates).

### 1.4 Web terminal through the gateway (2026-12-06)
Browsers cannot start programs, so the web app's terminal is a shell on a machine the user
controls, reached through the S1.3 gateway.
- **Adapter** (`pd_platform_web::gateway`):
  - `GatewayPty` implements the same `PtyLauncher` port as `pd-pty`. The console, renderer
    and input code are shared unchanged with desktop and Android.
  - Sessions follow the S1.3 protocol:
    - auth first;
    - then the size, and again on every resize;
    - terminal bytes in binary frames.
  - Keys typed while the socket is still connecting are queued (at most 64 KiB) and sent
    after auth.
  - Browser objects are not `Send`, so sessions hold an id into a per-thread table, with
    no `unsafe`.
- **Settings and the token:**
  - The page is opened as `…/#token=<token>&gw=wss://host:port`. A fragment is never sent
    with HTTP requests.
  - The app removes the fragment from the address bar and history as soon as it is read.
  - The token must be letters, digits or `-_.~` (at most 256), so it cannot change the JSON
    auth message.
  - A gateway that is not `ws://` or `wss://` is refused, not silently replaced by the
    default.
  - The token never appears in `Debug` output.
  - Without a fragment, the workspace keeps the demo transcript.
- **On the web the inbox does not wait.** Output arrives on the browser's only thread, so
  waiting would freeze the page, and a browser cannot pause a WebSocket. The gateway's
  1 MiB message cap is the bound for now; real flow control is part of Stage 2's gateway
  work.
- **Exit:** when the gateway closes the socket, the terminal says "The session ended", and
  Enter reconnects. The reason (`shell exited`, `authentication required (1008)`) goes to
  the browser console. The message for programs ending without a code was "The program
  was stopped", which was wrong for a normal exit over the gateway.
- **Checks:**
  - 4 unit tests: the fragment, refused tokens and gateways, the token hidden from `Debug`,
    and the resize message.
  - `apps/web/scripts/terminal-e2e.sh`: the built web app in headless Chromium, its
    terminal connected through the gateway to a real `bash`. Five checks pass:
    - the token is gone from the address bar;
    - output appears, and the shell sees the pane's size (`tput`: 38×26);
    - `exit` ends the session and Enter opens a second one;
    - no page errors;
    - a wrong token is refused (`authentication required`).
  - Screenshot: `docs/evidence/stage1.4-web-terminal.png`.
  - The e2e is now a step of the CI `web` job, with its log uploaded.
- **Known gaps:**
  - The gateway is still the S1.3 spike: loopback, no TLS, a single token. Stage 2 makes a
    real one.
  - The terminal shows why a session ended only in the console.

**Local gate:** `cargo xtask ci` passes.

### 1.5 Input on every platform (2026-12-06)
- **Gestures** (`terminal::gesture`): a state machine that turns pointer events into effects,
  tested without Slint (6 tests).
  - **Mouse:** when the program asks for mouse reports (vim `mouse=a`, htop, tmux), presses,
    drags, releases and motion go to it in its encoding. Otherwise dragging selects and a
    double click selects a word. Shift always selects, as in xterm. A press that was reported
    always gets its release reported, even if Shift came down in between.
  - **Touch** (told apart by Slint's `touch-finger-id`):
    - a drag scrolls by whole rows;
    - a long press (500 ms) selects a word, and dragging after it extends the selection;
    - a tap clears the selection, or clicks when the program asked for the mouse.
- **Wheel and touch scrolling** go to the program as wheel reports when it asks for the
  mouse. On the alternate screen without mouse mode (less, man), they become arrow keys.
  Otherwise they scroll the history. At most 10 rows per step; a remainder is dropped when
  the direction changes.
- **Extra-keys row** for phones (`ExtraKeyButton`): two rows of six.
  - Row one: Esc | ~ / ↑ -. Row two: Tab, Ctrl, Alt, ← ↓ →.
  - The row appears the first time the terminal is touched, so desktops never show it.
  - Ctrl and Alt latch for the next key, typed or on the row, and are shown latched.
  - The keys take no focus, so the on-screen keyboard stays up.
  - Screen readers get names ("Control, for the next key") and the latched state.
- **Checks:**
  - `tests/terminal_input.rs`, through the window:
    - without mouse mode, clicks are not sent and the wheel scrolls the history;
    - on the alternate screen the wheel sends ↑/↓;
    - with SGR mouse mode a click sends `ESC[<0;…M` then `…m`, and the wheel sends `ESC[<64;…`;
    - Shift+click is not reported;
    - latched Ctrl + `c` sends 0x03 once, then lets go;
    - Esc and `~` from the row arrive.
  - **The real desktop app with real programs:**
    - in `vim -c "set mouse=a"`, a click on line 3 moved vim's cursor there
      (`docs/evidence/stage1.5-vim-mouse.png`);
    - the wheel scrolled `less`, and quitting restored the shell.
  - Layout gallery: new shot `compact-360-workspace-touch` with the row, Ctrl latched
    (`docs/evidence/stage1.5-extra-keys-360.png`).
- **Found on the way:**
  - The first row of 12 keys gave 24 px targets at 360 px, too small for a finger; it is now
    two rows (keys about 48×36 px).
  - A wheel step after a change of direction was swallowed by the old remainder.
  - Slint's testing platform can be installed once per test binary, so the terminal's input
    scenarios run from one test.
- **CI:** the 1.4 run's Android job failed on HTTP 429 from Maven Central while Gradle
  packaged the APK (the Rust build had passed). The job was re-run. The Android job now
  caches Gradle downloads (`setup-java` `cache: gradle`) and retries the packaging once
  after 60 s.
- **Needs a phone** (Slint has no public touch events to test headless): touch scrolling,
  long-press selection, and the extra keys with the on-screen keyboard. They are now in the
  physical-device list under "Stage 0 is not signed off yet".

**Local gate:** `cargo xtask ci` passes; the web target passes clippy.

**Stage 1 is complete** (full CI runs 47681495667, 47685562497, 47704554707, 47706440921).
Still open on devices: the terminal on an Android phone (frame times, touch, extra keys) and
on an iPhone (no local programs there; the web-style remote terminal comes with 2.4).

## Stage 2: Sessions and execution environments
The plan says: Session + `ExecutionEnvironment` trait, the trait in `pd-ports`, and a
`RemoteGateway` implementation for the web. In steps:

| Step | What | Status |
|---|---|---|
| 2.1 | Session domain model (`pd-session`) and the `ExecutionEnvironment` port | **Done** (full CI run 47709201475 green) |
| 2.2 | This device as an environment (`pd-exec`): terminals through `pd-pty`, and commands run to completion with bounded output, a timeout and cancellation | **Done** (full CI run 47709201475 green, including the Android, iOS and Windows checks) |
| 2.3 | Several sessions in the workspace: tabs to open, switch and close; the workspace talks to environments, not launchers | **Done** (run 47713068905, 14/14 green) |
| 2.4 | A real gateway in place of the S1.3 spike: a shared protocol crate, flow control, command runs, optional TLS; the web's `RemoteGateway` environment | **Done** (run 47714993944, 14/14 green) |
| 2.5 | Session events in the log (redacted) and open sessions in Diagnostics | **Done** (run 47715946415, 14/14 green) |

### 2.1 Sessions and the environment port (2026-12-06)
- **`crates/domain/pd-session`** (pure):
  - `SessionId` (a typed `Id`);
  - `EnvironmentRef`: a stable key, a kind (`Local`, `RemoteGateway`, `Proot`, `Ssh`) and a
    name;
  - `SessionState`: Starting → Running → Exited/Failed → Starting again, and Closed (final).
    All allowed changes are decided in one function, `can_transition_to`.
  - `Sessions`: the open sessions in tab order and the one in front.
    - At most 8 open.
    - Default titles are numbered ("bash 1", "bash 2") and numbers are not reused while
      sessions are open.
    - When a session closes, the one to its right comes to the front (or the one to its left
      when it was last).
    - Titles, including ones a program sets, lose control characters and are cut at 64
      characters.
  - 7 tests.
- **Port** `pd_ports::ExecutionEnvironment`:
  - `describe()` and `capabilities()` (terminals, commands);
  - `open_terminal()`, the interactive part, as before;
  - `run(CommandSpec, CancellationToken)`, a command run to completion with its own
    standard input, folder, variables, timeout (default 2 minutes) and output limit
    (default 1 MiB per stream);
  - `CommandOutput`: exit code, output, whether it was cut, and the elapsed time;
  - `ExecError`: unsupported, could not start, cancelled, timed out, environment failure.

### 2.2 This device as an environment (2026-12-06)
`crates/infrastructure/pd-exec`, `LocalEnvironment`:
- Terminals go through `pd-pty`.
- Commands run on their own worker thread with `std::process`, so no executor is ever
  blocked.
  - Each output stream keeps at most the limit; the rest is counted as cut.
  - Standard input is written on its own thread, so a command that ignores it cannot stall
    the run.
  - The command is killed at its timeout or when cancelled.
  - If a process the command started keeps the output open after the command exits, the
    result comes back within 0.5 s, marked as possibly incomplete. It is not left hanging.
  - Windows commands open no console window.
- iOS reports both capabilities off: iOS apps cannot start programs.
- **Checks:** 9 tests against real programs:
  - output and exit code;
  - standard input, folder and variables;
  - output capped at the limit;
  - timeout;
  - cancel, and an already-cancelled token;
  - a missing program;
  - a background process holding the output;
  - a terminal through the PTY.
- **Known limit:** killing stops the command, not the processes it started. That needs
  signals to a process group, which `std` cannot send without `unsafe`. It comes with the
  Runtime Manager (Stage 3), in a platform crate. *(Resolved in 3.3.)*
- `pd-session` and `pd-exec` were added to the cross-target CI checks.
- The disk allowance filled up again (41 GB of old builds in `target/debug/deps`);
  `target/debug` was rebuilt from scratch.

### 2.3 Terminal tabs (2026-12-06)
- **The workspace attaches an `ExecutionEnvironment`**, not a launcher: `LocalEnvironment` on
  desktop and Android, and the gateway client on the web. The gateway client now implements
  the port; it reports `commands: false` until 2.4 adds command runs to the protocol.
- **Several sessions, as tabs** (`pd_session::Sessions`, at most 8):
  - The front session's console is the one drawn. The others wait behind it and keep
    reading their programs' output, so nothing is lost and no program stalls.
  - Switching tabs redraws the whole grid (a new `TerminalRenderer::invalidate`).
  - Resizing reaches every session, not only the front one.
  - A tab shows its program's title (OSC 0/2, cleaned), and turns italic when the program
    has ended ("bash 1, ended" for screen readers).
  - Enter restarts an ended program in its own tab.
  - Closing a tab stops its program; the tab to its right comes forward (or the one to its
    left when it was last).
  - After the last tab closes, a notice says so, and Enter or + opens a new session.
- **Keys:**
  - Ctrl+Shift+T (⌘T) opens a tab;
  - Ctrl+Shift+W (⌘W) closes one;
  - Ctrl+PageUp/PageDown switch tabs;
  - Ctrl+T and Ctrl+W alone still go to the program.
- **The tab strip** sits under the caption: tabs between 72 and 160 px wide with elided
  titles, × to close, and + to open. It has tab-list, tab and button roles for screen
  readers. The demo (no environment) shows no strip.
- **Checks:**
  - a `tabs` scenario in `tests/terminal_input.rs` with a fake environment:
    - keys reach only the front session;
    - a session behind gets its title and output;
    - switching by click and by Ctrl+PageDown;
    - a session behind ends and its tab says so;
    - closing kills the program and the right tab comes forward;
    - Enter restarts;
    - closing the last tab leaves the notice, and Enter opens a new one;
    - at most 8;
  - tab shortcut tests in `keys.rs`;
  - **the real desktop app with bash:**
    - three tabs opened with Ctrl+Shift+T;
    - `printf "\033]0;build\007"` renamed one;
    - Ctrl+PageUp, clicking a tab and × all worked;
    - `exit` turned the tab italic (`docs/evidence/stage2.3-desktop-tabs.png`,
      `stage2.3-tab-ended.png`);
  - the web e2e passes unchanged through the reworked gateway client (5/5); the tab took
    bash's own title, "root@vm: ~".

**Local gate:** `cargo xtask ci` passes (27 crates).
**Full CI:** run 47713068905 on the 2.3 commit: all 14 jobs passed.

### 2.4 The gateway, for real (2026-12-06)
The S1.3 spike was one file with an ad hoc protocol. The product now has three parts, and
the spike stays only as the S1.3 record (with `spikes/web-terminal`, which speaks its
protocol).

**`crates/application/pd-gateway-protocol`** (pure) is protocol version 1, shared by both
ends:
- typed messages tagged by `type` (`hello`, `welcome`, `open_terminal`, `run`, `resize`,
  `ack`, `cancel`, `exit`, `result`, `error`);
- unknown fields and malformed messages are refused;
- limits: messages up to 1 MiB, sizes up to 1000 cells, at most 256 arguments of 32 KiB
  with no NUL bytes, stdin up to 1 MiB, output up to 8 MiB per stream, runs up to one hour;
- `Credit` (server) and `Acks` (client) for flow control;
- conversions to and from `CommandSpec`, `SpawnRequest` and `ExecError`;
- 9 tests.

**`crates/infrastructure/pd-gateway`** serves any `ExecutionEnvironment`. The binary is
`apps/gateway` (`pd-gateway`), which serves `LocalEnvironment`:
- **Handshake.** One deadline of 10 s covers TLS, the WebSocket handshake with its `Origin`
  check (HTTP 403), `hello` with the token (constant-time compare) and the request. The
  spike had no deadline before `hello`, so a slow client could hold a slot.
- **Flow control.** The PTY reader blocks once 256 KiB of output is unacknowledged. The
  client acknowledges every 64 KiB that reached its terminal. A flood is paced to the
  client, so neither end buffers without bound and Ctrl+C still gets through.
- **Terminal input** runs on its own thread, because PTY writes can block. At most 1 MiB
  of input may wait for a program that is not reading; past that the connection closes.
- **Exit codes** reach the client. The web console now says "ended with code 7", where it
  could only say "ended" before.
- **Command runs:**
  - stdin follows as binary frames;
  - output comes back in frames tagged stdout or stderr, then `result`;
  - `cancel`, or the client leaving, stops the command;
  - errors map back to `ExecError` (spawn, timeout, cancelled, unsupported).
- **TLS** (rustls with ring) uses PEM files. Any address other than loopback is refused
  without it.
  - ring rather than aws-lc-rs: aws-lc-rs needs CMake on every desktop and carries the
    OpenSSL licence.
  - rustls marks ring's provider deprecated only because it lacks post-quantum key
    exchange.
- **Closing properly.** After its close frame, the gateway reads until the client answers.
  The first web run showed why this matters: when the gateway dropped the socket with the
  client's pipelined request unread, the TCP reset made the browser report 1006, not
  "authentication required (1008)".
- **Other details:** keep-alive pings every 30 s, `TCP_NODELAY`, at most 12 connections,
  and a pause on accept errors. `--token-file` keeps one token across restarts. The log
  goes through the redacting logger and never holds the token.
- **Tests:** 5 unit tests and 10 end-to-end tests with real programs:
  - a foreign or missing Origin gets 403;
  - a wrong token gets close 1008;
  - another protocol version is told so;
  - a terminal echoes input and returns exit code 3;
  - 2 MB of output stops near the window until acknowledged, then arrives complete;
  - an over-acknowledgement is a protocol error;
  - a run returns stdin, stdout, stderr and code 4;
  - a missing program and a timeout are reported;
  - cancelling stops `sleep 30` at once;
  - a run works over TLS with a self-signed certificate, and a plain client gets nowhere.
- **Operator guide:** `docs/GATEWAY.md`.

**Web client.** `GatewayPty` is now `pd_platform_web::RemoteGateway`, which supports both
terminals and commands:
- **Terminals** acknowledge output as it reaches the console and show exit codes.
- **Command runs** use a socket each. The future settles from the socket's handlers. The
  handlers are freed by the future, never inside their own call, which also breaks the
  reference cycle between them. Cancelling sends `cancel`, or settles at once if the
  socket is not open yet.
- **Checks:** `RunCollector` (frames, output limit, errors) has 3 native tests. wasm
  clippy is clean.
- **Not yet exercised in a browser:** command runs. Nothing in the web UI starts one yet;
  the Runtime Manager (Stage 3) will.

**Web e2e** (`apps/web/scripts/terminal-e2e.sh`) now runs `pd-gateway` with a token file.
All 6 checks pass. One is new: `yes | head -c 2000000; exit 7` reaches the end, which only
happens if acknowledgements flow, and the console shows "The program ended with code 7"
(`docs/evidence/stage2.4-web-flood-exit-code.png`). The checks are:
- the token is removed from the address bar;
- two sessions were opened;
- the gateway welcomed the client;
- the flood finished and the session ended;
- no page errors;
- a wrong token is refused with "authentication required (1008)". The token appears in
  no log.

**Local gate:** `cargo xtask ci` passes (30 crates; cargo-deny accepts rustls, ring and
rcgen). `pd-gateway-protocol` was added to the cross-target CI checks.
**Full CI:** run 47714993944 on the 2.4 commit: all 14 jobs passed. That includes the
Windows and macOS gates (ring builds on both), the web job with the new e2e, Android and
the iOS simulator.

### 2.5 Sessions in the log and in Diagnostics (2026-12-06)
- **The workspace reports the open sessions to the application.** The new command
  `AppCommand::SessionsChanged` carries a list of `pd_app::SessionSummary`: title,
  environment kind, state, when it opened, and whether it is in front.
  - The snapshot keeps the list; it is not saved.
  - The workspace sends a report only when something changed, from the same place that
    redraws the tabs.
  - `AppCommand` is no longer `Copy`, because it now carries a list.
- **Diagnostics has an "Open sessions" card.** It lists each tab with its state,
  environment, "in front" and when it opened. A session that has ended is shown muted.
  The presenter has a test.
- **The health report has `OPEN SESSIONS`** (text) and `open_sessions` (JSON). Titles and
  states pass through redaction again. A program sets its own title and can put a token
  there; the report test proves it is masked.
- **Log lines under `pd::session`:** opened (with the environment), running, restarting,
  ended with code N, and closed. A failure is logged as a warning, so it reaches the
  report's "recent warnings". **Titles are never logged**, for the same reason as above.
  Lines name sessions by number ("session 2").
- **Checks:**
  - pd-app's report tests cover order, content, JSON and redaction of a title holding a
    token;
  - the `tabs` UI scenario asserts the controller's snapshot: one session in front after
    closing; eight after filling up, the newest in front.
- **Real desktop app (Xvfb):**
  - Two tabs, the second running `printf "\033]0;build\007"; exit 3`.
  - Diagnostics then showed the running shell and "build: Ended with code 3 · this device
    · in front" (`docs/evidence/stage2.5-diagnostics-sessions.png`).
  - The copied report had `OPEN SESSIONS (2)`.
  - The log had:
    ```text
    session 1 opened (this device)
    session 1 running
    session 2 opened (this device)
    session 2 running
    session 2 ended with code 3
    ```
  - The first run of this check logged "running" without "opened": the session is
    already running when the workspace first reports it. Fixed: a new session always
    logs "opened" first.

**Local gate:** `cargo xtask ci` passes (30 crates).
**Full CI:** run 47715946415 on the 2.5 commits: all 14 jobs passed.

**Stage 2 is complete** (full CI runs 47709201475, 47713068905, 47714993944, 47715946415).
Still open on devices: the Android phone checks and the iPhone (see Stage 1).


## Stage 3: Runtime Manager

The scope: find out which toolchains an environment has and their versions, show them,
and stop a command together with every process it started.

| Step | What | State |
|---|---|---|
| 3.1 | `pd-toolchain`: the catalogue and version parsing | Done |
| 3.2 | The scan through `ExecutionEnvironment::run`, and the Diagnostics card | Done (2026-12-07) |
| 3.3 | Stopping a command's whole process group (Unix), or its Job Object (Windows) | Done (2026-12-07) |

### 3.1 The toolchain catalogue (2026-12-07)

- **New domain crate `pd-toolchain`** (pure, no I/O):
  - `CATALOGUE` lists 12 toolchains in display order: Git, Python, Node.js, Rust, Go,
    Java, pip, npm, Cargo, C compiler, Make and CMake.
  - Each toolchain lists the programs to try, in order. For example:
    - `python3`, then `python`, then `py`;
    - `npm`, then `npm.cmd` (Windows does not find `.cmd` files without a shell);
    - `cc`, then `gcc`, then `clang`;
    - `go version`;
    - `java -version`, which answers on standard error.
  - `Version::parse` finds the first `major.minor[.patch]` in output as different as:
    - `v20.11.1`
    - `go version go1.22.1 linux/amd64`
    - `openjdk version "21.0.2" 2024-01-16`
    - `java version "1.8.0_392"`
    - `gcc (Ubuntu 13.2.0-4ubuntu3) 13.2.0`

    A date or year never counts as a version.
  - `Toolchain::interpret` turns a probe's exit code and output into one of three results:
    - **Found**: with the program and version, and the first output line, cleaned and
      cut to 120 characters.
    - **Failed**: with the reason. The Windows Store's stand-in `python`, which exits with
      9009, is reported as failed rather than found.
    - **Missing**: no program on the list exists.
- 5 tests.

### 3.2 The scan and the Diagnostics card (2026-12-07)

- **`pd-app::toolchains::scan`** runs the probes as commands in the attached environment:
  - each with a 10 s timeout and at most 4 KiB of output per stream;
  - 4 toolchains at a time, so a gateway with limited connections still has room for
    the terminal;
  - results keep catalogue order.
- **How results are classified:**
  - A program that cannot be started means "try the next name".
  - A timeout or a non-zero exit is reported as failed, with the reason.
  - When the environment itself fails (gateway unreachable, unsupported), the whole scan
    fails and says why. Twelve false "missing" results would hide the real problem.
- **Controller:**
  - `attach_environment` gives the Runtime Manager the same environment the terminal uses:
    - desktop: the local shell;
    - Android: `/system/bin/sh`;
    - web: the gateway named in the page's fragment;
    - iOS: none, so the card says that no environment here can run programs.
  - The first visit to Diagnostics starts a scan; **Scan again** (`AppCommand::ScanToolchains`)
    repeats it.
  - Each scan logs `pd::runtime toolchains in <environment>: n of m found in t ms`. A
    failed scan logs a warning.
- **Diagnostics:** a Toolchains card with:
  - one row per toolchain: ✓ with its version and the program that answered, – "Not found",
    or ! with the reason in the warning colour;
  - a busy indicator while scanning.
- **Health report:** a TOOLCHAINS section, after OPEN SESSIONS, in the text and in the
  JSON (`toolchains`: status, environment, scanned_at, reason, items).
  - The environment is named by its kind only ("remote (gateway)"), never by host, as
    for sessions. Failure reasons are redacted.
  - The report copied from the real desktop app read:
    ```text
    TOOLCHAINS (3 of 12 found on this device, scanned 2026-12-07T00:34:01.634Z)
      + Git 2.43.0 (git)
      - Rust: not found
      ! Make: make exited with code 2: make: broken install
    ```
    (Excerpt: one line of each kind.)
- **The web gateway's environment** is now named after its host. Logs and the card read
  "127.0.0.1:7681, remote (gateway)", not "remote, remote (gateway)".
- **Fix (from 2.5):** on the web, every session showed "opened 1970-01-01".
  - Cause: the workspace kept its own clock, which returned zero on wasm.
  - Fix: the workspace now uses the application's clock (`AppController::clock`), which
    works on every platform.
- **Tests:**
  - scan: found, missing, failed, Windows fall-through and an environment that fails
    under the scan (fake environment);
  - controller: the first visit to Diagnostics scans, and an environment without commands
    is never scanned;
  - presenter: a finished scan, scanning, and a failed scan.
- **Real desktop app (Xvfb):**
  - This container: "12 of 12 found in bash, this device", in 1.4 s
    (`docs/evidence/stage3.2-toolchains-found.png`).
  - With `PATH` cut down to `git`, `python3`, `node` and a `make` that fails with exit 2:
    - the card shows 3 found, 8 "Not found", and "make exited with code 2: make: broken
      install" in the warning colour (`docs/evidence/stage3.2-toolchains-missing-failed.png`);
    - **Scan again** logged a second scan.
- **Web, end to end** (`apps/web/scripts/terminal-e2e.sh`, now 7 checks, all passing):
  - Opening Health in headless Chromium scanned through `pd-gateway`: "12 of 12 found in
    127.0.0.1:7681, remote (gateway)", in about 1 s (`docs/evidence/stage3.2-web-toolchains.png`,
    which also shows the session's real open time after the clock fix).
  - This is the first end-to-end test of command runs from the browser, a gap noted in
    2.4.

**Full CI for 3.1–3.2:** run 47722048461 on 9f89ea3: all 14 jobs passed.

### 3.3 Stopping a command with everything it started (2026-12-07)

- **Before:** a timeout or cancel killed only the command. With `sh -c make`, `sh` stopped
  while `make` and the compilers it started carried on.
- **New platform crate `pd-platform-process`** (FFI is allowed only under
  `crates/platform`):
  - **Unix** (Linux, Android, macOS):
    - `prepare` makes the command lead a new process group, using `std`'s safe
      `process_group(0)`;
    - `ProcessTree::kill` sends `SIGKILL` to the whole group with `libc::kill(-pgid)`;
    - it never signals group 0 or 1, and "already gone" (`ESRCH`) is not an error.
  - **Windows:** the command joins an unnamed Job Object as soon as it starts, and its
    children join too. `kill` calls `TerminateJobObject`.
    - Closing the job does not kill anything, so a finished command's background
      processes keep running, as on Unix.
    - If the job cannot be created, the command alone is stopped and a warning is logged.
  - The web has no processes, so the crate does nothing there.
- **`pd-exec`:**
  - every command is prepared and adopted;
  - a timeout or cancel kills the tree first, then the command, then reaps it. Killing
    before reaping means the group ID cannot have been reused yet.
  - The gateway runs commands through `pd-exec`, so a client's cancel and a dropped
    connection now stop whole trees too.
- **Known limit:** a process that leaves the group on purpose (`setsid`, as daemons do) is
  not stopped. Interactive terminals are unchanged: closing one hangs up its session, as
  before.
- **Tests:**
  - `pd-platform-process`: a shell with two background `sleep`s. Both are gone after
    `kill`, checked with `ps` (zombies count as gone). Killing again, and killing a
    command that already ended, are not errors.
  - `pd-platform-process` on Windows (runs in the Windows CI gate): `cmd /C ping -n 30`.
    After `kill`, the output pipe must reach its end within 10 s. That happens only if
    `ping`, which holds the pipe, was stopped with `cmd`.
  - `pd-exec`: `sleep 30 & …; wait` with a 300 ms timeout. The `sleep` is stopped. **Run
    against the previous `run.rs`, the same test fails** ("sleep 29644 outlived its
    command").
  - `pd-gateway`: the cancel test used `sh -c "sleep 30"`, where the shell typically just
    becomes `sleep`, so there was no child to stop. It now runs a shell with a background
    child, cancels through the WebSocket, and checks that the child is gone.
- Clippy is clean for `pd-platform-process` and `pd-exec` on Linux, Windows (gnu),
  Android, iOS and wasm. Both crates were added to the cross-target CI checks.

**Local gate:** `cargo xtask ci` passes (32 crates).

**Full CI for 3.3:** run 47723710253 on 89ddaa1. 13 of 14 jobs passed; the macOS gate
failed.
- The failing test killed the group of a command that had ended but was not yet reaped.
  macOS answered `EPERM`, where Linux answers `ESRCH`. Darwin does this when a group holds
  only zombies.
- In real use, the same thing would log a spurious warning when a timeout lands just after
  the command ends.
- Fix: on Apple platforms, `EPERM` from the group kill counts as "already ended".
- Run 47724593118 on 03f5f56, with the fix: **all 14 jobs passed**. That includes the
  Windows gate, which ran the Job Object test.

**Stage 3 is complete** (full CI runs 47722048461 and 47724593118). Next: Stage 3.5,
Installer Core and a minimal Environment Registry (FOUNDATION_PLAN Part 4).

## Stage 3.5: Installer Core and a minimal Environment Registry

The scope (FOUNDATION_PLAN Part 4, issue 3): install an environment from one archive.
That means a resumable download, a streaming SHA-256 check, safe extraction, and an
atomic swap with rollback, plus a list of what is installed. Stages 4 and 5 (PRoot,
Ubuntu) build on this. Stage 9 adds APT, npm, pip and Cargo.

| Step | What | State |
|---|---|---|
| 3.5.1 | `pd-install` (domain) and the `Installer` port | Done (2026-12-07) |
| 3.5.2 | `pd-installer`: the engine | Done (2026-12-07) |
| 3.5.3 | The registry in the controller, the Diagnostics card, desktop and Android wiring | Done (2026-12-07) |

### 3.5.1 The domain (2026-12-07)

- **New domain crate `pd-install`** (serde and thiserror only):
  - `EnvId`: lowercase letters, digits and `-`, at most 64 characters. It is also a
    folder name, so it is checked on deserialising too.
  - `Sha256` (hex), `Artifact` (URL, digest, optional size, format, strip count),
    `ArchiveFormat` (`tar.gz`, `tar`, or a single file) and `Limits` (2 GiB download,
    8 GiB unpacked, 1 M entries by default).
  - `InstallRequest::validate`:
    - https only, or http to this device (tests, a local mirror);
    - printable name and version;
    - a single-file name must be one path component;
    - the size must be within the limit.
  - `archive_path`: turns a path from an archive into a safe relative path, or refuses
    it. It refuses absolute paths, `..`, NUL, backslashes, drive prefixes and paths over
    4096 bytes. `windows_safe` adds the Windows rules.
  - **One state machine, `Progress`:** Queued → Downloading → Verifying → Extracting →
    Committing → Installed. Any step can end in Failed (with the step, the reason, and
    whether it was rolled back) or Cancelled. A download may start over from zero once.
    Any other move is refused, which the tests check.
  - `EnvRegistry`, encoded as text (`pocketdev-env-registry 1`, one tab-separated record
    per line, escaped). The application layer may not use serde_json. A damaged line is
    skipped and counted. A newer format, or something that is not a registry, is an
    error rather than an empty list.
- **Port `Installer`** (in `pd-ports`): `install(request, progress, cancel)` and
  `remove(id)`. Errors: invalid, failed (with step and rollback), cancelled, busy,
  unsupported.
- 10 tests.

### 3.5.2 The engine (2026-12-07)

- **New infrastructure crate `pd-installer`**, with `LocalInstaller` under one root:
  `downloads/<id>-<sha12>.part`, `staging/<id>`, `envs/<id>`, `old/<id>`, `trash/<id>`.
- **Download:**
  - HTTPS through ureq and rustls (ring), with Mozilla's roots plus any PEM roots named by
    `SSL_CERT_FILE`. The proxy comes from the environment.
  - A redirect may never go from https to http.
  - Bytes are never decompressed in transit, so the digest checks what was sent.
  - **Resumable:** a `.part` file is hashed again on the next attempt and continued with
    a `Range` request. The `Content-Range` must start at the right byte. A server that
    ignores ranges sends the whole file again. A 416 answer starts over.
  - A complete `.part` is not fetched again.
  - A download that grows past the stated size or the limit is stopped at once.
  - A wrong digest throws the part away and fetches once more from zero. A second
    failure fails the install.
  - A download that stalls for a minute fails. Cancelling keeps the part for next time.
- **Extraction** (tar, gzip, or a single file), into `staging/<id>`:
  - It never writes through a link, including one the archive itself just made.
  - A hard link may only point at a file this extraction wrote; otherwise the file is
    copied.
  - setuid, setgid and sticky bits are dropped. Directories stay writable by their owner,
    which a root file system under PRoot needs.
  - Device files are skipped, and so are symlinks on Windows. Each skip is counted.
  - Entry and byte limits stop archive bombs.
- **Commit:**
  - `envs/<id>` is moved to `old/<id>`, then staging is moved into `envs/<id>`, then the
    old copy is deleted. If the second move fails, the old copy is moved back.
  - On startup, leftover staging and trash folders are deleted. A leftover `old/<id>` is
    restored if `envs/<id>` is missing, and deleted otherwise. So a crash mid-swap never
    loses the installed version.
  - Only one install per environment runs at a time.
- **Tests** (12 end to end, against a local HTTP server that can misbehave, with archives
  written byte by byte):
  - installs a root file system;
  - a broken download resumes where it stopped;
  - a server without ranges sends it all again;
  - a damaged part is fetched again once;
  - a complete part is not fetched again;
  - a wrong digest installs nothing and keeps the old version;
  - a server that lies about the length is stopped;
  - hostile archives are refused: `..`, an absolute path, a drive prefix, writing through
    a link, through a relative link, a hard link out of the tree, a hard link to an
    unknown file, a bomb, and something that is not an archive;
  - cancelling keeps the download;
  - one install per environment at a time;
  - an interrupted swap is repaired;
  - requests are checked before anything is fetched.
- **Mutation check:** letting directory creation follow symlinks makes the hostile
  archive test fail, because a file lands outside the tree.
- **Real HTTPS** (`examples/install.rs`, `ureq-3.6.0.crate` from static.crates.io,
  191311 bytes, strip 1):
  - 65 entries installed, every file identical to Cargo's own unpack;
  - a real CDN `Range` resume from byte 100000;
  - a part filled with random bytes failed the check and was fetched again from zero;
  - a wrong digest was refused, with nothing left behind.

### 3.5.3 The registry, the card and the apps (2026-12-07)

- **Controller:** `InstallEnvironment`, `CancelInstall` and `RemoveEnvironment` commands,
  plus `attach_installer`.
  - Progress goes into the snapshot (`environments.jobs`).
  - A finished install is added to the registry. The registry is saved in the encrypted
    store by the single writer task.
  - The registry is read at startup with the settings. An install that finishes before
    then is merged in.
  - A registry that cannot be read is never written over. Installs still work but are
    not recorded, and Diagnostics says why.
  - Removing waits until the registry has been read, so a removed entry cannot come back.
  - 4 new controller tests (fake installer).
- **Diagnostics, new "Environments" card:**
  - Running installs come first, with live progress ("Downloading 512.0 KiB of 1.0 MiB
    (50%) · resumed at 256.0 KiB") and **Cancel**. Then come failures and cancellations
    with the reason, then installed environments with size, date and **Remove**.
  - A button resolves its row against the latest state when clicked, so a row that moved
    since it was drawn does nothing rather than act on another environment.
  - 4 presenter tests.
- **Apps:**
  - Desktop and Android install into `<data>/environments`. iOS cannot run what it
    downloads, and the web has no file system, so neither gets an installer; the card
    says so.
  - Desktop developer hook until the catalogue exists (Stage 4):
    `POCKETDEV_INSTALL_MANIFEST=<file.json>` installs that `InstallRequest` at startup.
- **Real desktop app (Xvfb, release build, real HTTPS):**
  - First launch, with a manifest for the ureq crate: installed in 0.75 s, 65 entries
    (`docs/evidence/stage3.5-environment-installed.png`).
  - Second launch, with a wrong-digest manifest: the registry came back from the
    encrypted store ("1 environment installed"). The failed install shows the expected
    and actual digests and "Nothing was changed"
    (`docs/evidence/stage3.5-wrong-digest-after-restart.png`).
  - **Remove** deleted `envs/ureq-src`. A third launch read "0 environments installed".
- **CI:** `pd-install` was added to the core cross-target checks (Android, 32-bit armv7,
  wasm). `pd-installer` needs a C compiler for `ring`, so it is checked by the native
  macOS and Windows gates and by the Android APK build.
- **Known limits:**
  - No catalogue yet: what to install comes from a manifest (Stage 4 adds Ubuntu).
  - Downloads are not signed beyond the SHA-256 in the request. Signed catalogues come
    with Stage 9.
  - Android is built only in CI: there is no NDK in this container.

**Local gate:** `cargo xtask ci` passes (34 crates). The wasm check of `pd-app`,
`pd-ui-slint` and the web app passes.

**Full CI for 3.5:** run 47779974662 on d5a3c05. 13 of 14 jobs passed, including the
first Android APK build with the installer, and the macOS gate running the installer
tests. The Windows gate failed.
- The cause was clippy's `unnecessary_wraps` on the Windows-only link skip, which always
  succeeds. It keeps the Unix version's signature, so the lint is allowed there with a
  reason.
- The gate stopped before the tests. Reading them showed two would fail on Windows:
  - The sample root file system has a `File::Spec` man page. Windows refuses names with
    `:`, as intended. On Windows the sample now uses a name without the colon, and a
    Windows-only hostile case checks that a `:` name is refused.
  - The two "write through a link" cases only make a folder inside the tree there,
    because links are skipped. They are not run on Windows.
- Run 47782093367 on 554c4d5, with the fix: **all 14 jobs passed**, including the
  installer tests on Windows.

**Stage 3.5 is complete.** Next: Stage 4, PRoot (FOUNDATION_PLAN Part 4).

## Stage 4: PRoot

The scope: run an installed Linux root file system through proot, as an
`ExecutionEnvironment` (commands and terminals). On Android, proot is the only way to run
programs from app storage (ADR 0009). Stage 5 installs Ubuntu itself.

| Step | What | State |
|---|---|---|
| 4.1 | `ProotEnvironment`: the command line, commands and terminals, tested against real proot | Done (2026-12-07) |
| 4.2 | Opening a terminal in an installed environment, in the app | Done (2026-12-07) |
| 4.3 | Android: proot and talloc built from pinned sources in CI, run end to end on the emulator | Done (2026-12-07) |

### 4.1 The PRoot environment (2026-12-07)

- **In `pd-exec`** (proot runs on this device, and reuses its runner):
  - `proot::invocation` is a pure function from a guest command to the host command line.
    - `-0` (fake root), `-r ROOTFS`, `-b` binds (`/dev`, `/proc`, `/sys` by default), and
      `-w CWD` (`/root` by default).
    - `--kill-on-exit`, `--link2symlink` and `--sysvipc` only when the proot build has them.
      They are read from `proot --help`: the Termux fork that Android uses has all three,
      upstream 5.1 has none.
    - The guest gets **only** its own variables, through `/usr/bin/env -i`: `HOME=/root`,
      `USER`, `PATH`, `TERM`, `LANG=C.UTF-8`, plus the request's. The app's variables never
      reach it. proot's own variables (`PROOT_TMP_DIR`, its loaders, the talloc library
      path) go to proot's process only.
    - Refused before anything starts: invalid variable names, NUL bytes, relative guest
      paths, a program named like an assignment.
  - `ProotEnvironment`:
    - Commands go through the same runner as the device's: timeouts, output limits, and
      stopping proot together with every guest process, which are all in its process
      group.
    - Terminals run the guest's login shell (`bash -l`, else `sh -l`) through the device's
      pty.
    - Only a real root file system opens (it must have `/usr/bin/env` and a shell). Guest
      paths are resolved through the guest's own links (usr-merged `/bin`) without
      leaving the root file system.
    - Supported on Linux and Android only.
- **Tests:**
  - 4 unit tests: the full command line, features from the help text, refused input, and
    guest path resolution (relative and absolute links, `..` past the root, a link
    loop).
  - 7 end-to-end tests against a real proot. The root file system is built from the
    host's own `sh`, `env`, `cat`, `tr`, `id` and `sleep`, with their libraries. The tests
    check:
    - the guest sees its own files, uid 0, `HOME=/root` and `TERM=dumb`, and **not** the
      test's own `CARGO_MANIFEST_DIR`;
    - standard input, the working folder, variables and the exit code (7) pass through;
    - a missing guest program exits 127, as in a shell;
    - an invalid variable name is refused;
    - a timeout stops the guest's background `sleep`: proot does not hide process IDs, so
      it is checked by its host PID;
    - a terminal runs the guest shell: `$((6*7))`, `TERM=xterm-256color`, exit code 3;
    - a folder that is not a root file system is refused, and so is a missing proot.
  - CI's Linux gate installs proot and sets `PD_REQUIRE_PROOT`, so these tests cannot
    skip there.
- **Mutation check:** without `env -i`, the clean-environment test fails, because it sees
  the test's own `CARGO_MANIFEST_DIR`.
- **Real Ubuntu** (`examples/proot.rs`, on Ubuntu 24.04.5 base amd64 installed with
  `pd-installer`'s example: 3416 entries, 78 MB):
  - `bash` as uid 0; 91 packages in `dpkg -l`; `apt 2.8.3`; 173 ms for the whole
    command, 79 ms for proot alone.
- **Found: upstream proot 5.1 (Debian and Ubuntu's package) does not translate `statx`.**
  - Current coreutils use `statx`, so `ls -l` inside the guest showed the **host's**
    `/root/.bashrc` metadata for the guest's file.
  - The Termux fork translates `statx`.
  - Decision: the app only runs proot builds we pin and ship (4.3), never a system proot.
    The Linux CI tests use the system proot only with tools that do not call `statx`.
- Building the Termux fork locally was blocked by this session's permission rules. It is
  built in CI in 4.3.
- Clippy is clean for `pd-exec` on Linux, Android (64- and 32-bit), Windows, iOS and wasm.

### 4.2 A terminal in an installed environment (2026-12-07)

- **Port `GuestLauncher`** (in `pd-ports`): opens an installed environment's record as an
  `ExecutionEnvironment`. `pd-exec::ProotLauncher` implements it with one proot build.
- **Controller:**
  - `attach_guests` sets `environments.can_open`.
  - `open_guest(id)` opens an installed environment. It refuses one that is not installed,
    or when there is no launcher, and passes on the launcher's reason (not a root file
    system, say).
  - 1 new test, with a fake launcher.
- **Diagnostics:** installed environments get an **Open terminal** button where the device
  can run them. It is hidden while a new version is being installed.
  - It opens a tab running the guest's login shell, and switches to the workspace.
  - The presenter test now covers which rows can open.
- **Workspace:** a tab remembers its environment. Restarting an ended session (Enter) runs
  it in the same environment. The "+" button still opens the device's shell.
- **Composition:**
  - Android attaches the launcher in 4.3, with the proot it ships.
  - Desktop has a developer opt-in, `POCKETDEV_PROOT=<proot>`. The app never picks up a
    system proot on its own (see the `statx` finding in 4.1).
- **Real desktop app (Xvfb, release build), with Ubuntu's proot:**
  - The app installed Ubuntu 24.04.5 base from cdimage.ubuntu.com through
    `POCKETDEV_INSTALL_MANIFEST`: 3416 entries, in 3.5 s.
  - Diagnostics showed **Open terminal** and **Remove**
    (`docs/evidence/stage4.2-open-terminal-button.png`).
  - **Open terminal** opened a second tab with Ubuntu's `bash -l` as root. The screenshot
    shows `Ubuntu 24.04.5 LTS`, `apt 2.8.3`, 91 packages, `xterm-256color /root`, and
    Ubuntu's `/` (`docs/evidence/stage4.2-ubuntu-terminal.png`).
  - `exit`, then Enter, restarted the session in Ubuntu, not in the device's shell.
  - Health lists the session as "Linux (PRoot)" (`docs/evidence/stage4.2-sessions.png`).
- **Known, for Stage 5:**
  - Ubuntu base's `.bashrc` calls `lesspipe`, which the base image does not include, so
    every shell starts with a "command not found" line.
  - Both tabs are titled `root@vm: ~` because the guest uses the host's name.
  - The guest has no DNS set up yet.
- **Supply chain:** RUSTSEC-2026-0650 and a second `serde_json` advisory (stack use on
  hostile input; `RawValue` validation) were published since the last run. `serde_json`
  was updated to 1.0.157, the fixed release.

**Local gate:** `cargo xtask ci` passes, with `PD_REQUIRE_PROOT=1`. The web build checks.
- **Push CI for 4.1 (run 47787661686) failed:**
  - The Linux gate failed five proot tests with "Requested utility `env` does not match
    executable name". GitHub's Ubuntu runner now ships uutils coreutils: one multi-call
    binary that refuses to run when its executable path is not its tool name. Under
    proot 5.1 the path is proot's temporary copy. The test root file system was built by
    copying the host's tools, so it broke.
  - The fixture now uses a statically linked BusyBox (`busybox-static`, installed in the
    gate). BusyBox picks the tool from its name, which proot does not change, and needs
    no libraries.
  - For the product, this is one more reason never to use proot 5.1: Ubuntu 26.04 guests
    use uutils too.
  - The supply-chain job failed on the `serde_json` advisories, fixed above.
- **Push CI for e6059bc (run 47791360952) failed again on the Linux gate:**
  - The runner's apt proot is now **5.4.0** (the runner moved to a newer Ubuntu). Every
    command exited 255 with no output.
  - That makes three different behaviours from the system package in one day.
  - The gate no longer installs proot. It builds the same pinned sources the app ships,
    for the runner (`build-proot.sh host`), and runs the tests with that build.

### 4.3 Android: proot from pinned sources, end to end on the emulator (2026-12-07)

- **The build** (`platforms/android/build-proot.sh`):
  - Termux's proot, tag `v5.1.107.104` (commit pinned and checked). talloc 2.5.0 (SHA-256
    checked), linked statically together with its libreplace objects.
  - NDK clang, API 26, for `arm64-v8a` and `x86_64`. Output: `libproot.so` and
    `libproot-loader.so` in `jniLibs`, so Android installs them into `nativeLibraryDir`,
    the one place an app may execute from (ADR 0009). The loader is unbundled: proot
    finds it through `PROOT_LOADER` and never writes a copy into app storage.
  - One source change: `#include <string.h>` in Termux's ashmem extension, which the
    NDK's clang refuses without it. It is recorded in `THIRD_PARTY_SOURCES.md`, the
    source offer for both licences.
  - `host` mode builds the same sources for Linux. The CI gate's proot tests now use that
    build instead of the runner's package (see the 4.1 notes).
- **CI:** a `proot-android` job builds both ABIs and uploads them. The `android` job puts
  them in the APK and, on the emulator, runs `platforms/android/proot-check.sh`.
- **The app** (`apps/mobile`): `android_proot()` attaches `ProotLauncher` with the shipped
  build, so **Open terminal** works on Android. The manifest now asks for `INTERNET`,
  which the installer needs.
- **The emulator check** (`apps/mobile/src/proot_check.rs`, CI builds only): the app
  installs Ubuntu 24.04.5 base (amd64) from cdimage.ubuntu.com with its own installer,
  then opens it through its own launcher. Result: **9/9 passed** (run 47803163204):
  - install: 3416 entries, 82 MB unpacked, in 7.0 s;
  - Ubuntu's `/etc/os-release`; `id -u` is 0; the guest does not see `ANDROID_DATA`;
  - `stat` returns the guest's file (the `statx` leak of proot 5.1 is gone);
  - hard links work (`--link2symlink`); `dpkg` lists more than 50 packages; `apt` runs;
  - a 1 s timeout stops `sleep 30` in 1.04 s;
  - start-up: median 54 ms per command.
  - The S1.1 spike's proot checks (E3, E4) now pass with this build too: median 124 ms.
- **Problems on the way:**
  - The ashmem extension's missing include. Forcing `<string.h>` into every file broke
    the loader (its own `basename`) and the assembly files, so only that file is patched.
  - talloc needs libreplace's `rep_memset_explicit` on Bionic.
  - The gate's host proot was built inside `target/`, which the Rust cache step restores
    over. It is built in the runner's temp folder now.
  - The `serde_json` update in 4.2 had moved `bindgen` to `syn` 2 in `Cargo.lock`, while
    its `prettyplease` 0.3 uses `syn` 3. That broke the Skia bindings build (Android,
    Apple). The lock entry is restored.
  - Windows: an import used only by a Unix test.
  - The app had no `INTERNET` permission: the first emulator check failed at the DNS
    lookup.
- **Full CI (run 47803163204, a66e072):** **all 15 jobs green**. Apple was first cancelled by GitHub (no macOS runner free) and passed
  on its re-run.

## Stage 5: Ubuntu

The scope: install Ubuntu from inside the app, set it up so it works as a developer
expects (names resolve, `apt` installs packages), and prove it on Android.

| Step | What | State |
|---|---|---|
| 5.1 | A pinned catalogue (Ubuntu 24.04 LTS), and guest files the installer writes into it | Done (2026-12-07) |
| 5.2 | **Install** in the app, wherever installed environments can run | Done (2026-12-07) |
| 5.3 | On the emulator: install from the catalogue, then DNS, `apt-get update` and `apt-get install` | Done (2026-12-07) |

### 5.1 The catalogue and guest files (2026-12-07)

- **Catalogue** (`pd-install::catalogue`): Ubuntu 24.04.5 LTS base, for amd64 and arm64,
  from cdimage.ubuntu.com. Digests and sizes come from Ubuntu's `SHA256SUMS`. A new
  release is a reviewed code change, never a server's decision. `Arch::this_device()`
  picks the entry; there is none for other architectures.
- **Guest files** (`InstallRequest::files`): small files the installer writes into an
  environment after unpacking it, before it is published.
  - Ubuntu gets `/etc/resolv.conf` (1.1.1.1 and 8.8.8.8) and `/etc/hosts`. The archive
    ships an empty `resolv.conf`, and Android has none to share, so the guest could not
    resolve any name.
  - Checked before downloading: a safe relative path, at most 64 KiB, mode up to `0o777`,
    at most 32 files. Older requests without `files` still read.
  - The engine writes them under the archive rules: a link at the path is replaced, never
    written through, and a link on the way fails the install (nothing outside is
    touched, and the installed version stays).
- **Tests:** 3 domain tests (validation, the catalogue is valid and pinned, name
  servers) and 1 installer test (a `resolv.conf` link to a file outside the environment
  is replaced, that file is untouched, a guest file under a link is refused).

### 5.2 Install in the app (2026-12-07)

- **Controller:** when a launcher is attached (Android always; desktop with
  `POCKETDEV_PROOT`), the catalogue for this device's architecture is offered
  (`Environments::offers`). `InstallFromCatalogue(id)` installs an offered entry and
  refuses anything else. 1 new test.
- **Diagnostics:** the Environments card shows each offer that is not installed or being
  installed, with **Install** and its download size. While it installs, the job's row
  (progress, **Cancel**) takes its place. After a failure, both show: what went wrong,
  and **Install** again. 1 new presenter test.
- **Real desktop app (Xvfb, release build):**
  - The card read "Nothing installed yet. Install Ubuntu to get a Linux terminal on this
    device." with Ubuntu 24.04 LTS 24.04.5, 28.6 MiB (`docs/evidence/stage5.2-install-offer.png`).
  - **Install** showed the download's progress (`stage5.2-installing.png`). It installed
    in 2.2 s: 3416 entries, 74.5 MiB, then showed **Open terminal** and **Remove**
    (`stage5.2-installed.png`).
  - **Open terminal**, then `cat /etc/resolv.conf /etc/hosts`, showed PocketDev's files
    in Ubuntu 24.04.5 (`stage5.2-guest-files.png`).
  - That desktop run used Ubuntu's own proot 5.1 (the developer opt-in), so its shell
    still printed `lesspipe: command not found`. The cause is proot 5.1, not Ubuntu: the
    guest's `[ -x /usr/bin/lesspipe ]` saw the host's file, which the guest does not
    have. The pinned proot the app ships answers from the guest (5.3).

### 5.3 Ubuntu on the emulator (2026-12-07)

The emulator check now installs from the catalogue (Ubuntu for x86_64) with the app's
installer and opens it with the app's launcher. Full CI run 47822487330: **all 15 jobs
green**, emulator check **14/14 passed**:

- install: 3416 entries, 82 MB, in 5.8 s;
- the 4.3 checks (Ubuntu, fake root, clean environment, `stat` from the guest, hard
  links, packages, apt present, timeout, start-up median 49 ms);
- name servers: 2 in `/etc/resolv.conf`;
- no host files: `[ -x /usr/bin/lesspipe ]` is false, so the `lesspipe` warning is gone
  with the pinned proot;
- DNS: `archive.ubuntu.com` resolves;
- `apt-get update`: 11.6 s;
- `apt-get install hello`: 1.8 s, then `hello` printed `Hello, world!`.

**Local gate:** `cargo xtask ci` passes. The mobile crate's Android-only code was
checked with clippy by building it once as Linux (the files restored afterwards).

**Still open:**
- The guest's host name is the device's (`vm` on the desktop; not yet checked on Android):
  proot cannot change what `uname` reports.
- Separate Play and full distribution channels (Part 4 of the plan) are not set up yet.

## Stage 6: Linux foundation

The plan gives this stage only its name (Part 4: "PRoot → Ubuntu → Linux Foundation") and
says it registers into the Toolchain Registry. Read here as: the developer tools a fresh
Ubuntu needs, installed from inside the app, and found by the Runtime Manager.

| Step | What | State |
|---|---|---|
| 6.1 | The foundation: packages and the apt steps that install them, as data | Done (2026-12-07) |
| 6.2 | **Set up** in the app; the Runtime Manager then scans the guest | Done (2026-12-07) |
| 6.3 | On the emulator: set up, then compile and run C, make, git, Python, HTTPS | Done (2026-12-07) |

### 6.1 The foundation (2026-12-07)

- `pd-install::foundation`: `ca-certificates`, `curl`, `git`, `build-essential` (gcc,
  g++, make, C headers), `python3`, `less`. Steps: `apt-get update`, `apt-get install -y
  --no-install-recommends …` (non-interactive), `apt-get clean`. Each is safe to run
  again.
- Pinning: apt checks every package against Ubuntu's signed index, but it cannot pin a
  set of versions that stays installable. The release (24.04, pinned in the catalogue)
  is the pin; package versions are that release's updates on the day of the set-up.
- 2 tests.

### 6.2 Set up in the app (2026-12-07)

- **Controller** (`SetUpFoundation`, `CancelSetup`): opens the guest through its
  launcher and runs the steps one at a time (30 minutes each at most). It reports "Step
  2 of 3: Installing 6 packages". A failure keeps the end of apt's output. One set-up per
  environment, none while it is being installed. When it succeeds, the guest becomes the
  environment the Runtime Manager scans, and a scan starts. 3 tests; a mutation (failed
  steps counted as passed) is caught.
- **Diagnostics:** a **Developer tools** row under each installed environment the
  catalogue knows (it uses apt): **Set up**, then progress with **Cancel**, then "Set up:
  the Toolchains card lists what this environment has". A failure shows **Try again**.
  1 presenter test.
- **Bug found by the visual check, fixed:** after the first set-up, every tool Ubuntu did
  not have showed as a *failure* ("node exited with code 127: /usr/bin/env: 'node': No
  such file or directory"; `docs/evidence/stage6-toolchains-before-127-fix.png`). In a
  PRoot guest, programs start through `env`, which answers 127 ("command not found",
  POSIX). `pd-toolchain` now reads 127 as missing. 1 test.
- **Real desktop app (Xvfb, release build, Ubuntu's proot opt-in):**
  - The row offered **Set up** (`stage6-setup-offer.png`), then showed "Step 1 of 3:
    Updating the package lists" with **Cancel** (`stage6-setup-running.png`).
  - The first set-up took 82 s, and a second one 5.6 s (it only checks what is there).
  - Toolchains: **4 of 12 found in Ubuntu 24.04 LTS 24.04.5, Linux (PRoot)**: Git
    2.43.0, Python 3.12.3, C compiler 13.3.0, Make 4.3; the rest "Not found"
    (`stage6-toolchains-in-ubuntu.png`).
  - In the guest's terminal, `gcc` compiled a C program that printed "built in Ubuntu",
    and `git --version` answered (`stage6-compile-in-ubuntu.png`). The `lesspipe`
    warning is gone, because `less` is now installed.

### 6.3 On the emulator (2026-12-07)

Full CI run 47829022818: **all 15 jobs green**; emulator check **20/20 passed**. On top of
the Stage 5 checks:

- the three set-up steps, run exactly as the app runs them: **42 s** in all on the x86_64
  emulator;
- a C program compiled with `cc -O2` ran ("built here"); `make` ran a Makefile; `git
  init` and a commit worked; Python 3 imported `ssl` and `sqlite3`; `curl` fetched
  `https://cdimage.ubuntu.com/…/SHA256SUMS` (200), so the guest trusts the CA bundle;
- start-up: median 31 ms per command.

**Local gate:** `cargo xtask ci` passes. The emulator check's scripts were also run on
the host before pushing, and printed the expected output.

**Still open:**
- A finished set-up is not remembered across restarts. After a restart the row offers
  **Set up** again (5.6 s when nothing changed), and the Runtime Manager scans the
  device again. Stage 8's Environment Manager is the place to record it. *(Done in
  Stage 8.)*
- The Runtime Manager scans one environment at a time: the device's, or the last guest
  set up.

## Stage 7: Diagnostics Center

The plan gives this stage one line: "Builds on the Stage 0 tracing sink", with the
aggregator and the UI on top of it. Since Stage 0, every log record has been redacted
before it reaches the in-memory ring of 2048 records. Read here as: a **Logs** tab in
Diagnostics, where people find what went wrong and copy it into a bug report.

| Step | What | State |
|---|---|---|
| 7.1 | The aggregator: records grouped into areas, counted, filtered, copied | Done (2026-12-07) |
| 7.2 | The **Logs** tab: filters, search, live refresh, **Copy** | Done (2026-12-07) |

### 7.1 The aggregator (2026-12-07)

- `pd-app::logs`, a pure module. A record's target names its **area**: `pd::install` is
  Installer, `pd::pty` belongs to the Terminal, and anything outside the app is
  Libraries.
- Areas are listed errors first, then warnings, then by name. Each shows its records,
  warnings and errors.
- **Filter:** by level (All, Info and up as the default, Warnings, Errors), by area, and
  by text. The text search ignores case and looks in the text and the target.
- The view lists the newest 200 matching records and counts the rest. It also reports
  how many records the ring holds and how many were written, so it can say how many the
  ring dropped.
- **Copy** (`AppCommand::CopyLogs`) puts every matching record on the clipboard, oldest
  first, as `2026-12-07T13:56:23.270Z INFO  Self-check  text`. It uses the report's
  single-flight state, and "No log records match" is an error.
- 5 tests: 4 for the aggregator and 1 for the controller.

### 7.2 The Logs tab (2026-12-07)

- **Diagnostics** has two tabs: **Overview** (everything that was there before) and
  **Logs**. The window keeps the tab and the search text when you leave and come back.
- **Logs** shows:
  - level chips;
  - area chips with counts, bordered in orange (warnings) or red (errors). They wrap
    with Slint's `FlexboxLayout`;
  - a search field and a status line, e.g. "8 of 19 records, newest first. Times are
    UTC.", plus a note when the ring dropped records;
  - **Copy these logs**, then a line saying what was copied;
  - the records: time, level (coloured), area, and text.
- **Live:** while the tab is on screen, a 1 s timer asks the controller for the view
  again. It redraws only when something was written or the filter changed. The filter
  lives on the UI side, and the controller only answers queries.
- New components:
  - `FilterChip`, which a screen reader announces as checkable;
  - `TextField` gained an `edited` callback.
- 5 presenter tests: chips and tones, a chosen area that the ring dropped stays
  selected, UTC times, the status sentences, and copy status only in the Logs tab.
  - The adaptive-layout test's "selected tab" helper now counts only navigation
    destinations, since screens have tabs of their own.
- **Fixed during the visual check:**
  - The tab was first named "Health", the same as the navigation item, and the layout
    test caught the duplicate. It is now "Overview".
  - Area chips first sat in a sideways-scrolling strip that cut off "Self-che…" with no
    hint (`stage7-logs-first-draft-overflowing-areas.png`). They now wrap.
  - The column narrowed when few records matched, so chips reflowed while filtering.
    It now keeps the page's full width.
  - The level column changed width between INFO and WARN. It is now a fixed width.
- **Real desktop app (Xvfb, release build):**
  - `stage7-overview-tab.png`: the Overview tab.
  - `stage7-logs-warnings.png`: **Warnings** showed 2 of 19 records, both from
    Libraries (winit's XRandR and XSETTINGS warnings).
  - `stage7-logs-search.png`: searching "pass" showed 8 of 19. **Copy** put exactly
    those 8 on the clipboard, oldest first, read back with `xclip`. The self-check's
    probe line read `password=[REDACTED]`.
  - `stage7-logs-compact.png`: at 400 px wide (bottom navigation), the chips wrap onto
    three rows and the lines wrap.
  - `stage7-logs-live-after-self-check.png`: **Run self-check** from the quick-actions
    sheet, with the Logs tab open. The view went from 19 to 28 records within a second,
    with the new ones at the top, and no navigation needed.

Full CI run 47837576189 (commit 34f4c49): **all 15 jobs green**, including Android,
Apple, Windows, macOS and web.

**Local gate:** `cargo xtask ci` passes.

**Still open:**
- Only what this run logged: the ring is in memory, and records do not survive a
  restart.
- Times are shown in UTC; the app has no time-zone setting yet.

## Stage 8: Environment Manager

The plan says only "Extends the 3.5 registry". Read here as: the app remembers which
installed environment is the **default** (where new terminals open and where the
Runtime Manager looks) and whether its developer tools were set up. This closes the
first open item of Stage 6.

| Step | What | State |
|---|---|---|
| 8.1 | Registry format 2: the default environment, and when tools were set up | Done (2026-12-07) |
| 8.2 | Controller: set, restore and fall back from the default | Done (2026-12-07) |
| 8.3 | UI: **Make default** / **Unset default**, **Update**, "+" follows the default | Done (2026-12-07) |

### 8.1 Registry format 2 (2026-12-07)

- `EnvRegistry` gained `default_id()` and `set_default()`. Only an installed environment
  can be made the default. Removing it clears the default.
- `EnvRecord.tools_at` records when the developer tools were last set up.
- **Stored form:** a `default<TAB>id` line after the header, and a tenth field on each
  record (empty when never set up).
- **Older registries:** format 1 (9 fields, no default line) is still read. The visual
  check read the real Stage 6 registry and rewrote it as format 2.
- A default line that names nothing installed is dropped and counted as damaged.
- 2 tests.

### 8.2 Controller (2026-12-07)

- **`AppCommand::SetDefaultEnvironment(Option<EnvId>)`:**
  - saves the choice and moves the Runtime Manager to the new default;
  - scans it at once;
  - tells the UI, through `on_default_environment`, where new terminals should open.
  - It is refused until the registry has been read, and refused for anything not
    installed.
- **The device's own environment** (`attach_environment`) is the fallback.
- **At start-up:** the saved default is put back in use once the registry is read and a
  launcher can open it. Until then, the device's own stays. If the default cannot be
  opened, the card says so, and new terminals open on the device.
- **A finished set-up** records `tools_at`. The first one makes its environment the
  default, as Stage 6 did for the session. Removing the default falls back to the device.
- 2 tests:
  - a set-up makes the default, and both survive a restart with the same store;
  - the default can be changed and unset, something not installed is refused, and
    removing the default falls back to the device.

### 8.3 UI (2026-12-07)

- **Installed rows** gained **Make default** / **Unset default**. The default's detail
  begins "Default: new terminals open here".
- **Row layout:** rows now use a `FlexboxLayout`, so with three buttons they wrap under
  the text on narrow screens.
- **The Developer tools row** remembers a set-up: "Set up 2026-12-07 14:56 UTC: …", with
  **Update**, which runs the same, idempotent, steps again.
- **The terminal:**
  - "+" opens in the default.
  - Every session keeps the environment it was opened in, so changing the default never
    moves an open tab.
  - The tab opened at start-up comes up about 6 ms before the saved default is read. If
    the user has not typed in it, it is replaced by one in the default.
- 2 presenter tests: default buttons and their commands, including no change before the
  registry is read; and the remembered set-up with **Update**.
- **Real desktop app (Xvfb, release build, the Stage 6 data with Ubuntu installed,
  `POCKETDEV_PROOT=/usr/bin/proot`):**
  - `stage8-format1-registry-read.png`: the Stage 6 registry (format 1) read, with
    **Make default** offered.
  - `stage8-made-default-scanning.png`: **Make default** → "Default: new terminals open
    here". The Toolchains card scanned Ubuntu at once (4 of 12 found, as in Stage 6).
  - `stage8-new-tab-in-ubuntu.png`: "+" opened a tab in Ubuntu (`gcc 13.3.0`).
  - **Set up** took 14 s and was recorded.
  - `stage8-after-restart-remembered.png`: after a restart, Ubuntu was still the
    default, the scan was in Ubuntu, and the tools row read "Set up 2026-12-07
    14:56 UTC" with **Update**.
  - `stage8-first-tab-in-default.png`: after a restart, the first tab is in Ubuntu
    (`PRETTY_NAME="Ubuntu 24.04.5 LTS"`).
  - `stage8-unset-old-tab-stays-in-ubuntu.png` and `stage8-unset-new-tab-on-device.png`:
    after **Unset default**, the existing tab still runs in Ubuntu (no project checkout
    there), and a new tab runs on the device (the checkout is there). The Toolchains
    card went back to the device (12 of 12).
  - `stage8-compact.png`: at 400 px wide the buttons wrap under the text.

**Full CI run 47850145203 (commit 99d43b1): 14 of 15 jobs green. The macOS gate never
ran.**
- The macOS test gate was cancelled four times. Each time GitHub reported "The job was
  not acquired by Runner of type hosted even after multiple attempts" (macOS arm64
  capacity), so its tests never ran.
- The macOS and iOS builds (`core (aarch64-apple-darwin)`, `core (aarch64-apple-ios)`,
  `apple`) are green. So are the Linux and Windows gates, which run the same tests.
- The first attempt's Android job timed out waiting for the start-up self-check. The
  app's log was empty: not even its first line was written. The full logcat artifact
  could not be fetched from here (its storage host is not allowed). The re-run passed
  the smoke test and the emulator check, so it is recorded as a flake.

**Local gate:** `cargo xtask ci` passes. The Android-only code (`proot_check.rs`) passes
clippy with its `cfg` pointed at Linux.

**Still open:**
- The macOS test gate for this commit: re-run it when runners are available.
- The Runtime Manager still scans one environment at a time: now the default.
- An environment the catalogue does not know has no Developer tools row (unchanged).

## UX rework (plan: `docs/UX_REWORK_PLAN.md`)

### U1 Navigation as in the design (2026-12-07, commit cc4e647)

- The bottom bar, rail and drawer have Home, Projects, Chat, Terminal, Notes and
  Settings, with a raised **Add** button in the middle slot. Add opens a sheet: New
  terminal, Install an environment, Install a runtime, Import a script.
- Environments, Runtimes, Health, Themes and About are pages under Settings. The
  navigation marks Settings on them, and the top bar shows **Back**.
- Home shows the logo, the version and a "Your workspace" card that links to
  Environments and Runtimes, each with a one-line summary.
- Projects, Chat and Notes say what they will hold; they come with later stages.
- **Full CI run 47886180884:** 14 of 15 jobs green. The web end-to-end test failed. It
  clicked fixed drawer positions from before U1, so it never reached the Terminal or the
  toolchain scan. It was fixed in U2 (below).
- **APK:** `apk-6-cc4e647`.

### U2 First-run permissions (2026-12-07)

- **Ports:** `pd_ports::device` adds `DevicePermissions` (read the states, ask for one)
  and `BackgroundWork` (start, update or stop the foreground service). `NothingToAsk` is
  used on the desktop, iOS and the web.
- **Controller:**
  - `FirstRun` is saved with the settings (`firstrun=permissions|done`). Older records
    read as `permissions`.
  - `RefreshPermissions`, `RequestPermission` and `FinishPermissions`.
  - Where nothing needs asking, the first run ends by itself once the saved settings
    are read.
  - Every published snapshot updates the foreground service through `work_notice`, in
    this order:
    1. An install: "Installing Ubuntu 24.04", "Downloading 7.5 of 30.0 MB", with a
       progress bar.
    2. A set-up: "Step 2 of 5: …".
    3. Running terminals.
    Progress alone updates the notification at most once a second.
- **Android:**
  - **Java bridge** (`studio.pocketdev.PocketDevBridge`), called over JNI through the
    activity's class loader. Each item opens the system's own screen directly:
    - Notifications: the system dialog (Android 13+), then the app's notification
      settings.
    - Battery: the one-tap "Allow unrestricted" dialog, falling back to the list of
      apps.
    - Background use: the app's own settings page.
    - Child processes (Android 14+): Developer options.
  - **Foreground service** `PocketDevService`:
    - type `dataSync` for installs and `specialUse` for terminals;
    - a progress notification and a partial wake lock.
  - **Manifest:** POST_NOTIFICATIONS, FOREGROUND_SERVICE (plus DATA_SYNC and
    SPECIAL_USE), WAKE_LOCK, REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, the service with its
    special-use subtype, and `hasCode="true"`.
  - The device is attached before the saved settings are read, so a first run is
    never skipped.
- **UI:**
  - A splash shows while the settings load.
  - Then the full-window welcome lists each item with its state and a button.
    **Continue** opens the app.
  - The same list is **Settings → Background work**.
  - While the list is on screen, the states are read again every second, so a choice
    made on a system page shows up as soon as the user comes back.
- **Tests:**
  - presenter tests (gate, summary, buttons);
  - a UI test, `tests/first_run.rs`: welcome → allow → state read back → Continue → app
    → the Settings page;
  - controller tests for the first run and the foreground service.
- **Checks:**
  - `cargo xtask ci` passes.
  - The Android-only code (`device.rs`, `jni_util.rs`, the mobile wiring) passes clippy
    with its `cfg` pointed at Linux.
  - The Java compiles with `javac -Xlint:all -Werror` against Android API stubs.
  - The web end-to-end test passes locally (7 of 7).
  - Screenshots: `first-run.png`, `settings-page.png` (rendered by the UI test at
    400 × 800).
- **Still open:** the bridge and the service are only proven on the emulator and
  phones by the APK job; the emulator run does not tap the system dialogs.

### U3 — Guided set-up: Ubuntu, then each developer tool

- **What it does:** after the permissions, the first run sets up one Linux system:
  - Ubuntu 24.04;
  - then core tools, C and C++, Python 3, Java 21 and Node.js, in that order.
- **Each item goes through six steps, each checked:**
  1. download (with MB);
  2. check the download;
  3. install (with a package count);
  4. check the install;
  5. set the environment;
  6. check that a new login shell sees it.
- **Ubuntu:**
  - its download is the installer's job, so its MB and bar come from there;
  - the release and apt are checked, then a base profile is written (`LANG`,
    `EDITOR`, `~/.local/bin` and so on);
  - name lookup is checked.
- **Each tool:**
  - apt `--print-uris` gives the files and the MB;
  - the download's progress is read from apt's cache folder once a second;
  - apt checks the signatures and hashes;
  - the install's progress is the number of packages dpkg reports installed;
  - a profile is written to `/etc/profile.d/pocketdev-*.sh`, for example `JAVA_HOME`,
    `CC`/`CXX`, `PYTHONUNBUFFERED` and the npm prefix;
  - the check runs it in `bash -lc`.
- **Recovery:** a failed step's output is diagnosed, and a known cause is fixed before
  the step runs again (at most twice per step):

  | Cause                         | Fix                                  |
  |-------------------------------|--------------------------------------|
  | name lookup                   | public name servers                  |
  | interrupted dpkg              | `dpkg --configure -a`                |
  | a held lock                   | wait                                 |
  | a hash mismatch               | clear the partial files and update   |
  | a missing package or 404      | update                               |
  | unmet dependencies            | `apt-get -f install`                 |
  | network errors                | wait                                 |

  - No space left stops at once.
  - An unknown failure stops and names the item, the step and the telling line of the
    output.
  - Retry resumes where it stopped: each item first checks whether all its packages
    are already installed.
- **Where it shows:**
  - a full-window screen in the first run, with "Set up later";
  - the same card on Environments, with Start, Retry, Resume, Cancel or Check again;
  - the foreground service's notification, for example "Setting up: Java 21 (5 of 6)"
    and "Downloading 12.3 of 54.0 MB".
  - When everything is done, Ubuntu becomes the default terminal and Home opens.
- **Tests:**
  - plan and diagnosis tests;
  - controller tests:
    - every item in order;
    - a known failure is fixed and the step runs again;
    - an unknown failure stops and Retry resumes;
    - running out of space stops without a fix;
  - presenter tests;
  - a UI test, `tests/guided_setup.rs`.
- **Real run on the desktop** (the developer proot, the real Ubuntu archive):
  - Ubuntu, core tools, C and C++, Python and Java were each installed and checked,
    172.8 MB in all.
  - Node.js was installed. Its check (`npm --version`) failed, because this
    container's old proot cannot load a Node script (`node /tmp/a.js` fails the same
    way); `node --version` works.
  - The set-up stopped at that step with Retry, as designed.
  - That run made the failure message show only the telling line ("Error: Cannot find
    module …").
  - The app's own proot on Android is newer, so the emulator and phone runs show
    whether Node.js passes there.
- **Fixes found by the real run:**
  - The developer proot fails `[ -r ]` tests in `/etc/profile`. Each profile is now
    sourced by one line appended to `/etc/profile` and `/etc/bash.bashrc`.
  - "Already set up" needs every package in dpkg, not only the commands.
- **Checks:** `cargo xtask ci` passes, and the Android-only code passes clippy with its
  `cfg` pointed at Linux.
- **U2 emulator follow-up (the APK crashed at start):**
  - The U2 emulator run restarted the app a few times right after "logging
    initialised".
  - The smoke script now keeps a 16 MB log, and on failure prints every line from the
    app's processes and ActivityManager. That showed the cause:
    `JNI ERROR (app bug): attempt to pass an instance of android.app.Application as
    argument 1 to permissionStates(android.app.Activity)`.
  - `ndk-context`'s context is the Application, not the activity, so CheckJNI aborted
    the app.
  - **Fix:**
    - the states and the service now take a `Context`;
    - the permission dialogs use the real `NativeActivity` (`activity_as_ptr`), held
      by a JNI global reference.
  - The full CI also caught a wasm build error: an install's task was required to be
    `Send`, which WebAssembly futures are not. It now uses a boxed task that is `Send`
    only on native targets.

### U2 fix 2 — the foreground service at start, and crash reports from phones

- **What happened:** `apk-10-a0f1ee8` (with the JNI fix) still crashed at start on a
  real phone.
- **The cause found in the code:**
  - The app opens a terminal at start, so it starts the foreground service at once.
  - A stop that came before Android had run the service's `onStartCommand` called
    `stopService`.
  - Android 12+ then crashes the app ("startForegroundService() did not then call
    startForeground()").
  - The calls also came from Rust worker threads, racing the service's own
    callbacks.
- **Fix:**
  - Every service call now runs on the main thread.
  - A stop during a start waits until the service is in front.
  - The service always shows the latest notice.
  - A refused `startForeground` stops the service instead of the app.
- **Crash reports from phones:** at each start the app logs why its last run ended
  (Android 11+ `ApplicationExitInfo`), when that was a Java crash, a native crash, an
  ANR or a failed start. The log includes the readable text of the trace, such as the
  abort message, and shows in Diagnostics → Logs.
- **The emulator smoke test** now also fails when the app does not stay up for 20 s
  after the self-check.

### U2 fix 3 — Back, reopening, and proot in the release APK

- **Reported from a phone (`apk-11`):**
  - After Back, the app could not be opened again until it was force-stopped.
  - The log said "this APK has no proot".
- **Back:**
  - Back closed the activity, but Android kept the process.
  - On the next launch, `android_main` ran again in that process, where Slint cannot
    start a second time, and the screen hung.
- **Fix:**
  - The window catches Back first (`capture-key-pressed` on a FocusScope around all
    content). Back closes a sheet, then opens the page's parent, then Home.
  - Back on Home, or in the first run, moves the app to the background
    (`moveTaskToBack`) instead of closing it, so terminals and installs keep running.
  - If the activity is destroyed anyway, the process ends after the event loop, so
    the next launch starts fresh.
- **proot:**
  - The release workflow ("Android APK") never built proot; only the CI's emulator
    APK did.
  - It now builds proot and talloc from the same pinned sources for each ABI it
    packages.
  - The job fails if the APK lacks `libproot.so`.
- **Tests:**
  - a UI test, `tests/back_button.rs`: parent, Home, then background; it also covers
    a page opened from the bottom bar;
  - the emulator smoke test now presses Back, opens the app again, and checks that
    the same process is back in front.

### U4 — The Terminal screen (2026-12-07)

- **Screen:** `ui/screens/terminal.slint` replaces the old workspace page. From the top:
  - a find row (Search), with the match count and next / previous;
  - the tab strip: per tab, its kind's icon, a state dot (lime running, amber paused,
    grey stopped, red failed), its name and shell, and **×**. A long press renames a
    tab. Closing a tab whose program is running asks first. **+** opens New terminal.
    At most 8 tabs;
  - the toolbar: Pause/Resume (Start for a stopped tab), Stop, Add, Copy all, Import,
    Inspect, Settings, History, Clear;
  - the terminal card: run state and uptime, "shell · arch · cols×rows", the screen,
    the extra keys and a command line with Enter;
  - the "Resource use" strip: CPU, memory, PID and uptime, every second.
  - **Expand** is full screen: the app bar, rail and bottom bar hide; Back leaves it.
- **Signals:** Pause, Resume and Stop go to every process in the terminal's session
  (found through `/proc`), because jobs have their own process groups. Stop sends
  INT, then TERM after 1.2 s, then KILL after 1.5 s; after 2 s the tab is marked
  Stopped whatever the program does. Where there are no signals (web), Stop sends
  Ctrl+C, then ends the session.
- **Stats:** `ProcessStats` reads CPU time, memory, the working directory and the
  environment from `/proc`; under proot it reads the shell, not proot.
- **Domain:** the screen's default cursor shape and scrollback size can be set
  (DECSCUSR 0 returns to the user's choice).
- **Tests:** `tests/terminal_screen.rs` drives the whole screen with a fake shell;
  `tests/adaptive_layout.rs` checks the screen from 360 to 1800 px and full screen.

### U5 — The Terminal's sheets (2026-12-07)

- **New terminal:** a tile per environment (this device, then each installed Linux),
  a name and the start folder (`~` or a folder typed in). **Create terminal** opens
  the tab and changes to the folder.
- **Import script:**
  - **Device:** Android's document picker (`PickerActivity`, `ACTION_OPEN_DOCUMENT`).
    The file is copied into the app's `picked/` folder and read from there.
  - **Paste:** text, from the clipboard or typed;
  - **Path:** a file already in the app's reach (also how the desktop imports);
  - **GitHub:** a `raw.githubusercontent.com` or `gist.githubusercontent.com` URL,
    fetched over https, at most 100 KiB.
  - Scripts are kept in encrypted storage (at most 64). **Run** opens a new tab that
    copies the script to `~/scripts` (executable if asked) and runs it with `bash`,
    `python3`, `zsh`, `node`, and so on, by extension. "Run after import" does this
    straight away. The exit code shows on the tab.
- **Inspector:** platform, shell, PID, uptime, size and encoding; CPU and memory bars;
  the process list with **Kill** per process; the working directory; the
  environment variables, with secrets (`TOKEN`, `KEY`, `PASSWORD`, …) masked.
- **Settings,** kept in encrypted storage: font size, colours (App theme,
  Midnight, Matrix, Sunset), cursor (block, bar, underline), haptics on keys, keep
  the screen on, follow output, scrollback (1,000 to 50,000 lines), and where new
  terminals open.
- **History:** commands typed on the command line (or with Enter at a plain prompt),
  at most 500, searchable, filtered by tab; Copy, Run again, and Clear. Lines that
  look like secrets are not kept.
- **Android bridge:** `haptic`, `keepScreenOn` and `pickFile` in `PocketDevBridge`.
- **Tests:** the sheets are covered by `tests/terminal_screen.rs`, and the records'
  formats by unit tests in `pd-app` (the install line is run in a real `sh`).
- **Not yet:** a native file dialog on the desktop (use Path); pausing under proot
  is to be confirmed on a real phone.

### U4/U5 fix 1 — found on a real phone (2026-12-08)

- **Text lost on rotation:** a new width cut every row on screen to that width,
  and widening never brought the text back (each wrapped line lost the columns
  past the narrowest width it went through). The main screen and its history
  now re-wrap to the new width, keeping the cursor with its text; a wide
  character never splits. The alternate screen is left to its program.
- **"groups: cannot find name for group ID 3003" in Ubuntu:** Android gives the
  app's processes groups (inet, everybody, the app's own) that the guest's
  `/etc/group` does not list. They are added, as `aid_*`, before a session
  starts.
- **`/proc/version`** is hidden from apps on Android 13+; the guest now sees a
  stand-in line with the kernel's release.
- **Tab names:** "Ubuntu 24.04 LTS 3", not "Ubuntu 24.04 LTS 24.04.5 3".
- **Nothing scrolled with the phone on its side:** the navigation rail (shown
  on a wide window) was taller than the screen and stretched the whole window,
  so no page had anything to scroll. The rail and the drawer scroll on their
  own now. A short window also hides the Terminal's card header and resource
  strip (Inspect shows the same) and lets the screen shrink to 3 lines.
- **Tests:** three re-wrap tests in `pd-terminal`, the groups and version lines
  in `pd-exec`, and a landscape pass in `tests/adaptive_layout.rs` (800×360 and
  740×330, every page), which fails without the rail fix.
