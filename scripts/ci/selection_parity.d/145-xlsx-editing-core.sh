#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Editing cells feels like Excel (#1260): the formula bar follows Ctrl+arrows/Home/End, the editor grows, Ctrl+Enter fills
# the selection in one undo step, Enter/Tab walk inside a selection, the Name Box shows the active cell.
set -euo pipefail
echo "== xlsx editing core =="
( cd tests/interaction && bun ./xlsx-editing-core.mjs ) || { echo "xlsx editing core FAIL" >&2; exit 1; }
