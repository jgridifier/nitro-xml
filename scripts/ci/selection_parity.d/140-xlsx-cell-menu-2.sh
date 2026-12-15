#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx cell menu (#1248): Pick From Drop-down List, Define Name…, and the link rows with Remove Link.
set -euo pipefail
echo "selection: xlsx cell menu rows (${SELECTION_BROWSERS:-chromium})"
( cd tests/interaction && bun ./xlsx-cell-menu-2.mjs ) || {
  echo "selection: xlsx cell menu rows FAIL" >&2
  exit 1
}
