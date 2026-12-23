#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx Home/End on a wrapped paragraph (#1044) (chromium)"
( cd tests/interaction && bun ./docx-home-end.mjs ) || {
  echo "selection: docx-home-end FAIL" >&2
  exit 1
}
