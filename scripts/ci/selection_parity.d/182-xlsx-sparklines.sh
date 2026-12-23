#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Sparklines (#1466): Insert > Sparklines, the Sparkline tab, and that they are drawn in their cells and follow the data.
set -euo pipefail
echo "selection: xlsx sparklines (chromium)"
( cd tests/interaction && bun ./xlsx-sparklines.mjs ) || {
  echo "selection: xlsx sparklines FAIL" >&2
  exit 1
}
