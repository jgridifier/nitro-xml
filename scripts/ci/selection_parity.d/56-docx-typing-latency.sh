#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx typing key-to-paint latency in a long book (chromium)"
# Ten local runs of this exact command measured, after the first key, p50 50-61 ms and p95 207-377 ms (the p95 of 38
# samples is its second-worst key), and a first key (the one-time switch to the edited view) of 226-413 ms. The bounds
# are 4x the worst p50, 2.6x the worst p95 and 3.6x the worst first key, since CI runners are slower and noisy, and
# they still fail by a wide margin on the whole-document path (p50 about 7.6 s, first key about 3.9 s).
( cd tests/interaction && bun ./docx-typing-latency.mjs --book smoke --caret-page 20 --rounds 2 --max-first 1500 --max-p50 250 --max-p95 1000 ) || {
  echo "selection: docx typing latency FAIL" >&2
  exit 1
}
