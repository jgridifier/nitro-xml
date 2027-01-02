#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Word's right-click menu (text, selection, table, keyboard), the movable title bar of the dialogs, and the tab strip in a narrow window.
set -euo pipefail
echo "selection: Word context menu, dialog title bar, narrow tabs (chromium)"
( cd tests/interaction && bun ./docx-context-menu.mjs ) || {
  echo "selection: docx context menu FAIL" >&2
  exit 1
}
