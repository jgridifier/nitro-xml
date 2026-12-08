#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: documented ribbon test ids on docx Home Styles and the xlsx ribbon (#959, #980)"
( cd tests/interaction && bun ./ribbon-testids.mjs ) || { echo "selection: ribbon test ids FAIL" >&2; exit 1; }
