#!/usr/bin/env bash
# SPDX-License-Identifier: MIT
# Selection-parity drop-in stage (run by scripts/ci/selection_parity.sh, see its header).
# xlsx Home colour pickers (#1193): Fill Color and Font Color split buttons, the shared colour menu (theme grid saved as
# theme + tint, standard and custom colours as rgb, No Fill, Automatic, More Colors with a refused hex), the face
# re-applying the last-used colour, and the menu from the keyboard.
set -euo pipefail
echo "selection: xlsx Home colour pickers (theme tint, standard colour, No Fill, Automatic, last-used, More Colors refusal, keyboard) (chromium)"
( cd tests/interaction && bun ./xlsx-color-pickers.mjs ) || { echo "selection: xlsx color pickers FAIL" >&2; exit 1; }
