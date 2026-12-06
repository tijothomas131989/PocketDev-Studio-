# PocketDev Studio — Deep Analysis & Foundation Plan

**Scope:** Analysis of the three source documents (Master Roadmap, Vision & Engineering Constitution, Skills & Multi-Agent Blueprint), plus a Clean Architecture foundation plan for **Rust + Slint** on **Android, iOS, Windows, macOS, Web and tablets**.
**Status:** Planning document. No stage has been implemented yet.
**Rule kept from the roadmap:** one stage (or one sub-milestone) per working session → build, clippy, test, run → commit → next.

---

## Part 1 — Analysis of the source documents

### 1.1 What the documents get right (keep as-is)

| Strength | Why it matters |
|---|---|
| Rust core + Slint UI with no garbage collector | Steady frame timing during terminal output, log streaming and LLM token streaming. Rust frees memory deterministically (RAII), so there are no GC pauses. |
| One installer engine and one installation state machine for everything | Prevents the most common failure in "tool manager" apps: every installer drifting into its own half-broken logic. |
| Platform capability honesty matrix | iOS cannot run local compilers. Saying so up front avoids App Store rejection and false promises. |
| Truthful diagnostics (`CURRENT HEALTH` kept separate from `INCIDENT HISTORY`) | Builds user trust; testable. |
| Verification by real compiler, linter and test output, never by an agent's claim | The core idea behind reliable AI-assisted development. |
| `vault://` secret references and redaction everywhere | Simple, auditable secret handling. |
| Stop-the-Line rule and "compilation is never completion" | The right engineering culture for a large codebase. |

### 1.2 Gaps, contradictions and risks found

Each item has a resolution that this plan adopts.

