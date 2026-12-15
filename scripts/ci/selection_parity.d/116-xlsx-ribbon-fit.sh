#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Excel ribbon fit (#1189): at 1440 and 1366 wide the Home ribbon has no sideways scroll and every group is on
# screen, a folded group's popup opens and runs its commands, and every tab is the same height.
set -euo pipefail
echo "selection: xlsx ribbon fit (chromium)"
( cd tests/interaction && bun ./xlsx-ribbon-fit.mjs ) || {
  echo "selection: xlsx ribbon fit FAIL" >&2
  exit 1
}
