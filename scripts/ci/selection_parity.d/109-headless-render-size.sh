#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# Headless render (tools/render/nitro_render.py, #870): every slide of a 16:9 and a 4:3 deck comes out at the slide's own size,
# as PNG and as PDF page. The tool is Python; use an interpreter that has Playwright, else make a venv with it (the browser is
# the one selection parity already installed for Node Playwright).
set -euo pipefail
echo "selection: headless render size (chromium)"
PY="${PY:-python3}"
if ! "$PY" -c 'import playwright' >/dev/null 2>&1; then
  venv="tests/interaction/out/render-venv"
  python3 -m venv "$venv"
  "$venv/bin/python" -m pip install --disable-pip-version-check --quiet playwright
  PY="$PWD/$venv/bin/python"
fi
( cd tests/interaction && PY="$PY" bun ./headless-render-size.mjs ) || { echo "selection: headless render size FAIL" >&2; exit 1; }