| # | Finding | Severity | Resolution |
|---|---|---|---|
| 1 | **Web is not in any document**, but you require it. | High | Add Web as a **thin-client target**: Slint compiled to WebAssembly (canvas rendering). Browsers have no PTY, no process spawning and no raw TCP, so on Web the terminal and builds run on a **remote runner through a WebSocket gateway**. Storage uses IndexedDB/OPFS. Secrets use WebCrypto non-extractable keys. Add a Web column to the honesty matrix (§2.6). |
| 2 | **No Clean Architecture layering.** The crate list is grouped by feature only. Nothing stops `pd-ui-slint` from calling SQLite directly, or the domain from depending on Tokio. | High | Four layers, Domain → Application (ports) → Infrastructure (adapters) → Presentation, with a composition root per platform. An automated `xtask check-layers` fails CI on any illegal dependency (§2.2). |
| 3 | **Circular stage ordering.** Stage 4 (PRoot) and Stage 5 (Ubuntu) must use the "Universal Installer state machine", but `pd-installer` is not built until **Stage 9**. Stage 6 registers into a "Toolchain Registry" that belongs to Stage 8/9. | High | Add **Stage 3.5 — Installer Core**: state machine, resumable download, streaming SHA-256, safe extraction, rollback. Stage 9 then *extends* it with APT/npm/pip/Cargo and other methods. Move a minimal Environment Registry to Stage 3.5 as well. |
| 4 | **Logging and redaction arrive late.** The Diagnostics stage is 7, but Stage 2 already requires "logging hooks", and secrets can leak from the first day. | Medium | Put `tracing` plus a **redaction layer** in Stage 0. Stage 7 builds the aggregator and UI on top of it. |
| 5 | **Android 10+ blocks running binaries from writable app storage (W^X).** Apps that target API 29+ cannot `exec` files they downloaded into their data directory. The roadmap's "install proot into app-private executable storage, `chmod +x`" will fail on modern Android. | **Critical** | Ship `proot` and its loader inside the APK as `jniLibs/arm64-v8a/libproot.so` and `libproot-loader.so`, because `nativeLibraryDir` is executable. Programs inside the Ubuntu rootfs then run through proot's ptrace loader. Validate this in a **spike before Stage 4**. |
| 6 | **Store policies.** Google Play restricts apps that download and run executable code from outside Play. iOS App Store guideline 2.5.2 forbids it outright. | **Critical (distribution)** | iOS: remote execution only, as the documents already say. Android: plan **two channels**: a full build (GitHub Releases / F-Droid / direct APK) and a Play build limited to a remote runner. Decide this early because it affects the Stage 4–6 design. |
| 7 | **"Google ADK" has no official Rust SDK.** ADK ships for Python, Java, Go and TypeScript. | Medium | Implement an **ADK-aligned Rust orchestrator** (`SequentialAgent`, `ParallelAgent`, `LoopAgent`, etc.) as your own crate. Do not promise binary compatibility with ADK. |
| 8 | **The Skills Blueprint contradicts the stack.** It mentions **LiteRT-LM** and **SQLite/Room** (Android/Kotlin tools). | Medium | Standardize on `llama.cpp` through Rust FFI (`llama-cpp-2`) and `rusqlite`. Edit the blueprint to match. |
| 9 | **Stage 0 is too large** for one session: workspace, 4+ platform shells, adaptive navigation, 20 themes, SQLCipher, OS keystores and crypto. | High | Split it into **sub-milestones 0.1–0.8**, each with its own gate (§3). |
| 10 | **Animating gradients in Slint.** Slint animates `color` properties smoothly, but interpolation between two gradient `brush` values may not be smooth. | Medium | Model every gradient stop as its own animated `color` property and build each `@linear-gradient(135deg, …)` from those colors. Then theme switching always animates. Prove it in milestone 0.4. |
| 11 | **Hand-maintained theme tokens will drift** across 20 appearances × ~60 tokens (~1,200 values). | Medium | Use **one source of truth** (`themes/*.toml`). A `build.rs` generates the `PocketDevTheme` Slint global, and a Rust test computes **WCAG contrast** for every text/background pair in all 20 appearances. The theme audit becomes an automated check, not a manual review. |
| 12 | **Slint has no terminal widget.** | Medium | The terminal model uses the `alacritty_terminal` grid/parser (or `vte` plus your own grid). Rendering is a spike: (a) virtualized rows of `Text`, or (b) glyphs rasterized with `cosmic-text`/`swash` into a `SharedPixelBuffer` image. Measure both on a mid-range Android phone. |
| 13 | **SQLCipher + FTS5 + `sqlite-vec` on 5 targets** is a hard cross-compilation problem, especially vendored OpenSSL on iOS and Android. | Medium | Use `rusqlite` with `bundled-sqlcipher-vendored-openssl` (fallback: SQLite3MultipleCiphers, which needs no OpenSSL). Register `sqlite-vec` statically with `sqlite3_auto_extension`, not as a loadable extension, which mobile platforms forbid. Prove it on all targets in 0.7. |
| 14 | **The Android Keystore cannot export AES keys**, but SQLCipher needs raw key bytes. | Medium | **Key wrapping:** generate a random 256-bit DB key, encrypt it with a non-exportable Keystore/Keychain key, and store only the wrapped blob. The same pattern works on all platforms through one `VaultPort`. |
| 15 | **Slint licensing.** Slint is under GPLv3, the Royalty-Free license, or a commercial license. The Royalty-Free license covers desktop, mobile and web apps but **requires attribution** (an "About Slint" badge or notice). | Medium | Choose a license now. With Royalty-Free, add the attribution to the About screen in 0.5. Also track GPL-2 `proot`, which you distribute separately: publish its source offer. |
| 16 | **`#![forbid(unsafe_code)]` is impossible in some crates** (PTY, JNI, FFI). | Low | `forbid` in Domain, Application and pure crates. `deny` plus audited `#[allow]` modules in the platform shims. CI lists every `unsafe` block (`cargo geiger`). |
| 17 | **Accessibility and system font scale on mobile.** Slint's accessibility (AccessKit) is strongest on desktop. Reading the system font scale needs a platform bridge. | Medium | Add the font-scale bridge in 0.3. Track screen-reader coverage per platform as a known limitation in Diagnostics. Do not claim support before testing it. |
| 18 | **Slint's iOS backend is newer than the others.** | Medium | Pin the Slint version and run a "hello" spike on a real iPhone in 0.2. This needs a Mac and Xcode. |

### 1.3 Platform reality summary

```
                  Desktop (Win/mac)   Android        iOS/iPadOS        Web (WASM)
UI + themes       native              native         native            canvas, WebGL
Local shell/PTY   yes (ConPTY/pty)    yes + PRoot    NO -> SSH         NO -> WS gateway
Local compilers   yes                 PRoot Ubuntu   NO -> remote      NO -> remote
Encrypted DB      SQLCipher           SQLCipher      SQLCipher         IndexedDB/OPFS + WebCrypto
Local LLM         llama.cpp           llama.cpp      llama.cpp(Metal)  optional/limited (WebGPU later)
Threads           Tokio multi         Tokio multi    Tokio multi       single-thread executor
```

