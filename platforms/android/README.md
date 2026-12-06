# Android shell

Status: **written but not yet built.** This development environment's network blocks
Google's Android SDK host (`dl.google.com`), so the APK has not been built or run here.
CI builds it on GitHub's Ubuntu runners, which ship the Android SDK and NDK.

## Prerequisites
- Android SDK (platform 35) and NDK; `ANDROID_HOME` and `ANDROID_NDK_HOME` set
- JDK 17+
- `rustup target add aarch64-linux-android x86_64-linux-android`
- `cargo install --locked cargo-ndk`

## Build
```bash
# 1. Rust → libpocketdev_mobile.so for each ABI
cargo ndk -t arm64-v8a -t x86_64 -P 26 \
  -o platforms/android/app/src/main/jniLibs \
  build -p pocketdev-mobile --lib --release
# 2. Package the APK
cd platforms/android && ./gradlew assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

## Design notes
- No Java/Kotlin code yet: `android.app.NativeActivity` loads the Rust library.
- `configChanges` keeps the activity alive across rotation, resize and fold/unfold,
  so state survives (Constitution law 6).
- `useLegacyPackaging`/`extractNativeLibs` keep `.so` files on disk. Stage 4 runs
  PRoot from `nativeLibraryDir`, the only executable app location on Android 10+.
- The adaptive icon background is fully transparent.
- Leanback launcher category and optional touchscreen allow Android TV installs.
