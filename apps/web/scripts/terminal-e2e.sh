#!/usr/bin/env bash
# Stage 1.4 end to end: the web app (cargo xtask web) in headless Chromium,
# its workspace terminal connected through the S1.3 gateway to a real bash.
# Writes stage1.4-web-terminal.png and the browser log to OUT.
#
# Usage: apps/web/scripts/terminal-e2e.sh [OUT]   (needs the wasm-bindgen CLI
# matching the workspace pin, python3, node with playwright)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
OUT="$(mkdir -p "${1:-$ROOT/target/web-terminal-e2e}" && cd "${1:-$ROOT/target/web-terminal-e2e}" && pwd)"
cd "$ROOT"
cargo xtask web
cargo build -q -p pd-spike-gateway
./target/debug/pd-spike-gateway --bind 127.0.0.1:7681 \
  --allow-origin http://127.0.0.1:8080 --shell /bin/bash > "$OUT/gateway.out" 2> "$OUT/gateway.err" &
GW=$!
(cd target/web-dist && exec python3 -m http.server 8080 --bind 127.0.0.1) > "$OUT/http.log" 2>&1 &
HTTP=$!
trap 'kill $GW $HTTP 2>/dev/null || true' EXIT
for _ in $(seq 50); do grep -q 'token (shown once)' "$OUT/gateway.out" 2>/dev/null && break; sleep 0.2; done
TOKEN="$(sed -n 's/.*token (shown once): //p' "$OUT/gateway.out")"
NODE_PATH="$(npm root -g)" node apps/web/scripts/terminal-e2e.js "$TOKEN" "$OUT"
echo "── gateway log"
cat "$OUT/gateway.err"
