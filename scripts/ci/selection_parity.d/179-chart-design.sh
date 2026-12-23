#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Chart Design (#1449, #1466): the tab follows the selected chart in Excel and PowerPoint; its menus tick what the chart
# has and change type, legend, labels, gridlines, titles and Excel's data range, one undo step each.
set -euo pipefail
echo "selection: Chart Design in Excel and PowerPoint: type, legend, labels, gridlines, titles (Chromium)"
( cd tests/interaction && bun ./chart-design.mjs ) || {
  echo "selection: chart design FAIL" >&2
  exit 1
}
