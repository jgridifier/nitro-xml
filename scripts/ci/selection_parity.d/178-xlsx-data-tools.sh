#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Data tab tools (#1466): Remove Duplicates counts before it removes, Text to Columns previews its split and asks before
# it replaces data, Goal Seek writes its answer only on OK, and What-If > Data Table fills its grid; one undo step each. Data > Group
# puts buttons beside the headers that hide and show the grouped rows.
set -euo pipefail
echo "selection: xlsx data tools (chromium)"
( cd tests/interaction && bun ./xlsx-data-tools.mjs ) || {
  echo "selection: xlsx data tools FAIL" >&2
  exit 1
}
