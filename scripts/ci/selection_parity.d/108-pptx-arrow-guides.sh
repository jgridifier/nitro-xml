#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx arrow keys and smart guides (#871): arrows move the caret in text edit, Esc then nudges one step per press, and a drag
# shows a dashed guide and snaps its top edge to a neighbour.
set -euo pipefail
echo "selection: pptx arrow keys and drag guides (chromium)"
( cd tests/interaction && bun ./pptx-arrow-guides.mjs ) || { echo "selection: pptx arrow keys and guides FAIL" >&2; exit 1; }
