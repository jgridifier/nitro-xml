#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx tables (#1145): the Format as Table gallery is a grid of 60 style thumbnails drawn from the real style definitions (Light, Medium, Dark;
# hover names the style; a pick inside a table restyles it), and a table's header buttons open Excel's filter menu (Sort A to Z, Sort Z to A,
# value checklist, Clear Filter), each one undo step, saved in the table part and reopened with the hidden rows.
set -euo pipefail
echo "selection: xlsx table menus (chromium)"
( cd tests/interaction && bun ./xlsx-table-menus.mjs ) || {
  echo "selection: xlsx table menus FAIL" >&2
  exit 1
}
