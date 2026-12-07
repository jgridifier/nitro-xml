#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx two-paragraph paste undoes as one step (#714) (chromium)"
( cd tests/interaction && bun ./docx-paste-undo.mjs ) || {
  echo "selection: docx-paste-undo FAIL" >&2
  exit 1
}
