#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Protected sheets (#1466): Review > Protect Sheet and Unprotect Sheet, the password, what is refused and what is allowed.
set -euo pipefail
echo "selection: xlsx protect sheet (chromium)"
( cd tests/interaction && bun ./xlsx-protect-sheet.mjs ) || {
  echo "selection: xlsx protect sheet FAIL" >&2
  exit 1
}
