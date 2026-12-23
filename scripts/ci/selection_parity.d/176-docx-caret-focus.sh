#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx caret only while the document has focus (#1071) (chromium)"
( cd tests/interaction && bun ./docx-caret-focus.mjs ) || {
  echo "selection: docx-caret-focus FAIL" >&2
  exit 1
}
