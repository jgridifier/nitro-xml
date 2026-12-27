#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# mode="full" on a bare host page (#603): the Office ribbon inside the element's box, editing and Save, two elements,
# toolbar="plain", live mode changes, and one frame when the host mounts its own. Chromium.
set -euo pipefail
echo "selection: full editor on a host page (chromium)"
( cd tests/interaction && SELECTION_BROWSERS=chromium bun ./full-editor.mjs ) || {
  echo "selection: full editor on a host page FAIL" >&2
  exit 1
}
