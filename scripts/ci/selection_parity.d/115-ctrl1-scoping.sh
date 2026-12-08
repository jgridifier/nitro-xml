#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Ctrl+1 scoping (#538, #1059): in Word it sets single line spacing, in PowerPoint it does nothing, and neither opens Excel's Format Cells.
set -euo pipefail
echo "selection: Ctrl+1 scoping docx + pptx (chromium)"
( cd tests/interaction && bun ./ctrl1-scoping.mjs ) || {
  echo "selection: Ctrl+1 scoping FAIL" >&2
  exit 1
}
