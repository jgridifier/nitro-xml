#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint Insert > Text Box and Shape gallery on the pptx-full demo (chromium, #602)"
( cd tests/interaction && bun ./pptx-insert.mjs ) || { echo "selection: pptx insert FAIL" >&2; exit 1; }
