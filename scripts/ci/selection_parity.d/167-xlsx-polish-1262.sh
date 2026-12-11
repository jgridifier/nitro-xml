#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx everyday polish (#1262): Wrap Text and AutoFit Row Height (header double-click, Home > Format) size a wrapped cell to the
# lines it paints, a filtered sheet shows blue row numbers and a funnel on the filtered column's arrow only (cleared with the
# filter), and the status bar says Ready, Enter, Edit or Point as the cell editor does, announced politely on change only.
set -euo pipefail
echo "selection: xlsx polish 1262 ($SELECTION_BROWSERS)"
( cd tests/interaction && bun ./xlsx-polish-1262.mjs ) || {
  echo "selection: xlsx polish 1262 FAIL" >&2
  exit 1
}
