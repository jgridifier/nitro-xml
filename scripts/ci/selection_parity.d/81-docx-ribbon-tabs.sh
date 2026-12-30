#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: docx Insert, Design, References, picture and table tabs do what they say"
( cd tests/interaction && bun ./docx-ribbon-tabs.mjs ) || { echo "selection: docx ribbon tabs FAIL" >&2; exit 1; }
