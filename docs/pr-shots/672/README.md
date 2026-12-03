<!-- SPDX-License-Identifier: MIT -->
# PR #672 list interactions

The `before-` images use main at `f998c72f118ab51169dff7108bab8dee34f77370`.
The `after-` images use this PR with the inherited-numbering removal fix.
Each sequence starts with a fresh `demo/docx-full.html` at 1280×800 or 1440×900.

- `docx.list-enter-empty-ends-list`: click the “Right-to-left” bullet, press End,
  Enter, Enter, then type “Out”. After the fix, “Out” is a normal paragraph.
- `docx.list-converted-style-removal`: click the “Embedded toolbars” bullet,
  click Numbered list twice, save, and reopen. After the fix, the paragraph
  remains outside the list, including after reopening.
- `docx.list-backspace-removes-bullet`: click the “Right-to-left” bullet, press End,
  Enter, type “NewBullet”, press Home, then Backspace. After the fix, the bullet is
  removed and all text (“NewBullet”) is kept.

The sequences are executable scenarios in `tests/interaction/scenarios.mjs`.
The older `docx-list-enter-empty-*` images are from the original PR submission.
