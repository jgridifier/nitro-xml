#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx header resize at 150% and 75% zoom: the dragged border follows the pointer (live guide and tip, painted border on
# release), the saved width and height are the dragged amount in sheet pixels (a reopened file paints it), one undo per
# drag, double-click AutoFit still fits at 150% (#1293); and Delete Sheet on the source of a cut-paste that carried
# conditional formats is refused, the refusal reaching nitro-error (#1257).
set -euo pipefail
echo "selection: xlsx zoom resize ($SELECTION_BROWSERS)"
( cd tests/interaction && bun ./xlsx-zoom-resize.mjs ) || {
  echo "selection: xlsx zoom resize FAIL" >&2
  exit 1
}
