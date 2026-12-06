#!/usr/bin/env bash
# Spike S1.1 (CI emulator): asks the app (built with the `spikes` feature)
# to run its exec experiments, and prints the results from logcat. The
# experiments are described in apps/mobile/src/spike_exec.rs.
#
# This records findings; it fails only when the experiments did not run at
# all, not when a finding is unexpected.
#
# Usage: platforms/android/spike-exec.sh
set -euo pipefail

PKG=studio.pocketdev
ACTIVITY=android.app.NativeActivity
OUT="${SMOKE_LOG_DIR:-.}"
LOG="$OUT/android-spike-exec.log"

adb shell am force-stop "$PKG"
adb shell setprop debug.pocketdev.spike exec || true
adb shell run-as "$PKG" touch files/spike-exec.request
adb logcat -c
adb shell am start -W -n "$PKG/$ACTIVITY"

done=0
for _ in $(seq 1 90); do
  if adb logcat -d -s PocketDev:I | grep -q "spike exec: done"; then done=1; break; fi
  sleep 2
done
adb logcat -d -s PocketDev:I | grep "spike exec" > "$LOG" || true
adb logcat -d > "$OUT/android-spike-exec-full.log" || true
adb shell am force-stop "$PKG"
adb shell run-as "$PKG" rm -f files/spike-exec.request || true
adb shell setprop debug.pocketdev.spike '""' || true

echo "── spike S1.1 results"
cat "$LOG"
if [ "$done" != 1 ]; then
  echo "::error::the exec spike did not finish; see android-spike-exec-full.log"
  grep -iE "pd::spike|proot|avc: denied" "$OUT/android-spike-exec-full.log" | tail -n 60 || true
  exit 1
fi
if grep -q "UNEXPECTED" "$LOG"; then
  echo "::warning::spike S1.1 has unexpected findings (recorded, not a failure)"
fi
