#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx comments (pane cards, Ctrl+Alt+M, reply, resolve, undo, delete, read-only)"
( cd tests/interaction && bun ./docx-comments.mjs ) || {
  echo "selection: docx comments FAIL" >&2
  exit 1
}
