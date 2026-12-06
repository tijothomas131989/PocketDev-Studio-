# iOS / iPadOS shell

Status: **verified on the iOS simulator in CI** (encrypted storage with a Keychain-held key,
self-check, restart; `platforms/ios/ci-smoke.sh`). **Not yet run on a physical device**: see
spike S1.4 in `docs/spikes/S1-report.md` for the steps and what to check.

Simulator builds embed `Simulator.entitlements` (via `apps/mobile/build.rs`), because Cargo, not
Xcode, links the executable and the simulator's Keychain refuses an app without entitlements.
Device builds get their entitlements from code signing.

## Build and run
```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
brew install xcodegen
cd platforms/ios
xcodegen generate
open PocketDevStudio.xcodeproj   # select a simulator or device, then Run
```
For a physical device, set your Team under Signing & Capabilities.

## App icon and transparency
iOS fills transparent icon pixels with black, and App Store validation rejects
icons with an alpha channel. Before App Store submission, choose one of:
1. Supply an opaque version of `AppIcon-1024.png` for iOS only.
2. Use the transparent artwork as the iOS 18+ dark/tinted variant and an opaque light variant.
Every other platform keeps the transparent icon.

## Platform limits (honesty matrix)
iOS forbids running downloaded executables, so the terminal and toolchains run on
a remote host over SSH. Local AI (llama.cpp with Metal) and encrypted storage run on the device.
