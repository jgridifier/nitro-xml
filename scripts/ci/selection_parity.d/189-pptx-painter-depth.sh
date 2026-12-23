#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx Format Painter depth (#1310): space before/after and the bullet character reach the painted shape, one undo step.
set -euo pipefail
echo "selection: pptx Format Painter depth (chromium)"
( cd tests/interaction && bun ./pptx-painter-depth.mjs ) || {
  echo "selection: pptx format painter depth FAIL" >&2
  exit 1
}
