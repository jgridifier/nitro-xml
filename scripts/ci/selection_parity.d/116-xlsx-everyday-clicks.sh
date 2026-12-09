#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx everyday mouse use (#1187, #1188, #1192): real clicks, header selections and drags after a row or column is
# hidden land on what is drawn; a filter arrow opens on a real click; a typed formula carries no stale mark.
set -euo pipefail
echo "selection: xlsx everyday clicks (chromium)"
( cd tests/interaction && bun ./xlsx-everyday-clicks.mjs ) || {
  echo "selection: xlsx everyday clicks FAIL" >&2
  exit 1
}
