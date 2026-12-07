#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: typed text lands in key order in docx, pptx and xlsx (ASCII, accents, Cyrillic, CJK, IME, emoji) (chromium)"
( cd tests/interaction && bun ./typing-order.mjs ) || { echo "selection: typed text lands in key order in docx, pptx and xlsx FAIL" >&2; exit 1; }
