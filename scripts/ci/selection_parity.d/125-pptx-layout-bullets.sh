#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx Change Layout remaps the body into the new layout's placeholder, and the Bullets / Numbering toggle shows one marker (#1213).
set -euo pipefail
echo "selection: pptx Change Layout and Bullets/Numbering toggle (chromium)"
( cd tests/interaction && bun ./pptx-layout-bullets.mjs ) || {
  echo "selection: pptx layout + bullets FAIL" >&2
  exit 1
}
