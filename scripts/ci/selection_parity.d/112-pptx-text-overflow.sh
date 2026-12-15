#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint text body stays inside its shape (chromium)"
set +e
( cd tests/interaction && bun ./pptx-text-overflow.mjs )
rc=$?
set -e
if [ "$rc" -ne 0 ]; then
  echo "selection: pptx text overflow FAIL" >&2
  exit 1
fi
