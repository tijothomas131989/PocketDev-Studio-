# Spike S1 report

`FOUNDATION_PLAN` Part 4 puts four spikes before the stages that depend on them. Each spike
answers one question with running code and a measurement. The code is in `spikes/` (and, for
S1.1, behind the `spikes` feature of the mobile app). It is kept so the results can be re-run.
Nothing in `spikes/` ships: `cargo xtask check-layers` rejects any product crate that depends on
a spike.

| Spike | Question | Answer | Evidence |
|---|---|---|---|
| S1.1 | Can the Android app run programs on Android 10+ (W^X)? | **Yes**: run from `nativeLibraryDir`; rootfs programs in writable storage run through proot. | CI runs 47676037911 and 47677980386, Android 14 emulator |
| S1.2 | How should Slint draw a terminal? | **Renderer C**: one raster image per row. | benchmark below; `docs/evidence/s1.2-*` |
| S1.3 | Can the web client drive a shell through a gateway? | **Yes**: a real shell in the browser; keystroke echo median 0.9–1.0 ms on loopback. | e2e script; `docs/evidence/s1.3-web-terminal.png` |
| S1.4 | Does Slint run on a real iPhone? | **Not yet answered**: it needs your iPhone and Apple account. The simulator passes. | checklist below |

Decisions taken from these results are recorded in ADR 0009.

---

## S1.1 Android: running programs under W^X

**Question.** Android 10+ (apps targeting API 29+) refuses `exec` of files in an app's writable
storage. The plan (`FOUNDATION_PLAN` §1.2 #5) is to:
- ship proot inside the APK as `jniLibs/<abi>/libproot.so`;
- run it from `nativeLibraryDir`, the one app location that may be executed;
- let proot's loader run the programs inside the Ubuntu rootfs.

**Set-up.**
- The CI APK is built with the `spikes` feature (targetSdk 35). It also carries:
  - `libpdprobe.so`: a tiny Rust program that prints a marker (`spikes/exec-probe`);
  - Termux's prebuilt proot 5.1.107.104 with talloc 2.5.0 and libandroid-shmem, checked against
    the SHA-256 in Termux's package index (`platforms/android/fetch-proot.sh`, retired in
    Stage 4.3: CI now builds proot and talloc from pinned sources with
    `platforms/android/build-proot.sh`).
- `platforms/android/spike-exec.sh` asks the app to run the experiments
  (`apps/mobile/src/spike_exec.rs`) and reads the results from logcat.
- `nativeLibraryDir` is found from `/proc/self/maps`, with no JNI
  (`pd_platform_android::native_exec`).

**Result.** Android 14 (API 34) x86_64 emulator, app domain `untrusted_app`:

| # | Experiment | Expected | Result |
|---|---|---|---|
| E1 | Run `libpdprobe.so` from `nativeLibraryDir` | runs | ✅ exit 0, marker printed |
| E2 | Copy it to `files/`, `chmod 700`, run it | refused | ✅ `Permission denied (os error 13)`: W^X confirmed |
| E3 | `libproot.so -0 -r / sh -c 'echo …; id -u'` | runs as fake root | ✅ `pd-proot-ok`, uid `0` |
| E4 | Run the E2 copy **through proot** | runs | ✅ the refused file ran via proot's loader |
| E5 | proot start-up, 5 runs | — | median **204 ms** and **264 ms** in two runs (125–385 ms) |

E4 is the key result. Programs inside an Ubuntu rootfs live in writable storage and cannot be
run directly; through proot they can. This is the mechanism Stages 4–6 depend on.

**Found on the way.**
- The first run failed to link proot: Termux's build also needs `libandroid-shmem.so`. Every
  shared library proot needs must be packaged as `lib*.so` too.
- `useLegacyPackaging = true` (`extractNativeLibs`) is required. Without it the libraries stay
  inside the APK and `nativeLibraryDir` has nothing to run.
- The CI script sets both triggers (the `debug.pocketdev.spike` property and the request
  file), so this run does not show whether the app may read the property on its own.

