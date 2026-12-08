#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint Up/Down move the caret by line with a sticky x, Esc then Down nudges (chromium)"
( cd tests/interaction && bun ./pptx-caret-updown.mjs ) || { echo "selection: pptx caret up/down FAIL" >&2; exit 1; }
