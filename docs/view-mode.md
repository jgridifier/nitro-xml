<!-- SPDX-License-Identifier: MIT -->
# View mode (`mode="view"`)

A calm, read-first viewer for apps that already ask a lot of the user. One quiet bar (40 px or less), no editor chrome, and the document. Part of #935.

```html
<nitro-docx src="report.docx" mode="view" file-name="Q3 report.docx" view-actions="download,edit"></nitro-docx>
```

## What you get
- **Bar.** File name (left, muted, ellipsis), position and navigation (centre), `-  Fit  +`, an expanding find field and a `...` overflow menu (right). No logo, no demo links, no mode switch. 16 px icons, quiet buttons, a focus ring only on `:focus-visible`. Hit targets are 32 px (44 px under `pointer: coarse`); under 560 px the zoom controls move into the overflow menu.
- **docx.** Continuous pages, fitted to width on open (re-fitted on resize until the user zooms), on a soft desk with 24 px between pages. Centre shows `Page 3 of 12`, following the scroll. `Fit` toggles fit-width and fit-page.
- **xlsx.** Read-only grid. Sheets are a segmented control that becomes a native `<select>` when the bar is too narrow. No formula bar or name box. Selecting a cell shows a 24 px footer: `B7 · 1,234.50`; no footer when nothing is selected. `Fit` returns to 100%.
- **pptx.** One slide centred at fit on the desk with a 24 px margin (12 px under 520 px). Centre shows `4 / 12` with previous and next. Arrow keys, PageUp/PageDown, Home/End and horizontal touch swipe navigate. The thumbnail rail is hidden; the button after the file name toggles it.
- **States.** Opening shows a skeleton shaped like the document (page, grid lines, 16:9 slide) with a gentle 1.2 s opacity pulse, none under `prefers-reduced-motion`. The space for the bar and document is reserved before paint (CLS < 0.01 is tested). An error shows one sentence, `Try again` and the error code in small muted text; `nitro-error` is still emitted. Motion is limited to opacity changes of 150 ms or less.

## Attributes
| Attribute | Meaning |
| --- | --- |
| `mode="view"` | Turns this on. Read-only unless `readonly="false"` is also set; then edits are allowed but there is still no formatting toolbar. |
| `file-name` | Text for the left of the bar. Nothing is shown if absent. Also the name used by Download. |
| `view-actions` | Comma list for the overflow menu, default `download,print`. `edit` adds "Open in editor". Unknown names are ignored. |

`print` is accepted but not shown yet: the loader has no print path to reuse. It will appear with that path.

## Events
- `nitro-request-edit` (bubbles, composed, no detail): fired by "Open in editor". It does nothing else; the host decides what editing means.
- Existing events are unchanged (`nitro-ready`, `nitro-load`, `nitro-error`, `nitro-save`, ...).

## Tokens
All colours come from `--nx-view-*` tokens that fall back to the shared `--nx-*` tokens and then to a neutral grey ramp (light, or dark under `prefers-color-scheme: dark` or `theme="dark"`).

| Token | Role | Falls back to |
| --- | --- | --- |
| `--nx-view-bar-bg` | Bar, footer, menu, error background | `--nx-bg` |
| `--nx-view-ink` | Text and icons | `--nx-ink` |
| `--nx-view-muted` | File name, counters, status | `--nx-ink-muted` |
| `--nx-view-line` | Hairlines | `--nx-border` |
| `--nx-view-surface-2` | Hover and segmented-control fill | `--nx-bg-subtle` |
| `--nx-view-desk` | Desk behind pages and slides | `--nx-canvas` |
| `--nx-view-skeleton` | Skeleton fill | neutral grey |
| `--nx-view-accent` | Focus ring and the active sheet or slide marker (the only accent) | `--nx-accent` |
| `--nx-view-font` | Font family | inherited from the host |

Parts: `view-bar`, `view-footer`.

## How it works
`mode="view"` is read by the eager loader in a few bytes; everything else is the lazy chunk `loader/lazy/view/` (bar, states, icons, styles), loaded by `import()` only for this mode. The Rust chrome stays mounted but hidden and the bar drives it through `shellAction` (`zoom-set`, `zoom-in/out`, `sheet`, `find-*`, `slide-margin`). No Rust was added.

## Evidence
Test: `tests/interaction/view-mode.mjs` (stage `scripts/ci/selection_parity.d/87-view-mode.sh`). Screenshots are in `docs/pr-shots/view-mode/`: each format at 1100x720 and 390x780, light and dark, plus embedded vs view side by side.

![docx](pr-shots/view-mode/docx-embedded-vs-view-1100x720.png)
![xlsx](pr-shots/view-mode/xlsx-embedded-vs-view-1100x720.png)
![pptx](pr-shots/view-mode/pptx-embedded-vs-view-1100x720.png)

## Not in this PR
React and Vue props for `mode="view"`, and a print action.
