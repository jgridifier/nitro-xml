#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: xlsx grid visuals + theme tokens (DPR 1 and 2)"
set +e
bun scripts/e2e/ui/xlsx-grid.spec.mjs
xlsx_grid_rc=$?
set -e
if [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -f scripts/e2e/ui/out/summary.txt ]; then
  {
    echo "## Xlsx grid visuals"
    echo '```'
    cat scripts/e2e/ui/out/summary.txt
    echo '```'
  } >> "$GITHUB_STEP_SUMMARY"
fi
if [ "$xlsx_grid_rc" -ne 0 ]; then
  echo "selection: xlsx grid visuals FAIL" >&2
  exit 1
fi
