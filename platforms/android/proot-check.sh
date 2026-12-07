#!/usr/bin/env bash
# Stage 4.3 (CI emulator): asks the app (built with the `spikes` feature) to
# install Ubuntu base with its own installer and run commands in it through
# the proot this APK ships. The checks are in apps/mobile/src/proot_check.rs.
#
# Fails when the check did not finish or any check failed.
#
# Usage: platforms/android/proot-check.sh   (x86_64 emulator)
set -euo pipefail

PKG=studio.pocketdev
ACTIVITY=android.app.NativeActivity
OUT="${SMOKE_LOG_DIR:-.}"
LOG="$OUT/android-proot-check.log"
# Ubuntu 24.04.5 base for x86_64 (the emulator's ABI), with the SHA-256
# from cdimage.ubuntu.com's SHA256SUMS.
REQUEST="ubuntu-check https://cdimage.ubuntu.com/ubuntu-base/releases/24.04/release/ubuntu-base-24.04.5-base-amd64.tar.gz e77b6f10c2590cef872b33ee9f635a0e3fd1f57fb074c0e52b5c7f56147a0c86 30028293"

adb shell am force-stop "$PKG"
adb shell "echo '$REQUEST' | run-as $PKG sh -c 'cat > files/proot-check.request'"
adb logcat -c
adb shell am start -W -n "$PKG/$ACTIVITY"

done=0
# The download (30 MB) and unpacking take most of the time.
for _ in $(seq 1 150); do
  if adb logcat -d -s PocketDev:I | grep -q "proot check: done"; then done=1; break; fi
  sleep 2
done
adb logcat -d -s PocketDev:I | grep -E "proot check|pd::proot" > "$LOG" || true
adb logcat -d > "$OUT/android-proot-check-full.log" || true
adb shell am force-stop "$PKG"
adb shell run-as "$PKG" rm -rf files/proot-check.request files/environments/envs/ubuntu-check || true

echo "── Stage 4.3 proot check"
cat "$LOG"
if [ "$done" != 1 ]; then
  echo "::error::the proot check did not finish; see android-proot-check-full.log"
  grep -iE "pd::proot|pd::install|proot|avc: denied" "$OUT/android-proot-check-full.log" | tail -n 60 || true
  exit 1
fi
if grep -q ": FAIL" "$LOG"; then
  echo "::error::a proot check failed"
  exit 1
fi
