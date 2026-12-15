#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx fill handle (#1194): dragging it continues a two-seed list (Mon, Tue -> Wed, Thu), a double-click on it fills down to the
# end of the data beside the selection, the Auto Fill Options button (Copy Cells / Fill Series / Fill Formatting Only / Fill
# Without Formatting) re-does the fill in one undo step in all and goes away on Escape or the next selection, and Home > Fill >
# Series... fills a linear series to its stop value in one undo step.
set -euo pipefail
echo "selection: xlsx fill series (chromium)"
( cd tests/interaction && bun ./xlsx-fill-series.mjs ) || {
  echo "selection: xlsx fill series FAIL" >&2
  exit 1
}
