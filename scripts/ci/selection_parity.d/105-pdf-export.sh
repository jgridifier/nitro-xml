#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# PDF export: headless toPdf() of a multi-section docx, an xlsx print area and a pptx with hidden slides on Chromium;
# print-ui.mjs covers el.print(), file.export-pdf and Ctrl+P (read-only and editable) with window.print stubbed.
# asserts page count, page size, extractable text, no chrome, and a pixel match of page 1 to the on-screen render.
set -euo pipefail
echo "selection: PDF export (chromium)"
npm ci -w packages/nitro-xml-node --no-fund --no-audit >/dev/null
( cd packages/nitro-xml-node && npm run build >/dev/null ) || {
  echo "selection: PDF export node build FAIL" >&2
  exit 1
}
node tests/export/print-ui.mjs || {
  echo "selection: print UI (print(), export command, Ctrl+P) FAIL" >&2
  exit 1
}
node tests/export/pdf-export.mjs || {
  echo "selection: PDF export FAIL" >&2
  exit 1
}
if [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -f tests/export/out/pdf-export-summary.txt ]; then
  { echo '### PDF export'; echo '```'; cat tests/export/out/pdf-export-summary.txt; echo '```'; } >> "$GITHUB_STEP_SUMMARY"
fi
