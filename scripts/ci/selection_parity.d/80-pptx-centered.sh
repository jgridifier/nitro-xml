#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: pptx slide centred on the desk (16:9 + 4:3, rail on/off, zoom 200%)"
( cd tests/interaction && bun ./pptx-centered.mjs )
echo "selection: pptx true zoom %, Fit, pointer and centre anchoring, notes splitter, canvas focus frame"
( cd tests/interaction && bun ./pptx-zoom.mjs )
