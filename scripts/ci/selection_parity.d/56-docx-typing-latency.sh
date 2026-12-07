#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx typing key-to-paint latency in a long book (chromium)"
# Ten local runs of this exact command measured p50 50-61 ms and p95 207-377 ms (after the first key; the p95 of
# 38 samples is its second-worst key). The bounds sit about 4x above the worst of those, since CI runners are slower and
# noisy, and still fail by a wide margin on the whole-document path (p50 about 7.6 s). The printed numbers are the ones to read.
( cd tests/interaction && bun ./docx-typing-latency.mjs --book smoke --caret-page 20 --rounds 2 --max-p50 250 --max-p95 1500 ) || {
  echo "selection: docx typing latency FAIL" >&2
  exit 1
}