---

## Part 2 — Target architecture

### 2.1 Principles

1. **Dependency Rule:** source dependencies point inward only. Domain knows nothing about Slint, SQLite, Tokio, the OS or the network.
2. **Ports and Adapters:** the Application layer defines traits (ports). Infrastructure implements them (adapters). Each platform's composition root chooses the adapters.
3. **Immutable snapshots to the UI:** workers compute; the UI only renders snapshots pushed via `slint::invoke_from_event_loop` (desktop/mobile) or `slint::spawn_local` (web).
4. **Zero GC, bounded memory:** ring buffers for terminal and log output, `Arc<str>`/`SharedString` for shared text, `zeroize` for secrets, and no unbounded channels.

### 2.2 Layers and workspace layout

```text
pocketdev-studio/
├── Cargo.toml                    # [workspace], [workspace.dependencies], [workspace.lints]
├── rust-toolchain.toml           # pinned stable + all targets
├── deny.toml                     # cargo-deny: licenses, advisories, bans
├── themes/                       # 10 family TOML files (single source of truth)
├── assets/icon/                  # transparent master + per-platform icon sets (done)
├── crates/
│   ├── domain/                   # LAYER 1, pure: #![forbid(unsafe_code)], no I/O
│   │   ├── pd-core/              # ids, errors, Result types, value objects, InstallState machine
│   │   └── pd-theme-model/       # ThemeFamily, ThemeMode, token structs, WCAG math
│   ├── application/              # LAYER 2, use cases + ports (traits); no concrete I/O
│   │   ├── pd-app/               # AppService, SettingsUseCases, ThemeUseCases
│   │   └── pd-ports/             # VaultPort, KeyValueStore, Clock, Executor, EventBus, FileSystemPort
│   ├── infrastructure/           # LAYER 3, adapters implementing ports
│   │   ├── pd-crypto/            # AES-256-GCM, Argon2id, SHA-256 streaming, Ed25519 (RustCrypto)
│   │   ├── pd-storage/           # SQLCipher (WAL), migrations; web: IndexedDB adapter
│   │   ├── pd-vault/             # key wrapping over Keystore/Keychain/DPAPI/WebCrypto
│   │   ├── pd-observability/     # tracing subscriber + redaction layer + ring-buffer sink
│   │   └── pd-runtime-exec/      # Tokio (native) / wasm-bindgen-futures (web) Executor
│   ├── presentation/             # LAYER 4
│   │   └── pd-ui-slint/          # .slint components, generated theme global, view-models/presenters
│   └── platform/                 # thin OS shims; the only place for JNI/ObjC/FFI unsafe
│       ├── pd-platform-android/  # jni: Keystore, font scale, SAF, foreground service
│       ├── pd-platform-apple/    # Keychain (security-framework), font scale
│       ├── pd-platform-windows/  # DPAPI / Credential Manager
│       └── pd-platform-web/      # WebCrypto, IndexedDB, WS gateway client
├── apps/                         # COMPOSITION ROOTS (wire adapters -> ports -> UI)
│   ├── desktop/                  # bin: Windows + macOS (+ Linux for CI)
│   ├── mobile/                   # cdylib (Android) + staticlib (iOS)
│   └── web/                      # wasm cdylib + index.html (trunk)
├── platforms/
│   ├── android/                  # minimal Gradle shell, GameActivity, manifest, jniLibs
│   ├── ios/                      # minimal Xcode project hosting the staticlib
│   ├── windows/                  # MSIX manifest, .ico
│   └── macos/                    # Info.plist, .icns, entitlements, notarization config
└── xtask/                        # cargo xtask: check-layers, gen-icons, bundle-*, ci
```

Feature crates from the roadmap (`pd-terminal`, `pd-installer`, `pd-env`, `pd-mcp`, …) follow the same split as they arrive. Example: `pd-terminal` (parser and grid, pure) goes in Domain/Application, and `pd-pty` (portable-pty/ConPTY) goes in Infrastructure.

**Allowed dependencies (enforced by `cargo xtask check-layers` reading `cargo metadata`):**

| From \ To | domain | application | infrastructure | presentation | platform |
|---|---|---|---|---|---|
| domain | ✓ | ✗ | ✗ | ✗ | ✗ |
| application | ✓ | ✓ | ✗ | ✗ | ✗ |
| infrastructure | ✓ | ✓ (ports) | ✓ | ✗ | ✓ |
| presentation | ✓ | ✓ | ✗ | ✓ | ✗ |
| apps (root) | ✓ | ✓ | ✓ | ✓ | ✓ |

