#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx row heights as Excel keeps them: an automatic row grows to fit wrapped text typed into it and a larger font, a row sized
# by hand is left alone, double-clicking a row-header border and AutoFit Row Height on several rows fit each row to its content
# (customHeight cleared, one undo step), the saved file writes `ht` without customHeight for an automatic row and a reopened file
# keeps it, and a refused command from the chrome and `execCommand` reaches nitro-error (#1278).
set -euo pipefail
echo "selection: xlsx row autofit (chromium)"
( cd tests/interaction && bun ./xlsx-row-autofit.mjs ) || {
  echo "selection: xlsx row autofit FAIL" >&2
  exit 1
}
