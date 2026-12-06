#!/bin/bash
# Xcode pre-build step: builds the Rust iOS binary for the selected platform
# and installs it as the app executable.
set -euo pipefail

# Xcode runs scripts with a minimal PATH; add rustup's default location.
export PATH="$HOME/.cargo/bin:$PATH"

case "${PLATFORM_NAME:-iphoneos}" in
  iphonesimulator)
    if [ "${NATIVE_ARCH:-arm64}" = "x86_64" ]; then TARGET=x86_64-apple-ios; else TARGET=aarch64-apple-ios-sim; fi ;;
  *) TARGET=aarch64-apple-ios ;;
esac

if [ "${CONFIGURATION:-Debug}" = "Release" ]; then PROFILE=release; FLAG=--release; else PROFILE=debug; FLAG=; fi

cd "$(dirname "$0")/../.."
cargo build -p pocketdev-mobile --bin pocketdev-ios --target "$TARGET" $FLAG

mkdir -p "$TARGET_BUILD_DIR/$EXECUTABLE_FOLDER_PATH"
cp "target/$TARGET/$PROFILE/pocketdev-ios" "$TARGET_BUILD_DIR/$EXECUTABLE_PATH"
