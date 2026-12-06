#!/usr/bin/env bash
# Runs the simulator build on an iOS simulator (CI, macOS) and checks the
# startup self-check in the app's console output. Launches twice: the second
# launch must reopen the encrypted database (Keychain KEK unwrap).
#
# The app's stdout and stderr are written straight to files on the host
# (`simctl launch --stdout/--stderr`); `--console-pty` gave no output on CI
# runners. On failure the script prints what it can see (process state,
# crash reports, the unified log, a screenshot path) into the job log,
# because artifacts are not always reachable.
#
# Usage: platforms/ios/ci-smoke.sh path/to/PocketDevStudio.app
set -euo pipefail

APP="$1"
BUNDLE=studio.pocketdev
EXE=PocketDevStudio
OUT="$(cd "${SMOKE_LOG_DIR:-.}" && pwd)"
STARTED="$(date '+%Y-%m-%d %H:%M:%S')"

UDID="$(xcrun simctl list devices available -j | python3 -c '
import json, sys
devs = json.load(sys.stdin)["devices"]
ios = [d for rt, ds in devs.items() if "iOS" in rt for d in ds if d["name"].startswith("iPhone")]
print(ios[-1]["udid"])')"
echo "Simulator: $UDID"
xcrun simctl boot "$UDID" || true
xcrun simctl bootstatus "$UDID" -b > /dev/null
xcrun simctl install "$UDID" "$APP"

diagnose() {
  local log="$1"
  echo "::group::iOS smoke diagnostics"
  echo "── app output ($log)"
  cat "$log" 2>/dev/null || echo "(no output file)"
  echo "── stdout"
  cat "${log%.log}.stdout" 2>/dev/null || echo "(none)"
  echo "── is the app running?"
  xcrun simctl spawn "$UDID" launchctl list 2>/dev/null | grep -i "$BUNDLE" || echo "(not running)"
  echo "── crash reports"
  local crashes
  crashes="$(find "$HOME/Library/Logs/DiagnosticReports" -name "${EXE}*" -newermt "$STARTED" 2>/dev/null || true)"
  if [ -n "$crashes" ]; then
    while IFS= read -r f; do
      echo "## $f"
      head -n 120 "$f"
      cp "$f" "$OUT/ios-crash-$(basename "$f")" || true
    done <<< "$crashes"
  else
    echo "(none)"
  fi
  echo "── unified log for $EXE (last 3 minutes)"
  xcrun simctl spawn "$UDID" log show --last 3m --style compact \
    --predicate "process == \"$EXE\" OR (eventMessage CONTAINS \"$BUNDLE\" AND (messageType == error OR messageType == fault))" \
    2>/dev/null | tail -n 150 | tee "$OUT/ios-unified-log.txt" || echo "(log show failed)"
  xcrun simctl io "$UDID" screenshot "$OUT/ios-screen.png" > /dev/null 2>&1 \
    && echo "── screenshot saved: ios-screen.png (artifact ios-simulator-logs)"
  echo "::endgroup::"
}

launch() {
  local run="$1" log="$OUT/ios-run-$1.log"
  : > "$log"
  xcrun simctl terminate "$UDID" "$BUNDLE" > /dev/null 2>&1 || true
  # The app logs to stderr (flushed per line); stdout goes to its own file
  # so the two streams never overwrite each other.
  xcrun simctl launch --stdout="$OUT/ios-run-$run.stdout" --stderr="$log" "$UDID" "$BUNDLE"
  local ok=0
  for _ in $(seq 1 60); do
    if grep -qE "self-check (passed|found problems)" "$log" \
      && grep -qE "settings (restored|cannot be read)" "$log"; then ok=1; break; fi
    sleep 2
  done
  echo "── run $run"
  grep -E "pd::" "$log" || true
  if [ "$ok" != 1 ]; then
    echo "::error::run $run: the self-check and settings lines did not appear within 120 s"
    diagnose "$log"
    exit 1
  fi
  xcrun simctl terminate "$UDID" "$BUNDLE" || true
}

# require RUN PATTERN: fails with diagnostics when the line is missing.
require() {
  local log="$OUT/ios-run-$1.log"
  if ! grep -q "$2" "$log"; then
    echo "::error::run $1: missing \"$2\""
    diagnose "$log"
    exit 1
  fi
}

launch 1
require 1 "Cryptography self-test: PASS"
require 1 "Encrypted storage: PASS"
require 1 "key: Apple Keychain"
require 1 "settings restored (first run: defaults)"

launch 2
require 2 "Encrypted storage: PASS"
require 2 "settings restored"

DATA="$(xcrun simctl get_app_container "$UDID" "$BUNDLE" data)/Library/Application Support/PocketDev Studio"
ls -l "$DATA" | tee "$OUT/ios-files.txt"
grep -q "pocketdev.db" "$OUT/ios-files.txt"
grep -q "pocketdev.key" "$OUT/ios-files.txt"
echo "iOS smoke test passed"
