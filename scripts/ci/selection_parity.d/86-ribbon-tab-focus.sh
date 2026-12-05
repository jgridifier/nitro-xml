#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Office ribbon keyboard focus (#933): Tab from a ribbon tab lands on the first panel control,
# Shift+Tab returns to the tab, Collapse stays reachable, arrows and Enter/Space on tabs work
# (Word, Excel and PowerPoint demos).
set -euo pipefail
echo "selection: Office ribbon tab keyboard focus on the docx/xlsx/pptx demos (chromium)"
( cd tests/interaction && bun ./ribbon-tab-focus.mjs ) || {
  echo "selection: ribbon tab focus FAIL" >&2
  exit 1
}
