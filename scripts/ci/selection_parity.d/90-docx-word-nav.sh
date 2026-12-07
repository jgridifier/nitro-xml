#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx Ctrl+Arrow moves the caret by word and paragraph (#557)"
( cd tests/interaction && bun ./docx-word-nav.mjs ) || { echo "selection: docx word-nav FAIL" >&2; exit 1; }
