#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Extension API v1 (docs/extension-api.md): a registered ribbon button runs its handler (click and shortcut), a context
# row shows only while its `when` predicate holds, a side pane renders and closes, executeCommand/queryCommandState
# agree on bold, and the selection / command / pane events carry the documented detail. Chromium.
set -euo pipefail
echo "selection: extension API (chromium)"
node --test packages/nitro-xml/loader/test/extension-api.test.mjs packages/nitro-xml/loader/test/ext-sync.test.mjs || {
  echo "selection: extension API unit tests FAIL" >&2
  exit 1
}
( cd tests/interaction && bun ./extension-api.mjs ) || {
  echo "selection: extension API FAIL" >&2
  exit 1
}
