#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# PowerPoint text editing (#1210, #1223, #1213 item 3): a format keeps the text selected and acts on it only, Increase
# Font Size steps the selected runs, Center and list level hit the caret's paragraph, Enter keeps the list level, and
# keys with nothing selected change nothing.
set -euo pipefail
echo "selection: PowerPoint text editing (chromium)"
( cd tests/interaction && bun ./pptx-text-edit.mjs ) || {
  echo "selection: PowerPoint text editing FAIL" >&2
  exit 1
}
