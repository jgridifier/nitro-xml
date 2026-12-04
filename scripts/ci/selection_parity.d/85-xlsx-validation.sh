#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: xlsx data validation: dropdown, Stop/Warning alerts, host event, save round trip (#777)"
( cd tests/interaction && bun ./xlsx-validation.mjs ) || { echo "selection: xlsx validation FAIL" >&2; exit 1; }
