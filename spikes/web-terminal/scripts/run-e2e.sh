#!/usr/bin/env bash
# Spike S1.3: builds the wasm client and the gateway, starts both (gateway on
# 127.0.0.1:7681, page on 127.0.0.1:8080), drives a real shell from headless
# Chromium (Playwright), and writes s1.3-web-terminal.png to OUT.
#
# Usage: spikes/web-terminal/scripts/run-e2e.sh [OUT]   (needs
# wasm-bindgen matching the workspace pin, python3, node with playwright)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
OUT="$(mkdir -p "${1:-$ROOT/target/spike-web-e2e}" && cd "${1:-$ROOT/target/spike-web-e2e}" && pwd)"
DIST="$ROOT/target/spike-web-dist"
cd "$ROOT"
cargo build -q -p pd-spike-web-terminal --target wasm32-unknown-unknown --profile web-release
rm -rf "$DIST"
wasm-bindgen --target web --no-typescript --out-dir "$DIST" \
  target/wasm32-unknown-unknown/web-release/pd_spike_web_terminal.wasm
cp spikes/web-terminal/static/index.html "$DIST/"
cargo build -q --release -p pd-spike-gateway

./target/release/pd-spike-gateway --bind 127.0.0.1:7681 \
  --allow-origin http://127.0.0.1:8080 --shell /bin/bash > "$OUT/gateway.out" 2> "$OUT/gateway.err" &
GW=$!
(cd "$DIST" && exec python3 -m http.server 8080 --bind 127.0.0.1) > "$OUT/http.log" 2>&1 &
HTTP=$!
trap 'kill $GW $HTTP 2>/dev/null || true' EXIT
sleep 2
TOKEN="$(sed -n 's/.*token (shown once): //p' "$OUT/gateway.out")"
NODE_PATH="$(npm root -g)" node spikes/web-terminal/scripts/e2e.js "$TOKEN" "$OUT"
echo "── gateway log"
cat "$OUT/gateway.err"
