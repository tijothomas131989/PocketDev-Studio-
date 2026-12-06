# macOS shell

Status: **written but not yet run.** It needs a Mac, so it has not been verified.
The Rust side already passes `cargo check -p pocketdev-desktop --target aarch64-apple-darwin`.

## Build a .app bundle
```bash
cargo build -p pocketdev-desktop --release
APP="target/PocketDev Studio.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/pocketdev-studio "$APP/Contents/MacOS/"
cp platforms/macos/Info.plist "$APP/Contents/"
cp platforms/macos/pocketdev.icns "$APP/Contents/Resources/"
open "$APP"
```
Universal binary: build both `aarch64-apple-darwin` and `x86_64-apple-darwin`, then
`lipo -create`. Signing and notarization come with release packaging.
