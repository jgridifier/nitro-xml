#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx PivotTables, read-only: pivot style painted (header fill, bold grand totals), field buttons and
# expand/collapse boxes drawn, status-bar hint, typing refused with Excel's message, save/reopen keeps the
# pivot parts byte for byte.
set -euo pipefail
echo "selection: xlsx pivot tables (chromium)"
( cd tests/interaction && bun ./xlsx-pivot.mjs ) || {
  echo "selection: xlsx pivot tables FAIL" >&2
  exit 1
}
