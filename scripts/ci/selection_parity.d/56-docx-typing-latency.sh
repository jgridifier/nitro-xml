#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx typing key-to-paint latency in a long book (chromium)"
# The bound is loose (CI runners are slow and noisy); the printed p50/p95 are the numbers to read.
( cd tests/interaction && bun ./docx-typing-latency.mjs --book smoke --caret-page 20 --rounds 2 --max-p95 400 ) || {
  echo "selection: docx typing latency FAIL" >&2
  exit 1
}
