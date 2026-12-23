#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Excel comments by hand (#1466): New Comment, reply, edit, resolve, delete, undo, cut and paste, save and reopen.
set -euo pipefail
echo "selection: xlsx comments (chromium)"
( cd tests/interaction && bun ./xlsx-comments.mjs ) || {
  echo "selection: xlsx comments FAIL" >&2
  exit 1
}
