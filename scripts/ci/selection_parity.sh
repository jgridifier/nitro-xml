#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection and caret parity (#43): scripted selections copy the same text as
# the TS reference; caret/highlight rectangles within 1 CSS px (job: selection-parity).
# Live cases run on Chromium, WebKit and Firefox (#29 cross-browser AC).
#
# Definition of done for #43: this script no longer prints NOT IMPLEMENTED.
# Ask Jared (or the Chief of Staff's gh login) to add the `selection-parity`
# job to the branch-protection required checks. Agents never edit .github/workflows/.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/lib/skip-if-docs-only.sh"
cd "$(dirname "$0")/../.."
ROOT=$PWD
export SELECTION_BROWSERS="${SELECTION_BROWSERS:-chromium,webkit,firefox}"

# shellcheck source=versions.env
. scripts/ci/versions.env
# shellcheck source=playwright_browsers.sh
. scripts/ci/playwright_browsers.sh
export PATH="$HOME/.cargo/bin:$HOME/.bun/bin:$PATH"

if ! command -v bun >/dev/null 2>&1; then
  . "$(dirname "${BASH_SOURCE[0]}")/lib/install-bun.sh"
  export PATH="$HOME/.bun/bin:$PATH"
fi

rustup toolchain install --no-self-update >/dev/null

# Pinned upstream submodule (TS oracle).
git submodule update --init --depth 1 upstream
export UPSTREAM_DIR="$ROOT/upstream"
if [ "$(git -C "$UPSTREAM_DIR" rev-parse HEAD)" != e66aaec24adc0b68472eae1fc42aa4598e09c352 ]; then
  echo "selection: upstream not at pin e66aaec" >&2
  exit 1
fi
if [ ! -d "$UPSTREAM_DIR/node_modules" ]; then
  ( cd "$UPSTREAM_DIR" && bun install )
fi

echo "selection: ensuring MIT Arabic/Hebrew fixtures (shared with #44)"
python3 fixtures/bidi/generate.py

echo "selection: building wasm (shell select/copy + live viewers)"
bash scripts/build-wasm.sh

echo "selection: installing visual host deps (Playwright from #45)"
( cd parity/visual && bun install )
# Fail loudly on a broken browser install (#708): the old silent `||`
# fallback let a failed install surface later as a misleading harness
# failure. Same pattern as parity.sh; selection-parity failed one main
# run the same way.
install_playwright_browsers parity/visual chromium webkit firefox
echo "selection: browsers=${SELECTION_BROWSERS}"

echo "selection: preparing upstream viewer bundles (xlsx-editor + pptx-slide)"
( cd parity/visual && bun prepare.mjs )

echo "selection: running shell + live checks"
set +e
( cd tests/selection && bun ./run.mjs )
rc=$?
set -e

if [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -f tests/selection/out/gate-summary.txt ]; then
  {
    echo "## Selection gate (#43)"
    echo '```'
    cat tests/selection/out/gate-summary.txt
    echo '```'
  } >> "$GITHUB_STEP_SUMMARY"
fi

if [ "$rc" -ne 0 ]; then
  echo "selection: FAIL" >&2
  exit 1
fi

echo "selection: pages demo edit round-trip (chromium, webkit)"
set +e
( cd tests/interaction && DEMO_EDIT_BROWSERS=chromium,webkit bun ./demo-edit.mjs )
demo_rc=$?
set -e
if [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -f tests/interaction/out/demo-edit-summary.txt ]; then
  {
    echo "## Pages demo edit round-trip"
    echo '```'
    cat tests/interaction/out/demo-edit-summary.txt
    echo '```'
  } >> "$GITHUB_STEP_SUMMARY"
fi
if [ "$demo_rc" -ne 0 ]; then
  echo "selection: pages demo edit FAIL" >&2
  exit 1
fi

echo "selection: PowerPoint Slide Sorter on the Pages demo (chromium, webkit)"
set +e
( cd tests/interaction && SORTER_BROWSERS=chromium,webkit bun ./slide-sorter.mjs )
sorter_rc=$?
set -e
if [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -f tests/interaction/out/slide-sorter-summary.txt ]; then
  {
    echo "## Slide Sorter"
    echo '```'
    cat tests/interaction/out/slide-sorter-summary.txt
    echo '```'
  } >> "$GITHUB_STEP_SUMMARY"
fi
if [ "$sorter_rc" -ne 0 ]; then
  echo "selection: slide sorter FAIL" >&2
  exit 1
fi

echo "selection: docx zoom on the Pages demos (chromium, webkit)"
set +e
( cd tests/interaction && DOCX_ZOOM_BROWSERS=chromium,webkit bun ./docx-zoom.mjs )
zoom_rc=$?
set -e
if [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -f tests/interaction/out/docx-zoom-summary.txt ]; then
  {
    echo "## Docx zoom (Pages demos)"
    echo '```'
    cat tests/interaction/out/docx-zoom-summary.txt
    echo '```'
  } >> "$GITHUB_STEP_SUMMARY"
fi
if [ "$zoom_rc" -ne 0 ]; then
  echo "selection: docx zoom FAIL" >&2
  exit 1
fi

echo "selection: xlsx grid visuals + theme tokens (DPR 1 and 2)"
set +e
bun scripts/e2e/ui/xlsx-grid.spec.mjs
xlsx_grid_rc=$?
set -e
if [ -n "${GITHUB_STEP_SUMMARY:-}" ] && [ -f scripts/e2e/ui/out/summary.txt ]; then
  {
    echo "## Xlsx grid visuals"
    echo '```'
    cat scripts/e2e/ui/out/summary.txt
    echo '```'
  } >> "$GITHUB_STEP_SUMMARY"
fi
if [ "$xlsx_grid_rc" -ne 0 ]; then
  echo "selection: xlsx grid visuals FAIL" >&2
  exit 1
fi

echo "selection: docx Review tab (tracked changes: markup, views, accept/reject)"
( cd tests/interaction && bun ./docx-review.mjs ) || {
  echo "selection: docx review FAIL" >&2
  exit 1
}

echo "selection: docx word count (#546, chromium)"
set +e
( cd tests/interaction && bun ./docx-word-count.mjs )
wc_rc=$?
set -e
if [ "$wc_rc" -ne 0 ]; then
  echo "selection: docx word count FAIL" >&2
  exit 1
fi
echo "selection: docx Ctrl+B formats only the selected word (#523)"
( cd tests/interaction && bun ./docx-format-selection.mjs ) || { echo "selection: docx format-selection FAIL" >&2; exit 1; }

echo "selection: PASS"
echo "Please add the \`selection-parity\` job to branch-protection required checks (Jared / Chief of Staff)."
exit 0
