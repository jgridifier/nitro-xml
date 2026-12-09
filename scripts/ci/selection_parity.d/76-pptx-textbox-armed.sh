#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint Insert > Text Box armed: keys never reach existing shapes; Esc cancels, Enter/Space place (chromium)"
( cd tests/interaction && bun ./pptx-textbox-armed.mjs ) || { echo "selection: pptx text box armed FAIL" >&2; exit 1; }
