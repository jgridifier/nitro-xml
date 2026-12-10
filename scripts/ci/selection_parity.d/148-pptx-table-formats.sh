#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx table-cell formats (#1269): Bold, Italic, Underline and size act on the word under the caret, are held at a word edge for the next typed text, act on a selection and on all the text of a cell Tab selected; alignment acts on the caret's paragraph only; each format is one undo step; run and cell properties are in the saved file and the reopened table paints them.
set -euo pipefail
echo "selection: pptx table cell formats (caret word, held format, selection, Tab cell, alignment, undo, reopen) (chromium)"
( cd tests/interaction && bun ./pptx-table-formats.mjs ) || { echo "selection: pptx table cell formats FAIL" >&2; exit 1; }
