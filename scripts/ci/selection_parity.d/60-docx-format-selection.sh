#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx Ctrl+B formats only the selected word (#523)"
( cd tests/interaction && bun ./docx-format-selection.mjs ) || { echo "selection: docx format-selection FAIL" >&2; exit 1; }