### 2.3 Runtime and threading model

```
 ┌──────────── UI thread (Slint event loop) ────────────┐
 │  .slint views  ← properties/models ←  Presenters     │
 │        │ callbacks                        ▲           │
 └────────┼──────────────────────────────────┼──────────┘
          ▼ Command (enum, owned)            │ Snapshot (immutable)
 ┌──────────── Executor (Tokio runtime / wasm local) ───┐
 │  Use cases (pd-app) → Ports → Adapters (DB, vault, …) │
 │  CancellationToken per task; bounded mpsc channels    │
 └──────────────────────────────────────────────────────┘
```

- The UI never awaits I/O. Callbacks send a `Command`. Results come back as `Snapshot`s applied through a `slint::Weak<AppWindow>`.
- The `Executor` port hides Tokio vs. WASM so use cases compile unchanged for the web.
- Shutdown: the root token is cancelled, then tasks are drained with a timeout, then the DB connection is closed. This is the start of Constitution Law 7.

### 2.4 Adaptive layout engine (Slint)

- `global Layout { in-out property <length> width; out property <WindowSizeClass> size-class; }`, computed from the root window's **logical** width: Compact < 600, Medium < 840, Expanded < 1200, Large < 1600, otherwise ExtraLarge.
- `AppShell` switches between `PocketDevBottomNavigation` (Compact), `PocketDevNavigationRail` (Medium) and `PocketDevNavigationDrawer` plus multi-pane (Expanded and up) with **one navigation model**: a single `current-route` property owned by the Rust `NavigationState`.
- `PocketDevTopBar` is the only owner of page titles and is centered. Start-aligned exceptions get dedicated components (`CodeSurface`, `TerminalSurface`, `ChatBubble`, `DataTable`) so the exception is part of the type, not scattered `horizontal-alignment` overrides.
- Transient overlays (`PopupWindow`, sheets, FAB menus) live only in Slint-local state and are **never** stored in the Rust state or the DB. A test resizes across every breakpoint and asserts that no overlay is open.
- Touch targets are at least 48 px on touch platforms, from `Platform.is-touch`. Font scale comes from `Platform.font-scale`, up to 2.0.
- TV: the drawer layout plus `FocusScope` D-pad traversal and themed focus rings.

### 2.5 Theme engine (20 appearances)

```
themes/pure_violet.toml ──┐
themes/ivory_indigo.toml ─┤   build.rs (pd-ui-slint)   ┌─> generated/theme.slint  (global PocketDevTheme)
   … 10 files             ├─────────────────────────────┤
                          │   pd-theme-model (Rust)    └─> Rust ThemeTokens (for tests, diagnostics)
                          └─> cargo test: WCAG ≥ 4.5:1 body text, ≥ 3:1 large text/icons,
                              gradient stop ΔE ≥ threshold (visible 3-stop rule),
                              dark-mode background never near-black or neutral gray (chroma/hue check)
```

- Token groups: background (3 stops), surface, elevated surface, card A/B/C (start/middle/end/border/selected-border/shadow/glow), text (primary/secondary/muted/on-accent/heading/section/caption), accent, icon, nav, FAB, controls, divider, status (success/warning/error/info), code surface, terminal (16 ANSI colors + foreground/background/cursor/selection), glass overlay.
- Switching themes sets the target colors in Rust. Every stop is an `animate`d `color`, so the change is smooth with no reload and no terminal reset. Reduced motion sets the duration to 0.
- `cargo xtask theme-gallery` renders all 20 appearances to PNG through Slint's software renderer for the human-eye review in the checklist.

### 2.6 Platform honesty matrix (with Web)

| Capability | Windows / macOS | Android | iOS / iPadOS | Web |
|---|---|---|---|---|
| UI, themes, editor, settings | Native | Native | Native | WASM canvas |
| Encrypted local DB | SQLCipher | SQLCipher | SQLCipher | OPFS/IndexedDB + AES-GCM (WebCrypto) |
| Local terminal | ConPTY / pty | Native shell + PRoot | ✗ (SSH) | ✗ (remote via WS gateway) |
| Local toolchains | Native | PRoot Ubuntu ARM64 | ✗ (remote) | ✗ (remote) |
| Local LLM | llama.cpp | llama.cpp (RAM/thermal gated) | llama.cpp Metal | ✗ initially |
| SSH | russh | russh | russh | via gateway only |
| ADB | Native | Native | Via remote | ✗ |