**Not yet known (needs your Android phone, or Stage 4).**
- Start-up time on a real ARM64 phone (the emulator is x86_64 on KVM).
- Behaviour under a vendor's SELinux policy and seccomp filter.
- Play Store policy. Google Play restricts apps that download and run code. The two-channel
  plan in the foundation plan still stands.

**Before release (Stage 4).** Build proot and talloc from pinned sources, not Termux's
packages. Publish the GPL-2.0 source offer for proot.

## S1.2 Terminal renderer

**Question.** Slint has no terminal widget (`FOUNDATION_PLAN` §1.2 #12). Which way of drawing a
character grid is fast enough and correct?

**Set-up** (`spikes/terminal`).
- A minimal `vte`-driven screen: printing, CR/LF, scrolling, SGR 16/256/true colour, bold, cursor
  position and erase. It tracks scrolled lines and changed rows.
- Three renderers:
  - **A: rows of `Text`**: one row element per line, one `Text` per run of same-styled cells;
  - **B: one raster image**: Rust draws cells into a pixel buffer through a glyph cache (`ab_glyph`);
  - **C: raster image per row**: the same drawing as B, one image per line, so only changed rows
    are redrawn and scrolling moves rows in the model.
- Measured headless on Slint's software renderer, with partial repaint. Each case has 240 frames
  after 20 warm-up frames, with JetBrains Mono at 14 px (8×19 px cells), on a 4-core 2.1 GHz
  Xeon VM.
- Three runs; results vary by about ±30% (shared VM), and the ranking did not change.

**Correctness** (same 80×24 screen, `docs/evidence/s1.2-renderer-*.png`).
- **A drifts.** The font's advance is 8.4 px; on an 8 px grid each run of text slides off its
  cells (91.7% of cells agreed with B). Fixed with `letter-spacing` = cell width − advance
  (99.9%).
- **A draws ligatures.** Slint's text shaping turns `-->` and `<>` into single glyphs; a
  terminal must never do that, and Slint offers no switch to turn it off.
- **B and C are exact.** They are identical to each other, and every cell is on the grid.

**Speed** (representative run; full table in `docs/evidence/s1.2-benchmark.md`). p95 frame time
in ms; the budget at 60 Hz is 16.7 ms.

| Grid | Workload | A: Text rows | B: one image | C: image per row |
|---|---|---|---|---|
| 80×24 | typing, 1 char/frame | 0.26 | 1.14 | **0.16** |
| 80×24 | log stream, 40 lines/frame | 3.03 | 1.81 | **1.71** |
| 120×40 | typing | 0.32 | 2.87 | **0.19** |
| 120×40 | log stream | 7.40 | **5.71** | 6.45 |
| 120×40 | full-screen redraw | 6.26 | 6.85 | **5.88** |
| 200×60 | typing | 0.33 | 4.47 | **0.25** |
| 200×60 | log stream | **9.80** | 13.17 | 13.51 |
| 200×60 | full-screen redraw | 21.70 (42 frames over budget) | **15.30** | 18.59 |

**Reading.**
- **Typing**, the latency path, is where C is clearly best. A single changed row costs 0.1–0.3 ms.
  B pays for the whole image every frame: a copy-on-write of the buffer, then a full repaint.
- **Streaming and full redraws** cost about the same for B and C. Their cost is our per-pixel
  blending in Rust, which is not optimised yet (no SIMD, background fill per pixel).
- **A's cost grows with the number of `Text` runs.** It is the worst case for full-screen apps
  like `top` and `htop`.
- **Phones use Slint's GPU renderers, not the software renderer.** For B, every frame re-uploads
  the whole texture, which is costly at phone pixel densities. C uploads only changed rows.

**Decision: renderer C** (ADR 0009). Stage 1 adds:
- rasterising at the window's scale factor (the spike drew at 1×);
- a cursor and a selection overlay;
- wide (CJK) characters and font fallback;
- faster blending (fill backgrounds, blend only glyph pixels);
- an on-device frame-time probe.

**Not yet known.** Frame times on a mid-range Android phone. This needs your phone; Stage 1
adds the on-device probe.

## S1.3 Web: shell through a WebSocket gateway

**Question.** Browsers cannot spawn processes or open a PTY, so on the web the terminal runs on
a machine the user controls, through a gateway (`FOUNDATION_PLAN` §1.2 #1). Does the
whole path work from the Slint/wasm client, how fast is it, and what must the security
boundary be?

**Set-up.**
- **`spikes/gateway`** (native: tokio, tungstenite, `portable-pty`) runs the shell in a PTY.
  - Binary frames carry terminal bytes in both directions.
  - Text frames carry JSON control messages (`auth`, `resize`).
- **`spikes/web-terminal`** (Rust/wasm, Slint) is the browser client. It reuses the S1.2 screen
  and renderer C.
- `spikes/web-terminal/scripts/run-e2e.sh` builds both, starts them on loopback, and drives a
  real `bash` from headless Chromium (Playwright).

**Result** (`docs/evidence/s1.3-web-terminal.png`).
- `echo pd-web-$((6*7)) && uname -s` printed `pd-web-42` and `Linux`, so the shell evaluated
  it.
- Colours (`printf` with SGR) and `ls --color=always` columns rendered correctly.
- **Keystroke echo** (key sent → the shell's echo arrives in the client): median 0.9–1.0 ms,
  p95 1.4–1.6 ms over 110 keys, on loopback.
- The wasm bundle is 6.6 MiB before compression (Slint and two embedded fonts).

**Security boundary** (spike level). Each item is tested:
- `tests/session.rs`: four end-to-end tests against `/bin/sh`;
- the Playwright run.

| Threat | Measure | Test |
|---|---|---|
| Another web page drives the shell from the user's browser (cross-site WebSocket hijacking) | `Origin` must exactly match the allow list, otherwise HTTP 403 at the handshake | integration test; Playwright: a page on `http://localhost:8080` is refused (`origin … is not allowed`) |
| A local process or page without the secret connects | 256-bit random token, checked in constant time, required as the **first** message within 5 s, otherwise close 1008 | wrong token → 1008; input before auth → 1008 |
| The token leaks through URLs, logs or proxies | The token is never in the query string. The page reads it from the URL **fragment**, which browsers never send. The token is printed once. | `Token`'s `Debug` prints `***` |
| Resource abuse | 1 MiB message and frame cap; at most 4 sessions; the shell is killed when the socket closes | — |
| Network exposure | Listens on loopback by default; no TLS in the spike | — |

**Decision** (ADR 0009). The web target keeps the thin-client design, with this protocol and
these rules. Stage 2 builds the real `RemoteGateway` with:
- TLS;
- user authentication instead of a printed token;
- per-user session limits;
- an idle timeout.

## S1.4 iOS on a real device

**Status: prepared; needs you.** The simulator passes in CI on every full run: Keychain-backed
encrypted storage, self-check and restart (run 47671922587). A device run needs:
- a Mac with Xcode;
- an iPhone or iPad;
- an Apple ID set as the signing Team. A free account can install on your own device for 7 days.

**Steps.**
```bash
rustup target add aarch64-apple-ios
brew install xcodegen
cd platforms/ios && xcodegen generate && open PocketDevStudio.xcodeproj
# Signing & Capabilities → Team: your Apple ID. Select your device. Run (⌘R).
```

**What to check, and send me** (screenshots, and the Xcode console text):
1. The app opens and shows the home screen; rotate to landscape and back.
2. Diagnostics → Current health:
   - "Cryptography self-test: PASS";
   - "Encrypted storage: PASS … key: Apple Keychain".
3. Appearance: pick another theme, swipe the app away, open it again. The theme is restored.
4. Scrolling and taps feel smooth, and the text is sharp (not blurry).
5. Settings → Accessibility → Larger Text at a large size. The layout still holds.
6. The Xcode console shows the `pd::` log lines with no `ERROR`.

Device builds do **not** use `platforms/ios/Simulator.entitlements`. Xcode's signing gives the
app its real application identifier and Keychain group.
