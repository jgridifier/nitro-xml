#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint caret keys (Home/End/Ctrl+Home/End, Left/Right collapse, fast typing) on the pptx-full demo (chromium)"
( cd tests/interaction && bun ./pptx-caret-keys.mjs ) || { echo "selection: pptx caret keys FAIL" >&2; exit 1; }
