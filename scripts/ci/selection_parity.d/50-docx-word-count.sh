#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx word count (#546, chromium)"
set +e
( cd tests/interaction && bun ./docx-word-count.mjs )
wc_rc=$?
set -e
if [ "$wc_rc" -ne 0 ]; then
  echo "selection: docx word count FAIL" >&2
  exit 1
fi
