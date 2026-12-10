#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# The unsaved-changes indicator and the beforeunload guard when the first edit lands before a tracker has its baseline
# (xlsx and docx, forced by holding the baseline read), and the plain flow: edit, undo, redo, save. Chromium only.
set -euo pipefail
echo "selection: xlsx unsaved-changes race (chromium)"
( cd tests/interaction && bun ./xlsx-dirty-race.mjs ) || { echo "selection: xlsx dirty race FAIL" >&2; exit 1; }
