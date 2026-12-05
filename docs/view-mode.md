<!-- SPDX-License-Identifier: MIT -->
# View mode (`mode="view"`)

A calm, read-first viewer for apps that already ask a lot of the user. One quiet bar (40 px or less), no editor chrome, and the document. Part of #935.

```html
<nitro-docx src="report.docx" mode="view" file-name="Q3 report.docx" view-actions="download,edit"></nitro-docx>
```

## What you get
- **Bar.** File name (left, muted, ellipsis; docx also a `Contents` toggle when the document has headings), position and navigation (centre), `-  Fit  +`, an expanding find field and a `...` overflow menu (right). No logo, no demo links, no mode switch. 16 px icons, quiet buttons, a focus ring only on `:focus-visible`. Hit targets are 32 px (44 px under `pointer: coarse`); under 560 px the zoom controls move into the overflow menu.
- **Find.** The magnifier expands into a field with a live count (`3 of 17`, or `No results`), previous and next buttons, and a soft highlight on every visible match with a stronger one on the current match. Typing is debounced by 120 ms. `Enter` and `Shift+Enter` step (and wrap), `Esc` closes and clears. Matching ignores case and, for docx, accents (`cafe` finds `Café`). docx scrolls the current match to the centre of the pane. xlsx searches the display value of every cell on every sheet, switches sheet when a hit is on another one and selects the cell. pptx goes to the slide of the hit and outlines the shape. Highlights use the CSS Custom Highlight API (Chrome 105+, Safari 17.2+, Firefox 140+); where it is missing the count, stepping, scrolling and the pptx shape outline still work and only the text highlight is absent. xlsx and pptx matching is done by the engine's find, which folds case but not accents yet.
- **docx.** Continuous pages, fitted to width on open (re-fitted on resize until the user zooms), on a soft desk with 24 px between pages. Centre shows `Page 3 of 12`, following the scroll. `Fit` toggles fit-width and fit-page. **Contents:** when the document has a Title or Heading 1-3, a `Contents` toggle appears at the left of the bar and opens a 240 px panel (the page re-fits to the narrower pane) listing them, indented by level. Clicking an entry scrolls to it, the section you are in is marked as you scroll, `Esc` or the toggle closes it. Under 560 px it is an overlay sheet instead, and choosing an entry closes it.
- **xlsx.** Read-only grid. Sheets are a segmented control that becomes a native `<select>` when the bar is too narrow. No formula bar or name box. Selecting a cell shows a 24 px footer: `B7 · 1,234.50`; no footer when nothing is selected. `Fit` returns to 100%.
- **pptx.** One slide centred at fit on the desk with a 24 px margin (12 px under 520 px). Centre shows `4 / 12` with previous and next. Arrow keys, PageUp/PageDown, Home/End and horizontal touch swipe navigate. The thumbnail rail is hidden; the button after the file name toggles it.
- **States.** Opening shows a skeleton shaped like the document (page, grid lines, 16:9 slide) with a gentle 1.2 s opacity pulse, none under `prefers-reduced-motion`. The space for the bar and document is reserved before paint (CLS < 0.01 is tested). An error shows one sentence, `Try again` and the error code in small muted text; `nitro-error` is still emitted. Motion is limited to opacity changes of 150 ms or less.

## Attributes
| Attribute | Meaning |
| --- | --- |
| `mode="view"` | Turns this on. Read-only unless `readonly="false"` is also set; then edits are allowed but there is still no formatting toolbar. |
| `file-name` | Text for the left of the bar, and the name used by Download. Absent: the name is taken from the `src` URL's last path segment (decoded, query and hash stripped), or from the `File` passed to `loadFile`. `file-name=""` hides it. The attribute always wins. |
| `view-density` | `comfortable` (default: 40 px bar, 32 px targets) or `compact` (32 px bar, 28 px targets on fine pointers; touch targets stay 44 px). |
| `view-actions` | Comma list for the overflow menu, default `download,print`. `edit` adds "Open in editor". Unknown names are ignored. |

