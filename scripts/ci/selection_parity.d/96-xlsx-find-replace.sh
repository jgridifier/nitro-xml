#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Find & Replace (#542): Ctrl+F / Ctrl+H open the dialog; Find Next, Find All, Within / Search / Look in, Match case,
# Match entire cell contents; Replace edits cell input (formula text when looking in formulas) and Replace All is one
# undo step with a count; the scan of the 100k-cell sheet stays in the engine and stays quick.
set -euo pipefail
echo "selection: xlsx find and replace (chromium)"
( cd tests/interaction && bun ./xlsx-find-replace.mjs ) || {
  echo "selection: xlsx find and replace FAIL" >&2
  exit 1
}
