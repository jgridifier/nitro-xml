#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx direct manipulation (#557, lane 1): live move / resize / rotate preview with no jump on release, Escape cancels,
# marquee selection with no text selection, handles of an overhanging shape stay hittable, cursors (chromium).
set -euo pipefail
echo "selection: pptx live drag, marquee, overhang handles, cursors (chromium)"
( cd tests/interaction && bun ./pptx-live-drag.mjs ) || {
  echo "selection: pptx live drag FAIL" >&2
  exit 1
}
