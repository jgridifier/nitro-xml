#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint click selects one shape, Ctrl+A / Ctrl+G / Ctrl+Shift+G on the pptx-full demo (chromium, #713)"
( cd tests/interaction && bun ./pptx-shortcuts-select-group.mjs ) || { echo "selection: pptx select/group FAIL" >&2; exit 1; }
