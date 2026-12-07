#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# PowerPoint Slide Show playback (#557): p:transition on two stacked WAAPI layers, p:timing build steps
# (click order, Left undoes a build), advance-after, prefers-reduced-motion, debug note for unsupported
# transitions, B / W blank screen, unedited save keeps p:transition / p:timing, Presenter View (popup with
# notes, next slide, two-way sync; in-page fallback when the popup is blocked and on Alt+F5).
set -euo pipefail
echo "selection: PowerPoint Slide Show transitions and builds on the pptx-full demo (chromium)"
( cd tests/interaction && bun ./pptx-slideshow-anim.mjs ) || {
  echo "selection: pptx slide show animation FAIL" >&2
  exit 1
}
