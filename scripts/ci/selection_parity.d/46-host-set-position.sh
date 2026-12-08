#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Host setPosition: the xlsx grid scrolls to the requested scrollTop in read-only and editable mode alike, a
# getPosition -> reload -> setPosition round trip lands on the same first visible row, and non-finite input is refused.
set -euo pipefail
echo "selection: host setPosition scroll (chromium)"
( cd tests/interaction && bun ./xlsx-set-position.mjs ) || {
  echo "selection: host setPosition scroll FAIL" >&2
  exit 1
}
