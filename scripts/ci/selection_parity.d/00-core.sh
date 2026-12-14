#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity core stage (#43): scripted selections copy the same text as the TS
# reference; caret/highlight rectangles within 1 CSS px. Run by scripts/ci/selection_parity.sh.
set -euo pipefail
echo "selection: running shell + live checks"
set +e
( cd tests/selection && bun ./run.mjs )
rc=$?
set -e
if [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -f tests/selection/out/gate-summary.txt ]; then
  {
    echo "## Selection gate (#43)"
    echo '```'
    cat tests/selection/out/gate-summary.txt
    echo '```'
  } >> "$GITHUB_STEP_SUMMARY"
fi
if [ "$rc" -ne 0 ]; then
  echo "selection: core FAIL" >&2
  exit 1
fi
