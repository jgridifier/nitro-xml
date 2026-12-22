#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Scrollbars (#1261): thumb, arrows and track with the mouse, the row tip, Ctrl+wheel zoom, and turning the bars off.
set -euo pipefail
echo "selection: xlsx scrollbars (chromium)"
( cd tests/interaction && bun ./xlsx-scrollbars.mjs ) || {
  echo "selection: xlsx scrollbars FAIL" >&2
  exit 1
}
