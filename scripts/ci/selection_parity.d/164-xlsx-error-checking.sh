#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx error checking (#1262): a flagged active cell gets a "!" smart tag whose menu names the error, offers the fix, Ignore Error
# and Edit in Formula Bar and opens by mouse and by Alt+Shift+F10; Convert to Number turns every flagged text number of the
# selection into a number as one undo step; Copy Formula from Above fixes an inconsistent formula; Ignore Error is saved beside
# the file's own <ignoredErrors> and honoured on reopen; right-aligned overflow stops at a non-empty neighbour.
set -euo pipefail
echo "selection: xlsx error checking (chromium)"
( cd tests/interaction && bun ./xlsx-error-checking.mjs ) || {
  echo "selection: xlsx error checking FAIL" >&2
  exit 1
}
