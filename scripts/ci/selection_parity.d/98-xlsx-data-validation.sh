#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Data Validation dialog: set a list / number rule, Cancel discards, live dropdown and Stop alert, refusals keep the
# dialog open, Clear All, save and reopen.
set -euo pipefail
echo "selection: xlsx data validation (chromium)"
( cd tests/interaction && bun ./xlsx-data-validation.mjs ) || {
  echo "selection: xlsx data validation FAIL" >&2
  exit 1
}
