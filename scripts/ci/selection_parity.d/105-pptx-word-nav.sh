#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint Ctrl+Arrow moves the caret by word and paragraph, Ctrl+Backspace deletes a word (chromium)"
( cd tests/interaction && bun ./pptx-word-nav.mjs ) || { echo "selection: pptx word-nav FAIL" >&2; exit 1; }
