#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Go To Special (#1126): Go To's Special… and Home > Find & Select open the dialog; Blanks, Constants (by value type),
# Formulas, Current region, Last cell, Visible cells only, Notes, Conditional formats and Data validation (All / Same), Row and
# Column differences, Precedents and Dependents (Direct only / All levels) and Current array select a multi-range selection with
# the first match active (#1060); Find & Select's Notes, Conditional Formatting and Data Validation entries go through the same path;
# no match says "No cells were found." and keeps the selection; Esc returns focus to the grid; el.goToSpecial refuses bad arguments.
set -euo pipefail
echo "selection: xlsx Go To Special (chromium)"
( cd tests/interaction && bun ./xlsx-go-to-special.mjs ) || {
  echo "selection: xlsx go to special FAIL" >&2
  exit 1
}
