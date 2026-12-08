#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Unsaved-changes state per format: typing marks dirty, undo back to the saved state reads clean, redo dirty, Save clean,
# zoom and selection stay clean, an xlsx header drag is an edit, and typing 20 keys posts no `save` to the worker. Chromium.
set -euo pipefail
echo "selection: unsaved-changes state (chromium)"
node --test packages/nitro-xml/loader/test/dirty-track.test.mjs || {
  echo "selection: dirty-track unit tests FAIL" >&2
  exit 1
}
( cd tests/interaction && bun ./dirty-state.mjs ) || {
  echo "selection: dirty-state FAIL" >&2
  exit 1
}