### 2.7 Technology choices (pin versions in `Cargo.lock`, review quarterly)

| Concern | Choice | Notes |
|---|---|---|
| UI | `slint` (latest 1.x) | backend-winit; renderer Skia or FemtoVG per platform; software renderer for tests |
| Async | `tokio` (rt-multi-thread) / `wasm-bindgen-futures` | behind the `Executor` port |
| Errors | `thiserror` (libraries), no `anyhow` below the apps layer | typed errors map to user-facing messages |
| Logs | `tracing` + `tracing-subscriber` + custom redaction layer | ring-buffer sink feeds Diagnostics |
| Crypto | `aes-gcm`, `argon2`, `sha2`, `ed25519-dalek`, `x25519-dalek`, `rand_core`, `zeroize`, `secrecy` | all RustCrypto; known-answer self-tests at startup |
| DB | `rusqlite` (`bundled-sqlcipher-vendored-openssl`) + `rusqlite_migration` + `sqlite-vec` | WAL mode; `PRAGMA integrity_check` job |
| Keystore | `security-framework` (Apple), `windows` DPAPI, `jni` → Android Keystore, `web-sys` SubtleCrypto | all behind `VaultPort` |
| Serialization | `serde`, `toml`, `serde_json` | |
| Later stages | `portable-pty`, `alacritty_terminal`/`vte`, `russh`, `reqwest` (rustls), `llama-cpp-2`, `tree-sitter`, `notify` | |
| Quality | `cargo clippy -D warnings`, `cargo nextest`, `cargo deny`, `cargo geiger`, `cargo llvm-cov`, `cargo fmt --check` | |
| Builds | desktop: `cargo`; Android: `cargo-ndk` + Gradle shell; iOS: `cargo` staticlib + `xcodebuild`; Web: `trunk` | |

---

## Part 3 — Stage 0 rebuilt as eight verifiable sub-milestones

