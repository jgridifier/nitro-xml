#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx Find & Replace (#542): Ctrl+F / Ctrl+H open the dialog; Find Next goes to the slide and selects the matching text,
# whole words and Match case narrow the matches, Replace changes one match, Replace All is one undo step with a count,
# and the replaced text keeps the formatting of the first run it replaced.
set -euo pipefail
echo "selection: pptx find and replace (chromium)"
( cd tests/interaction && bun ./pptx-find-replace.mjs ) || {
  echo "selection: pptx find and replace FAIL" >&2
  exit 1
}
