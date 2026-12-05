#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Office ribbon collapse: Ctrl+F1 and tab double-click toggle the body, a collapsed tab click opens an
# overlay that does not move the document, Escape closes it, the state survives reload, and Ctrl+F1 in an
# editable docx inserts no text (Word, Excel and PowerPoint demos).
set -euo pipefail
echo "selection: Office ribbon collapse on the docx/xlsx/pptx demos (chromium)"
( cd tests/interaction && bun ./ribbon-collapse.mjs ) || {
  echo "selection: ribbon collapse FAIL" >&2
  exit 1
}
