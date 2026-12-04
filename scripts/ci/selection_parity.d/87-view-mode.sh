#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
set -euo pipefail
echo "selection: mode=view (one bar <= 40px, no editor chrome, per-format navigation, overflow, CLS < 0.01, Tab order)"
( cd tests/interaction && bun ./view-mode.mjs )
