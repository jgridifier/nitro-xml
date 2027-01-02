#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# docx AutoCorrect as you type: capitals, curly quotes, slips, lists, links and lines, typed at full speed; one Ctrl+Z takes
# back a correction and keeps the typing; AutoCorrect Options turns each one off.
set -euo pipefail
echo "selection: docx AutoCorrect (chromium)"
( cd tests/interaction && bun ./docx-autocorrect.mjs ) || {
  echo "selection: docx AutoCorrect FAIL" >&2
  exit 1
}
