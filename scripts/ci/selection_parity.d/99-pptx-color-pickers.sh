#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: pptx Home colour pickers (theme tint, standard colour, No Outline, weight, dash, last-used, More Colors refusal, keyboard) (chromium)"
( cd tests/interaction && bun ./pptx-color-pickers.mjs ) || { echo "selection: pptx color pickers FAIL" >&2; exit 1; }
