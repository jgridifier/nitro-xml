#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: pptx keyboard after picking or inserting an object (F2, Enter, chart, dialog, table) (chromium)"
( cd tests/interaction && bun ./pptx-object-focus.mjs ) || { echo "selection: pptx object focus FAIL" >&2; exit 1; }
