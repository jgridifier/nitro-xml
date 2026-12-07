#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Repair on open: a damaged workbook opens with Office's "this file was repaired" notice (details, dismiss),
# fires nitro-repaired once, counts as changed, and saves a package that reopens clean (#557).
set -euo pipefail
echo "selection: repair on open (chromium)"
( cd tests/interaction && bun ./repair-on-open.mjs ) || {
  echo "selection: repair on open FAIL" >&2
  exit 1
}
