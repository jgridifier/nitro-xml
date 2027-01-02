#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# pptx editing keys: Ctrl+D spacing, F4, Ctrl+K, and arrows that attach to shapes and follow them.
set -euo pipefail
echo "selection: pptx build keys (chromium)"
( cd tests/interaction && bun ./pptx-build-keys.mjs ) || {
  echo "selection: pptx build keys FAIL" >&2
  exit 1
}
