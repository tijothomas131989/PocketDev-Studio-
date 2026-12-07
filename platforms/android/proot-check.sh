#!/usr/bin/env bash
# Stage 4.3 and 5 (CI emulator): asks the app (built with the `spikes`
# feature) to install Ubuntu from its catalogue with its own installer, and
# run commands in it through the proot this APK ships: apt, then the
# developer tools (Stage 6). The
# checks are in apps/mobile/src/proot_check.rs.
#
# Fails when the check did not finish or any check failed.
#
# Usage: platforms/android/proot-check.sh   (x86_64 emulator)
set -euo pipefail

PKG=studio.pocketdev
ACTIVITY=android.app.NativeActivity
OUT="${SMOKE_LOG_DIR:-.}"
LOG="$OUT/android-proot-check.log"
# The catalogue entry to install: Ubuntu 24.04 LTS, for the emulator's
# architecture (apps/mobile/src/proot_check.rs picks it from the catalogue).
REQUEST="ubuntu-24-04"

adb shell am force-stop "$PKG"
adb shell "echo '$REQUEST' | run-as $PKG sh -c 'cat > files/proot-check.request'"
adb logcat -c
adb shell am start -W -n "$PKG/$ACTIVITY"

done=0
# The download (30 MB), unpacking and apt (the developer tools: about
# 100 MB) take most of the time.
for _ in $(seq 1 750); do
  if adb logcat -d -s PocketDev:I | grep -q "proot check: done"; then done=1; break; fi
  sleep 2
done
adb logcat -d -s PocketDev:I | grep -E "proot check|pd::proot" > "$LOG" || true
adb logcat -d > "$OUT/android-proot-check-full.log" || true
adb shell am force-stop "$PKG"
adb shell run-as "$PKG" rm -rf files/proot-check.request files/environments/envs/ubuntu-24-04 || true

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
