#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx Text Highlight Color, Character Spacing, Change Case and Clear All Formatting (#1285): painted and saved, on a word,
# a text selection and several shapes (one undo step); Insert > Table selects the new table and opens Table Layout (#1287).
set -euo pipefail
echo "selection: pptx text formats (chromium)"
( cd tests/interaction && bun ./pptx-text-formats.mjs ) || {
  echo "selection: pptx text formats FAIL" >&2
  exit 1
}
