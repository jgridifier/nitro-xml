#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx header resize (#629): drag a column/row border (guide + size tip, one undo step), double-click AutoFit,
# drag to 0 hides, multi-select resizes all selected columns, read-only viewer offers no resizing.
set -euo pipefail
echo "selection: xlsx header resize + AutoFit (chromium)"
( cd tests/interaction && bun ./xlsx-header-resize.mjs ) || {
  echo "selection: xlsx header resize FAIL" >&2
  exit 1
}
