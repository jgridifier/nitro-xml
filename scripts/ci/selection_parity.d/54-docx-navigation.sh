#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx Navigation pane (#607) (chromium)"
( cd tests/interaction && bun ./docx-nav.mjs ) || {
  echo "selection: docx-nav FAIL" >&2
  exit 1
}
