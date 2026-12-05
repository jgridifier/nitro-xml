#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx Home > Styles gallery applies a quick style by keyboard (#928)"
( cd tests/interaction && bun ./docx-styles-gallery.mjs ) || { echo "selection: docx styles gallery FAIL" >&2; exit 1; }
