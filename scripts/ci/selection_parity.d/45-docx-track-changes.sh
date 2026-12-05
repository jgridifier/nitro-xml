#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx Review tab phase 1 (revision list, next/prev select, accept/reject, host API, view mode)"
( cd tests/interaction && bun ./docx-track-changes.mjs ) || {
  echo "selection: docx track changes FAIL" >&2
  exit 1
}