`print` is accepted but not shown yet: the loader has no print path to reuse. It will appear with that path.

## Events
- `nitro-request-edit` (bubbles, composed, no detail): fired by "Open in editor". It does nothing else; the host decides what editing means.
- Existing events are unchanged (`nitro-ready`, `nitro-load`, `nitro-error`, `nitro-save`, ...).

## Theming
Set these on the element (or any ancestor, or `:root`). Each falls back to the shared `--nx-*` token, then to a neutral grey ramp (light, or dark under `prefers-color-scheme: dark` or `theme="dark"`).

| Token | Role | Default |
| --- | --- | --- |
| `--nx-view-font` | Font family of the bar and panels | inherited from the host |
| `--nx-view-bar-bg` | Bar, footer, menu, Contents and error background | `--nx-bg`, else white / near black |
| `--nx-view-fg` | Text and icons | `--nx-ink` |
| `--nx-view-muted` | File name, counters, status | `--nx-ink-muted` |
| `--nx-view-border` | Hairlines | `--nx-border` |
| `--nx-view-desk` | Desk behind pages and slides | `--nx-canvas` |
| `--nx-view-accent` | Focus ring, active sheet / slide / section, find highlight (the only accent) | `--nx-accent` |
| `--nx-view-radius` | Corner radius of buttons and fields | `6px` |
| `--nx-view-bar-height` | Bar height, clamped to 32px..48px | `40px` (`32px` when `view-density="compact"`) |

`--nx-view-ink` and `--nx-view-line` are still read as aliases of `--nx-view-fg` and `--nx-view-border`. `--nx-view-surface-2` (hover and segmented-control fill, falls back to `--nx-bg-subtle`) and `--nx-view-skeleton` stay available for fine tuning.

The playground at [`demo/view-theming.html`](../demo/view-theming.html) shows a live `<nitro-docx mode="view">` beside a control for each token, three presets (Neutral, Warm, Midnight) and a **Copy CSS** button that copies the `:root` block.

```css
:root {
  --nx-view-font: Inter, system-ui, sans-serif;
  --nx-view-bar-bg: #fffdf9;
  --nx-view-accent: #b4541a;
  --nx-view-radius: 8px;
}
```

## Sizing
The element fills the box its host gives it (`width: 100%; height: 100%`, or whatever the host sets) and never scrolls itself: only the content area scrolls. When the host resizes the container the page, slide or grid re-fits without a window resize.

Parts: `view-bar`, `view-footer`, `view-outline`.

## How it works
`mode="view"` is read by the eager loader in a few bytes; everything else is the lazy chunk `loader/lazy/view/` (bar, states, icons, styles), loaded by `import()` only for this mode. The Rust chrome stays mounted but hidden and the bar drives it through `shellAction` (docx fit is the engine's `zoom-fit-width` / `zoom-fit-page`, the same action the full ribbon uses, with the view capping the result at 100%; `zoom-set`, `zoom-in/out`, `sheet`, `select`, `find-*`, `slide-margin`; the Contents list is the `nav-headings` read). Find and Contents are their own lazy chunks (`view/find.js`, `view/outline.js`) loaded on first use. No Rust was added.

## Evidence
Test: `tests/interaction/view-mode.mjs` (it covers find in each format, the Contents drawer, the automatic file name, density and the size tokens, and sizing at 320x480, 768x1024 and 1440x900 plus a resized container) (stage `scripts/ci/selection_parity.d/87-view-mode.sh`). Screenshots are in `docs/pr-shots/view-mode/`: each format at 1100x720 and 390x780, light and dark, plus embedded vs view side by side.

![docx](pr-shots/view-mode/docx-embedded-vs-view-1100x720.png)
![xlsx](pr-shots/view-mode/xlsx-embedded-vs-view-1100x720.png)
![pptx](pr-shots/view-mode/pptx-embedded-vs-view-1100x720.png)

## Not in this PR
React and Vue props for `mode="view"`, and a print action (the loader has no print path to reuse).