Each sub-milestone takes one session and ends with: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo nextest run && cargo deny check && cargo xtask check-layers`, a manual run on the stated targets, and a commit.

| # | Sub-milestone | Deliverables | Acceptance gate |
|---|---|---|---|
| **0.1** | Workspace and governance | Workspace, layer folders, `[workspace.lints]` (`unsafe_code = "forbid"` per layer), `rust-toolchain.toml`, `deny.toml`, `xtask check-layers`, GitHub Actions matrix (ubuntu/windows/macos + android + ios + wasm build jobs), `pd-core` error and ID types, `CLAUDE.md`/`CONTRIBUTING.md` with the Constitution | CI green on all jobs; a deliberately illegal dependency makes `check-layers` fail |
| **0.2** | Platform shells "hello" | Desktop window, Android APK (GameActivity), iOS app (Xcode), Web (trunk); transparent icons wired into every shell; Slint license attribution decided | App launches on a real Android phone, iPhone/iPad, Windows, macOS and in Chrome/Safari/Firefox; screenshots stored as evidence |
| **0.3** | Executor + observability | `Executor` port with Tokio and WASM adapters; Command/Snapshot bridge; `tracing` with redaction layer and ring-buffer sink; platform `font-scale`/`is-touch` bridge | Test: a slow use case doesn't block the UI (frame-time probe); redaction unit tests cover API keys, bearer tokens, PEM keys and `*_TOKEN=` env vars |
| **0.4** | Theme engine | 10 TOML families, generator → `theme.slint`, animated per-stop colors, Light/Dark toggle, `theme-gallery` | WCAG/ΔE/dark-hue tests pass for all 20; gallery PNGs reviewed by eye; switching themes keeps a running counter/text-field state |
| **0.5** | Adaptive layout + navigation | `WindowSizeClass`, AppShell with bottom navigation/rail/drawer, `PocketDevTopBar`, centered card primitives (A/B/C), start-aligned exception components, overlay reset rule, About screen | Resizing across all breakpoints and rotating on device preserves state; overlay test passes; layout holds at 200 % font scale on Compact |
| **0.6** | `pd-crypto` | AES-256-GCM, Argon2id (mobile-tuned params), streaming SHA-256, Ed25519; startup known-answer self-test | NIST/RFC test vectors pass; Argon2 timing measured on a low-end phone; no secret type implements `Debug`/`Display` |
| **0.7** | Vault + encrypted storage | `VaultPort` key wrapping per platform; SQLCipher WAL DB; migrations; `sqlite-vec` and FTS5 compiled in; web storage adapter | DB opens on all targets; the DB file is unreadable without the key (test); integrity check passes; vec/FTS smoke queries pass |
| **0.8** | Settings persistence + Stage 0 sign-off | Theme family/mode persisted through use case → port → DB; restored on cold start; full checklist run | Every item in the roadmap's "Every-Build Checklist" that applies to Stage 0 passes, with recorded evidence |

**Needed from you for 0.2 onward:** a Mac with Xcode for iOS/macOS builds and signing (an Apple Developer account for devices), a physical Android ARM64 phone, and a Windows machine or VM. This container can build and test Linux, the Android cross-compile and WASM, but it cannot run iOS or sign Apple builds.

---

## Part 4 — Revised overall stage order

| Order | Stage | Change from the original roadmap |
|---|---|---|
| 0 | Foundation (0.1–0.8) | Split; observability, redaction and the Web target added |
| S1 | **Spikes** (before the stages that depend on them) | Terminal renderer performance; Android W^X `libproot.so` exec; iOS Slint on device; Web WS gateway shell |
| 1 | Terminal Foundation | Uses the spike's renderer; on Web it binds to the remote session |
| 2 | Session + `ExecutionEnvironment` trait | Trait lives in `pd-ports`; adds a `RemoteGateway` implementation for Web |
| 3 | Runtime Manager | — |
| **3.5** | **Installer Core + minimal Env Registry** | **New**: fixes the circular dependency with Stages 4–6 |
| 4–6 | PRoot → Ubuntu → Linux Foundation | PRoot packaged as `jniLibs`; separate Play/full distribution channels |
| 7 | Diagnostics Center | Builds on the Stage 0 tracing sink |
| 8 | Environment Manager (full) | Extends the 3.5 registry |
| 9 | Universal Installer (full methods) | Extends the 3.5 core |
| 10–23 | As written | ADK-aligned orchestrator in Rust; `llama.cpp` replaces LiteRT; `rusqlite` replaces Room |

---

## Part 5 — Top risks register

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Android exec restrictions or Play policy block local Linux | High | Critical | Spike S1 early; two distribution channels; remote runner fallback |
| Terminal rendering too slow on mid-range phones | Medium | High | Spike two renderers, damage-region updates, frame-time budget test |
| SQLCipher/OpenSSL cross-compile pain | Medium | Medium | Vendored builds in CI from 0.1; SQLite3MultipleCiphers fallback |
| Scope (24 stages, very large) | High | High | Deliver an "MVP slice" after Stage 3.5: desktop + Android terminal and installer. Release internally before AI stages |
| Slint feature gaps (iOS maturity, mobile accessibility) | Medium | Medium | Pin versions; upstream issues; honest capability flags in Diagnostics |
| Licensing (Slint, proot GPL, model licenses) | Medium | High | Decide in 0.2; `cargo deny` license policy; per-model license display in Stage 13 |

---

## Part 6 — App icon (completed)

The uploaded icon **already had a real transparent background**. It looks black only in some previews. Processing done:

- Removed near-invisible alpha noise (alpha < 6 → 0) so no faint square appears on light backgrounds.
- Made solid areas fully opaque (the source maxed out at alpha 253, which is slightly see-through).
- Trimmed to the artwork, centered it on a square, and exported a 1024 px transparent master.
- Generated sets in `assets/icon/`: Android (legacy + adaptive foreground inside the 66 dp safe zone + Play 512), iOS sizes, Web (favicon.ico, 16–512 PNG for PWA), Windows (`.ico` 16–256 + tile PNGs), macOS (`.icns`).

**Platform constraints you should know:**
- **iOS:** the App Store requires the 1024 px marketing icon and home-screen icons to have **no alpha channel**; iOS fills transparent pixels with black. A truly transparent iOS home-screen icon is not possible. Options: (a) choose one fill color only for iOS; (b) in iOS 18+, provide the transparent version as the **dark/tinted** variant, where the system supplies the background. Everything else (Android, Windows, macOS, Web) stays transparent.
- **Android adaptive icons** always require a background layer. Use a fully transparent `<color>` so launchers show only the artwork, though some launchers apply their own mask shape. The legacy `ic_launcher.png` files are transparent.
