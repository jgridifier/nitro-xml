#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint Slide Sorter on the Pages demo (chromium, webkit)"
set +e
( cd tests/interaction && SORTER_BROWSERS=chromium,webkit bun ./slide-sorter.mjs )
sorter_rc=$?
set -e
if [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -f tests/interaction/out/slide-sorter-summary.txt ]; then
  {
    echo "## Slide Sorter"
    echo '```'
    cat tests/interaction/out/slide-sorter-summary.txt
    echo '```'
  } >> "$GITHUB_STEP_SUMMARY"
fi
if [ "$sorter_rc" -ne 0 ]; then
  echo "selection: slide sorter FAIL" >&2
  exit 1
fi
