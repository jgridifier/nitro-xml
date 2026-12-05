#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Bare host page, no GRID_CSS and no host-side Resize event (#635, #636): <nitro-xlsx> shows its grid
# styled and sized to the element's real box.
set -euo pipefail
echo "selection: xlsx plain host page (chromium)"
( cd tests/interaction && bun ./xlsx-plain-host.mjs ) || {
  echo "selection: xlsx plain host FAIL" >&2
  exit 1
}
