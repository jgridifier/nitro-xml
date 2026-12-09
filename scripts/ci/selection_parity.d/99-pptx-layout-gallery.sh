#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: pptx New Slide and Layout galleries (real layouts, rendered thumbnails, Title Only slide, apply keeps the title, bad value refused, keyboard) (chromium)"
( cd tests/interaction && bun ./pptx-layout-gallery.mjs ) || { echo "selection: pptx layout gallery FAIL" >&2; exit 1; }
