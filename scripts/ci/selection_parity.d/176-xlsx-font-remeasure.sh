#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx font re-measure (#1304): a web face registered as "Calibri" that loads after the workbook opens is measured again and the
# engine's AutoFit counts the lines it paints; an unchanged table is not sent again and a burst of loadingdone events is one pass.
set -euo pipefail
echo "selection: xlsx font remeasure ($SELECTION_BROWSERS)"
( cd tests/interaction && bun ./xlsx-font-remeasure.mjs ) || {
  echo "selection: xlsx font remeasure FAIL" >&2
  exit 1
}
