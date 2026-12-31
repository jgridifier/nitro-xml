#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx AutoCorrect as you type: capitals, curly quotes, slips and automatic bullets, typed at full speed; one Ctrl+Z takes
# back a correction and keeps the typing; AutoCorrect Options turns each one off.
set -euo pipefail
echo "selection: pptx AutoCorrect (chromium)"
( cd tests/interaction && bun ./pptx-autocorrect.mjs ) || {
  echo "selection: pptx AutoCorrect FAIL" >&2
  exit 1
}
