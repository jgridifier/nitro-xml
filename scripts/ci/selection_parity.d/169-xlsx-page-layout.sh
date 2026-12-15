#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Page Layout tab (#1262): the tab sits between Insert and Formulas; Orientation, Size, Margins, Fit to 1 page wide, Print
# Gridlines, Print Area and Print Titles reach the saved sheet in schema order next to what it already held, a reopened file shows the
# same choices, a typed Scale replaces fit to page, one Ctrl+Z takes back one choice, and a refused value reaches the host.
set -euo pipefail
echo "selection: xlsx page layout (chromium)"
( cd tests/interaction && bun ./xlsx-page-layout.mjs ) || {
  echo "selection: xlsx page layout FAIL" >&2
  exit 1
}
