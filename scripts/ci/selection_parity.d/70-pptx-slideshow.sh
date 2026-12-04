#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# PowerPoint Slide Show (#921): F5 / Shift+F5, keyboard navigation, Esc returns to the shown slide,
# Fullscreen-refused overlay fallback, no selection chrome over the presented slide.
set -euo pipefail
echo "selection: PowerPoint Slide Show on the pptx-full demo (chromium)"
( cd tests/interaction && bun ./pptx-slideshow.mjs ) || {
  echo "selection: pptx slide show FAIL" >&2
  exit 1
}
