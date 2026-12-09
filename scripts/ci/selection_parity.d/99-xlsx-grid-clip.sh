#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: xlsx grid quadrants are clipped, not scrolled, by a click on a half-visible cell (all browsers)"
( cd tests/interaction && bun ./xlsx-grid-clip.mjs ) || { echo "selection: xlsx grid clip FAIL" >&2; exit 1; }
