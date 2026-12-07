#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx page stack survives typing (chromium)"
( cd tests/interaction && bun ./docx-page-stack-edit.mjs ) || {
  echo "selection: docx page stack edit FAIL" >&2
  exit 1
}
