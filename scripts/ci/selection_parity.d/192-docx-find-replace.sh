#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# docx Find & Replace (#1457): Ctrl+H and Home > Replace open the dialog, Find Next selects the match in lists and cells,
# Replace All is one undo step; Esc and Ctrl+S work from the search boxes (#1046).
set -euo pipefail
echo "selection: docx find and replace (chromium)"
( cd tests/interaction && bun ./docx-find-replace.mjs ) || {
  echo "selection: docx find and replace FAIL" >&2
  exit 1
}
