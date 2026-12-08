#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Plain-text paste into PowerPoint text and into an Excel cell in edit mode is ONE engine operation, not one editor key
# per character: 5,000 characters inside a time budget under CPU throttle, the exact text and paragraphs in the saved
# package, one undo step (byte-identical slide part), type-paste-type in order, selection replaced, and an Excel
# in-cell paste that keeps its line breaks.
set -euo pipefail
echo "selection: pptx/xlsx paste is one command (chromium)"
( cd tests/interaction && bun ./pptx-paste.mjs ) || {
  echo "selection: pptx/xlsx paste FAIL" >&2
  exit 1
}
