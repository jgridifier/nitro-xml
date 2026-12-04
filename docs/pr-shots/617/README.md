<!-- SPDX-License-Identifier: MIT -->
# PR #617 screenshots

Captured with Chromium at device scale factor 1, at 1280×800 and 1440×900.

- `before-home-*`: main at `73b18946d4a8660924b35067e3e44a46f0e0d79d`, built separately.
- `after-home-*`: the PR Home tab before applying edits.
- `after-01-*` through `after-09-*`: fill face, fill palette, font palette, all borders, no border, merge, unmerge, undo, and save on the PR branch.

Both builds use `demo/host-api/selection-dirty.html?f=xlsx`, the unchanged
`demo/samples/sample.xlsx`, and the demo's `GRID_CSS` installed in the shadow
root as documented for hosts. Edits use rows 12–14, below the sample's
conditional-formatting range, so conditional fills cannot conceal the edits.

Reproduce the after images with a fresh WASM build and assembled `_site`:
`python3 scripts/e2e/host-api/xlsx_cell_format.py <free-port>`.
The test checks that the face and palette fills actually paint, awaits shell
actions, and rejects browser errors. The nine snapshots are not nine separate
save/reopen assertions.
