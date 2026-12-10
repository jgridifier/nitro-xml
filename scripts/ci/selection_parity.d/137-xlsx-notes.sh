#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx notes (#1197, #1203): the red mark and hover box on an Excel-written note, Shift+F2 insert and edit, Review > Delete
# Note, one undo step per action, save and reopen, the screen-reader announcement, and cut and copy carrying the note.
set -euo pipefail
echo "selection: xlsx notes (chromium)"
( cd tests/interaction && bun ./xlsx-notes.mjs ) || {
  echo "selection: xlsx notes FAIL" >&2
  exit 1
}
