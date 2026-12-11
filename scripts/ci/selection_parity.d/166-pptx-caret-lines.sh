#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint Home/End on wrapped lines, Shift+Home/End, Shift+Enter empty line (chromium)"
( cd tests/interaction && bun ./pptx-caret-lines.mjs ) || { echo "selection: pptx caret lines FAIL" >&2; exit 1; }
