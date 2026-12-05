#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint small deck opens with no page errors (#890) (chromium)"
( cd tests/interaction && bun ./pptx-thumb-open.mjs ) || { echo "selection: PowerPoint small deck opens with no page errors (#890) FAIL" >&2; exit 1; }
