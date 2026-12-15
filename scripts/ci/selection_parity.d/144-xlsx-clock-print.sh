#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx clock and print (#1258, #1259): =TODAY() shows today's date (from the browser's own Date), =TODAY()+30 and =NOW()
# show dates, a typed 2026-03-12 shows 3/12/2026; Ctrl+P after Ctrl+D, a fill-handle drag or a double-click fill opens the
# print view with the filled cells and the print CSS keeps fills; an empty sheet says so in a message box.
set -euo pipefail
echo "selection: xlsx clock and print (chromium)"
( cd tests/interaction && bun ./xlsx-clock-print.mjs ) || {
  echo "selection: xlsx clock and print FAIL" >&2
  exit 1
}
