#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint speaker-notes pane on the pptx-full demo (chromium)"
set +e
( cd tests/interaction && bun ./pptx-notes.mjs )
notes_rc=$?
set -e
if [ "$notes_rc" -ne 0 ]; then
  echo "selection: pptx notes pane FAIL" >&2
  exit 1
fi
