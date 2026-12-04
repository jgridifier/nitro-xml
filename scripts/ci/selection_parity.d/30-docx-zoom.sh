#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx zoom on the Pages demos (chromium, webkit)"
set +e
( cd tests/interaction && DOCX_ZOOM_BROWSERS=chromium,webkit bun ./docx-zoom.mjs )
zoom_rc=$?
set -e
if [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -f tests/interaction/out/docx-zoom-summary.txt ]; then
  {
    echo "## Docx zoom (Pages demos)"
    echo '```'
    cat tests/interaction/out/docx-zoom-summary.txt
    echo '```'
  } >> "$GITHUB_STEP_SUMMARY"
fi
if [ "$zoom_rc" -ne 0 ]; then
  echo "selection: docx zoom FAIL" >&2
  exit 1
fi
