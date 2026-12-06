#!/usr/bin/env bash
# Runs the simulator build on an iOS simulator (CI, macOS) and checks the
# startup self-check in the app's console output. Launches twice: the second
# launch must reopen the encrypted database (Keychain KEK unwrap).
#
# Usage: platforms/ios/ci-smoke.sh path/to/PocketDevStudio.app
set -euo pipefail

APP="$1"
BUNDLE=studio.pocketdev
OUT="${SMOKE_LOG_DIR:-.}"

UDID="$(xcrun simctl list devices available -j | python3 -c '
import json, sys
devs = json.load(sys.stdin)["devices"]
ios = [d for rt, ds in devs.items() if "iOS" in rt for d in ds if d["name"].startswith("iPhone")]
print(ios[-1]["udid"])')"
echo "Simulator: $UDID"
xcrun simctl boot "$UDID" || true
xcrun simctl bootstatus "$UDID" -b
xcrun simctl install "$UDID" "$APP"

launch() {
  local run="$1" log="$OUT/ios-run-$1.log"
  : > "$log"
  xcrun simctl launch --console-pty --terminate-running-process "$UDID" "$BUNDLE" > "$log" 2>&1 &
  local pid=$!
  for _ in $(seq 1 60); do
    if grep -qE "self-check (passed|found problems)" "$log" \
      && grep -qE "settings (restored|cannot be read)" "$log"; then break; fi
    sleep 2
  done
  xcrun simctl terminate "$UDID" "$BUNDLE" || true
  kill "$pid" 2>/dev/null || true
  echo "── run $run"
  grep -E "pd::" "$log" || cat "$log"
}

launch 1
grep -q "Cryptography self-test: PASS" "$OUT/ios-run-1.log"
grep -q "Encrypted storage: PASS" "$OUT/ios-run-1.log"
grep -q "key: Apple Keychain" "$OUT/ios-run-1.log"
grep -q "settings restored (first run: defaults)" "$OUT/ios-run-1.log"

launch 2
grep -q "Encrypted storage: PASS" "$OUT/ios-run-2.log"
grep -q "settings restored" "$OUT/ios-run-2.log"

DATA="$(xcrun simctl get_app_container "$UDID" "$BUNDLE" data)/Library/Application Support/PocketDev Studio"
ls -l "$DATA" | tee "$OUT/ios-files.txt"
grep -q "pocketdev.db" "$OUT/ios-files.txt"
grep -q "pocketdev.key" "$OUT/ios-files.txt"
echo "iOS smoke test passed"
