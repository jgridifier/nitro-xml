#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: PowerPoint fast typing keeps every character and the slide intact (#638) (chromium)"
( cd tests/interaction && bun ./pptx-fast-typing.mjs ) || { echo "selection: PowerPoint fast typing keeps every character and the slide intact (#638) FAIL" >&2; exit 1; }
