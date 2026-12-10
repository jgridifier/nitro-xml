#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Find and hyperlinks after an edit (#1264): a value typed and filled down is found on every copy by the header
# search box, a deleted value is not found, and a link moved by Insert Row opens from the cell it moved to.
set -euo pipefail
echo "selection: xlsx find after edit (chromium)"
( cd tests/interaction && bun ./xlsx-find-after-edit.mjs ) || {
  echo "selection: xlsx find after edit FAIL" >&2
  exit 1
}
