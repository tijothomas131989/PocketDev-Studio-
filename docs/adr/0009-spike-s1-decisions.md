# ADR 0009: Decisions from spike S1

- Status: Accepted (spike S1; S1.4 pending a device)
- Context: `FOUNDATION_PLAN` Part 4 (spikes before the stages that depend on them) and §1.2
  findings #1 (web), #5 (Android W^X) and #12 (no terminal widget). The evidence is in
  `docs/spikes/S1-report.md`.

## Decision

1. **Android runs programs from `nativeLibraryDir`, and rootfs programs through proot.**
   - Programs ship as `jniLibs/<abi>/lib<name>.so`, with every shared library they need. The APK
     keeps them extracted (`useLegacyPackaging`).
   - The directory is found from the process's own memory map
     (`pd_platform_android::native_exec`).
   - Programs inside the Ubuntu rootfs are started through proot. This was proven on Android 14:
     a file refused with EACCES ran through proot's loader.
   - Stage 4 builds proot and talloc from pinned sources (the spike used Termux's packages) and
     publishes proot's GPL-2.0 source offer.
2. **The terminal is drawn as one raster image per row ("renderer C").**
   - Rust draws cells through a glyph cache, so the grid is exact: no drift and no ligatures.
     Wide characters and fallback fonts are under our control.
   - Only changed rows are redrawn and uploaded; scrolling moves rows in the model.
   - Slint `Text` per run (renderer A) is rejected for the terminal. It drifts off the cell grid
     unless corrected, always shapes ligatures, and costs most on full-screen redraws.
   - A single whole-screen image (B) is rejected too: every keystroke re-uploads the whole
     screen.
   - Stage 1 adds: scale-factor rasterisation, cursor and selection, wide characters, faster
     blending, and an on-device frame-time probe.
3. **The web terminal goes through a WebSocket gateway with this protocol.**
   - Binary frames carry terminal bytes; JSON text frames carry control messages.
   - Authentication is the first message.
   - The `Origin` allow list is checked at the handshake (HTTP 403 otherwise).
   - Secrets are never placed in a URL query.
   - Messages and sessions are capped, and the shell is killed when the socket closes.
   - Stage 2's `RemoteGateway` adds TLS, user authentication, per-user limits and idle timeouts.
4. **Spikes live in `spikes/`, a layer of their own.** A spike may depend on anything; nothing
   else may depend on a spike (`cargo xtask check-layers`). Spike code inside a product crate
   stays behind a cargo feature that release builds do not enable (the mobile app's `spikes`).

## Consequences

- Stage 1 (terminal) and Stage 4 (proot) start from measured, working code rather than
  assumptions.
- Three results still wait on hardware:
  - proot start-up and policy behaviour on a real ARM64 phone (204 ms median on the emulator);
  - terminal frame times on a mid-range phone;
  - Slint on a real iPhone (S1.4).
