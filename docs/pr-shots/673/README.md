<!-- SPDX-License-Identifier: MIT -->
# Table-cell typing: before and after

Part of #522. Both captures open the bundled `notes.docx`, click at the end of the “Files opened” table-cell text, and type `ZZ`.

| Viewport | Before (main) | After (PR #673) |
| --- | --- | --- |
| 1280 × 800 | [Before](before-main-1280x800.png) | [After](after-1280x800.png) |
| 1440 × 900 | [Before](before-main-1440x900.png) | [After](after-1440x900.png) |

Before uses main at `f998c72f118ab51169dff7108bab8dee34f77370`: `ZZ` is incorrectly inserted at the start of “Quarterly field notes”; the clicked cell is unchanged. After uses the merged PR branch: the cell becomes “Files openedZZ” and the opening paragraph stays unchanged.

The earlier `table-cell-caret-*` screenshots are retained from the original PR.
