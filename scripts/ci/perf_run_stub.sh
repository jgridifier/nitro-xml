#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Test stand-in for `node perf/run.mjs`: writes synthetic iteration rows instantly.
# Usage: same flags as the pass() wrapper: --fixtures --cpu-throttle --mode --iterations --out
set -euo pipefail
fixtures=""; throttle=1; mode=cold; iterations=1; out=""
while [ $# -gt 0 ]; do
  case "$1" in
    --fixtures) fixtures=$2; shift 2 ;;
    --cpu-throttle) throttle=$2; shift 2 ;;
    --mode) mode=$2; shift 2 ;;
    --iterations) iterations=$2; shift 2 ;;
    --out) out=$2; shift 2 ;;
    *) shift ;;
  esac
done
[ -n "$out" ] && [ -n "$fixtures" ]
jsonl="${out%.json}.jsonl"
: >"$jsonl"
host='{"kind":"ci","id":"test-host-incremental","os":"test","arch":"x64","cpu_model":"TestCPU","cores":4,"memory_gb":8,"chrome_version":"test-chrome-incremental","node":"v20","concurrent_runs":1}'
IFS=',' read -r -a fxs <<< "$fixtures"
{
  echo '{'
  echo '  "results": [],'
  echo '  "failures": []'
  echo '}'
} >"$out"
for fx in "${fxs[@]}"; do
  fmt=${fx%%-*}; tier=${fx##*-}
  for engine in ts wasm; do
    for i in $(seq 0 $((iterations - 1))); do
      # Distinct 1× S/M values so a later L (if it ran) could not be confused with them.
      case "$fx-$engine-$throttle" in
        *-ts-1) med=100 ;;
        *-wasm-1) med=80 ;;
        *-ts-4) med=400 ;;
        *-wasm-4) med=320 ;;
        *) med=100 ;;
      esac
      printf '%s\n' "{\"fixture\":\"$fx\",\"format\":\"$fmt\",\"tier\":\"$tier\",\"engine\":\"$engine\",\"mode\":\"$mode\",\"cpuThrottle\":$throttle,\"iteration\":$i,\"chrome\":\"test-chrome-incremental\",\"host\":$host,\"metrics\":{\"first_paint_ms\":$med,\"JSHeapUsedSize\":10000000}}" >>"$jsonl"
    done
  done
done
echo "perf_run_stub: wrote $jsonl (${fixtures}, ${mode}, ${throttle}x, n=${iterations})"
