#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx paste of external plain text with the slide focused: one selected text box, one undo step, unique saved ids.
set -euo pipefail
echo "selection: pptx external text paste (chromium)"
( cd tests/interaction && bun ./pptx-paste-text.mjs ) || {
  echo "selection: pptx external text paste FAIL" >&2
  exit 1
}
