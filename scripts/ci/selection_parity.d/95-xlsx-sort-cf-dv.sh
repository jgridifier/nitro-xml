#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx sort / filter / chart entry points (#606): the cell right-click menu's Sort, Filter and Insert Chart submenus run
# their commands (one undo step each, greyed rows say why) and the Custom Sort dialog sorts by several levels.
set -euo pipefail
echo "selection: xlsx sort / filter / chart menu and Custom Sort (chromium)"
( cd tests/interaction && bun ./xlsx-sort-cf-dv.mjs ) || {
  echo "selection: xlsx sort / filter / chart menu FAIL" >&2
  exit 1
}
