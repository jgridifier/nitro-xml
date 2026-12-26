#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# PowerPoint text that fits its box: "Shrink text on overflow" shrinks and grows the text while it is typed, saves the scale
# and undoes with the text, and Calibri text is as wide as Calibri on a machine without it.
set -euo pipefail
echo "selection: pptx text fit (chromium)"
( cd tests/interaction && bun ./pptx-text-fit.mjs ) || {
  echo "selection: pptx text fit FAIL" >&2
  exit 1
}
