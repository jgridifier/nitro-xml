#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Name Box and Go To (#1060): the ▾ list of visible defined names, type-to-go (a name, a range, Sheet!ref), a refused
# entry leaving the selection alone, a new name defined over a selection as one undo step and saved, F5 / Ctrl+G Go To,
# and el.names / el.goTo / nitro-goto.
set -euo pipefail
echo "selection: xlsx Name Box (chromium)"
( cd tests/interaction && bun ./xlsx-name-box.mjs ) || {
  echo "selection: xlsx name box FAIL" >&2
  exit 1
}
