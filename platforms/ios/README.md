# iOS / iPadOS shell

Status: **written but not yet run.** It needs a Mac with Xcode, so it has not been verified.
The Rust side already passes `cargo check -p pocketdev-mobile --target aarch64-apple-ios`.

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
