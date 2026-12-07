#!/usr/bin/env bash
# Runs the debug APK on an emulator (CI) or a connected device and checks the
# startup self-check in logcat. Launches twice: the second launch must reopen
# the encrypted database created by the first (Android Keystore unwrap).
#
# Usage: platforms/android/ci-smoke.sh [path/to/app-debug.apk]
set -euo pipefail

APK="${1:-platforms/android/app/build/outputs/apk/debug/app-debug.apk}"
PKG=studio.pocketdev
ACTIVITY=android.app.NativeActivity
OUT="${SMOKE_LOG_DIR:-.}"

wait_for_self_check() {
  for _ in $(seq 1 90); do
    local log
    log="$(adb logcat -d -s PocketDev:I)"
    if grep -qE "self-check (passed|found problems)" <<<"$log" \
      && grep -qE "settings (restored|cannot be read)" <<<"$log"; then
      return 0
    fi
    sleep 2
  done
  echo "timed out waiting for the self-check" >&2
  return 1
}

launch() {
  local run="$1"
  # A large buffer: the emulator's own chatter must not push the app's
  # first lines out before a failure is dumped.
  adb logcat -G 16M || true
  adb logcat -c
  adb shell am start -W -n "$PKG/$ACTIVITY"
  local ok=0
  wait_for_self_check || ok=1
  if [ "$ok" -eq 0 ]; then
    # Still alive a while later: the foreground service and the first
    # run's work start after the self-check, and a crash there counts too.
    local pid before
    before="$(adb shell pidof "$PKG" | tr -d '\r' || true)"
    sleep 20
    pid="$(adb shell pidof "$PKG" | tr -d '\r' || true)"
    if [ -z "$before" ] || [ "$pid" != "$before" ]; then
      echo "the app did not stay up: pid '$before', then '$pid'" >&2
      ok=1
    elif adb logcat -d -b crash | grep -q "$PKG"; then
      echo "the app crashed and restarted" >&2
      ok=1
    fi
  fi
  adb logcat -d -s PocketDev:I > "$OUT/android-run-$run.log" || true
  # Everything else the app printed (crashes appear under other tags).
  adb logcat -d > "$OUT/android-run-$run-full.log" || true
  echo "── run $run: PocketDev log"
  cat "$OUT/android-run-$run.log"
  if [ "$ok" -ne 0 ]; then
    # The cause of a crash is logged under other tags (the artifact holds
    # the full log, but it is not always reachable): show it here.
    echo "── run $run: crash buffer"
    adb logcat -d -b crash | tail -n 120 || true
    echo "── run $run: the app's processes"
    local pids
    pids="$(grep -oE "Start proc [0-9]+:$PKG" "$OUT/android-run-$run-full.log" | grep -oE "[0-9]+" | sort -u | tr '\n' '|' || true)"
    grep -E "${pids:+ (${pids%|}) |}$PKG|has died|Killing|lowmemorykiller|crash_dump|NativeActivity" \
      "$OUT/android-run-$run-full.log" | head -n 200 || true
    echo "── run $run: fatal lines"
    grep -E "FATAL|JNI DETECTED|AndroidRuntime|F DEBUG|F libc|Abort message|panicked|ForegroundService|Exception" \
      "$OUT/android-run-$run-full.log" | tail -n 80 || true
  fi
  return $ok
}

adb install -r "$APK"
adb shell am force-stop "$PKG" || true
adb shell pm clear "$PKG"   # first run starts from no database and no key

launch 1
grep -q "Cryptography self-test: PASS" "$OUT/android-run-1.log"
grep -q "Encrypted storage: PASS" "$OUT/android-run-1.log"
grep -q "key: Android Keystore" "$OUT/android-run-1.log"
grep -q "settings restored (first run: defaults)" "$OUT/android-run-1.log"

# Back, then open again: the app goes to the background (same process),
# and comes back to the front instead of hanging on a blank screen.
before="$(adb shell pidof "$PKG" | tr -d '\r')"
adb shell input keyevent KEYCODE_BACK
sleep 3
after="$(adb shell pidof "$PKG" | tr -d '\r' || true)"
echo "Back: pid $before, then '$after'"
adb shell am start -W -n "$PKG/$ACTIVITY"
sleep 5
again="$(adb shell pidof "$PKG" | tr -d '\r' || true)"
resumed="$(adb shell dumpsys activity activities | grep -E "mResumedActivity|topResumedActivity" | head -n 2 || true)"
echo "reopened: pid '$again'; $resumed"
if [ -z "$again" ] || ! grep -q "$PKG" <<<"$resumed"; then
  echo "the app did not come back after Back" >&2
  adb logcat -d -b crash | tail -n 60 || true
  exit 1
fi
if [ -n "$after" ] && [ "$again" != "$before" ]; then
  echo "the app restarted instead of coming back to the front" >&2
  exit 1
fi

adb shell am force-stop "$PKG"
launch 2
grep -q "Encrypted storage: PASS" "$OUT/android-run-2.log"
grep -q "key: Android Keystore" "$OUT/android-run-2.log"
grep -q "settings restored" "$OUT/android-run-2.log"

# The database and the wrapped key exist; the raw key is nowhere on disk.
adb shell run-as "$PKG" ls -l files | tee "$OUT/android-files.txt"
grep -q "pocketdev.db" "$OUT/android-files.txt"
grep -q "pocketdev.key" "$OUT/android-files.txt"
echo "Android smoke test passed"
