#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx colour follow-ups (#1193): Borders > Line Color (the shared palette, applied to borders drawn after it, theme saved
# as theme + tint) and Line Style, the Recent Colors row shared by the pickers, a refused More Colors hex for Line Color,
# and the Format Cells dialog's Font and Fill colours saved as theme + tint.
set -euo pipefail
echo "selection: xlsx colour follow-ups (Line Color, Line Style, Recent Colors, Format Cells theme colours) (chromium)"
( cd tests/interaction && bun ./xlsx-color-followups.mjs ) || { echo "selection: xlsx color follow-ups FAIL" >&2; exit 1; }
