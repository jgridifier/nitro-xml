# Changelog

All notable changes to `nitro-xml` are documented here.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

The Breaking entries below shipped in **0.4.0** (0.3.0 was tagged but never published). Later entries ship in **0.5.0**, **0.6.0** and **0.7.0**; the root `CHANGELOG.md` lists what each adds.

### Breaking

- **Breaking:** `nitro-hyperlink` now bubbles and is `composed`, and its detail
  changes. Before (0.2.0): `{ target?: string, location?: string, open: boolean,
  tooltip?: string }`, with Nitro deciding whether to open a window. After:
  `{ href: string, text: string }`, with Nitro never navigating or opening a
  window (#573). Migration: read `event.detail.href` where you read `target`
  (an internal bookmark link arrives as `#<bookmark>`, formerly `location`),
  `event.detail.text` is the clicked text, and drop any use of `open` and
  `tooltip`; call `window.open` or route yourself in your listener. Listeners
  may now sit on an ancestor of the viewer instead of the element itself.

- `data-testid` selectors are now a stable, guarded contract across all formats
  and full/embedded modes (#574). Renaming or removing one requires a breaking
  release.

### Changed

- **Excel Home > Conditional Formatting** (#1262). The flat list is Excel's menu: Highlight Cells Rules (Greater Than, Less
  Than, Between, Equal To, Text that Contains, Duplicate Values, Unique Values), Top/Bottom Rules, Data Bars, Color Scales and
  Icon Sets (galleries of preview tiles, drawn from the engine, with Icon Sets grouped Directional, Shapes, Indicators and
  Ratings), then New Rule, Clear Rules (from Selected Cells, from Entire Sheet) and Manage Rules. Every submenu ends in More
  Rules, which opens the New Formatting Rule dialog. Arrow keys, Right / Enter / Left / Esc and a hover delay with a diagonal
  allowance drive it; a submenu that would leave the window opens to the left or higher up. The test ids of the presets are
  unchanged (`ribbon-command-home.cf-bar-blue`, `cf-gt`, ...); the presets are now found inside their submenu. All twenty
  icon sets can be applied (twelve new `home.cf-icons-*` ids). Left out because the engine cannot do them: A Date Occurring,
  Solid Fill data bars, and Clear Rules from this Table or PivotTable. A rule the engine refuses from the New Rule dialog now
  reaches `nitro-error` (it was dropped).
  Shortcut: Alt+F1 inserts the embedded clustered column chart of the current region (`insert.chart-column`). F11 (a chart on
  a new chart sheet) is not bound: the editor cannot add a chart sheet.

- **Excel Home > Cells** (#1262). Format is a dropdown (Row Height, AutoFit Row Height, Column Width, AutoFit Column Width,
  Default Width, Hide & Unhide, Rename Sheet, Move or Copy Sheet, Tab Color, Format Cells); Insert and Delete are split
  buttons (the face acts on the selection, the menu lists Insert/Delete Cells, Sheet Rows, Sheet Columns and Sheet); Merge &
  Center is a split button (Merge Across, Merge Cells, Unmerge Cells). The Sheets group is gone: Insert Sheet and Delete Sheet
  live in those menus, so the ribbon test ids `ribbon-command-cells.insert-rows`, `cells.delete-rows`, `cells.insert-columns`,
  `cells.delete-columns`, `sheet.insert` and `sheet.delete` now exist only while their menu is open (the buttons are
  `ribbon-command-cells.insert`, `cells.delete`, `insert-options`, `delete-options`, `cells.format` and `merge-menu`). New chrome
  ids `home.format-long-date`, `home.format-fraction`, `home.format-text`, `format.cells-font`; `format.hide-rows`,
  `format.hide-columns`, `format.unhide-rows`, `format.unhide-columns` and `sheet.hide` now act, and the `format.row-height:<pt>`,
  `format.column-width:<chars>`, `format.default-width:<chars>` answers size the selection. `applyEdit` gains `setHidden` and
  `setDefaultColumnWidth`. Number formats with `*x` (Accounting) fill the cell, so the currency symbol sits at the left edge.
  Shortcuts: Ctrl+9, Ctrl+Shift+9, Ctrl+0, Ctrl+Shift+0, Ctrl+Shift+&, Ctrl+Shift+_, Ctrl+Shift+F, Ctrl+Shift+P, Ctrl+Shift+U.
  Firefox keeps Ctrl+Shift+P for a private window, which a page cannot cancel.

- **Format Cells Border and Protection tabs** (#1059). `format.apply:` and `applyEdit` `formatCells` accept
  `border` (edges `top`, `bottom`, `left`, `right`, `insideHorizontal`, `insideVertical`, `diagonalUp`,
  `diagonalDown`, each `null` to clear or `{ style, color? }` with one of thin, medium, thick, dashed, dotted,
  double, hair, mediumDashed, dashDot, mediumDashDot, dashDotDot, mediumDashDotDot, slantDashDot) and
  `protection` (`{ locked?, hidden? }`, booleans). A bad value is refused with `border_unknown_style`,
  `border_unknown_edge`, `border_bad_edge`, `border_bad_color`, `border_diagonal_conflict`,
  `border_no_inside_edge`, `borders_whole_sheet`, `protection_bad_flag` or `protection_unknown_field`.
  Locked on and Hidden off are the defaults and write no `<protection>` element.

- **Merging cells that would discard values is refused until confirmed** (#1131).
  `applyEdit` `mergeCells` (every mode), the chrome ids `home.merge-center`,
  `home.merge-across` and `home.merge-cells`, and `format.apply:` with
  `merge: true` now reject with `code: "merge_discards_values"` when a cell other
  than the top-left one holds a value, a formula or rich text, as Excel warns
  first. A host confirms by passing `confirm: true` (in the `applyEdit` spec or
  the `format.apply` JSON) or by sending the id with a `:confirm` suffix
  (`home.merge-center:confirm`). The built-in viewer shows Excel's OK / Cancel
  prompt and resends for you. An empty range or one with only a top-left value
  merges as before. A malformed `format.apply:` payload is now refused by name.
- Corrected the `initCore()` return type to `Promise<NitroCore>`, matching its
  existing `{glue, exports, memory}` result.
- Real text-range selection in Word body and PowerPoint text boxes (#561):
  `getSelection()` returns `collapsed: false` with `text` and `start`/`end`
  offsets; the v0.2.0 caret-only restriction is lifted.

### Fixed

- **Discarded loader failures reported (#1127)**: `preload()` now rejects with
  `code: "wasm_preload_failed"` (original error on `cause`) when the wasm module
  does not compile, where it used to resolve to `null`; the parked worker is still
  prewarmed. A failed EMF/WMF conversion, a worker font load failure and a slide
  show that fails to close now raise an `error` event (`metafile_convert_failed`,
  `font_load_failed`, `slideshow_close_failed`).
- **docx typing repaint (#593)**: typed text now appears in the rendered page of
  a multi-page Word document immediately after typing. The deferred body
  re-parse in `refresh_view` now uses the edited bytes, preventing the original
  bytes from overwriting the view session.

### Added

- pptx status bar and View tab show the true zoom (slide width on screen over its px width), a pressed-state
  "Fit slide to window" button, and Normal / Slide Sorter / Slide Show view buttons. Zoom buttons keep the viewport
  centre fixed with a 150 ms tween; Ctrl+wheel and trackpad pinch zoom around the pointer. The notes pane has a
  visible splitter and slides open and closed; the canvas shows a focus frame when Tab lands on it. The
  `shellAction('zoom-set')` value is unchanged (relative to fit).

- **Find and Replace for Excel and PowerPoint** (Part of #542). In an editable `<nitro-xlsx>` or
  `<nitro-pptx>`, Ctrl+F and Ctrl+H (and the ribbon's Find button) open a Find and Replace dialog.
  Excel: Within sheet or workbook, Search by rows or columns, Look in formulas or values, Match case,
  Match entire cell contents, Find Next, Find All (click a row to go there), Replace and Replace All
  (one undo step, with a count; Replace edits the cell's input, so formula text when looking in
  formulas). PowerPoint: Match case and whole words over every slide's shape text; Find Next selects
  the slide and the text range; Replace and Replace All (one undo step) keep the formatting of the
  replaced text's first run. Read-only documents and `mode="view"` keep the find bar. Word Replace,
  Excel wildcards, and PowerPoint notes, tables and grouped shapes are not searched yet.

- Excel View tab: Show Formulas, per-sheet Gridline color (`colorId`), per-sheet saved zoom
  (`zoomScale`) from the ribbon / status bar, and a `headings="hide" | "show"` host attribute
  (React `headings` prop) matching `gridlines`.
- Excel: View > Show **Gridlines** and **Headings** checkboxes (per sheet, saved as
  `showGridLines` / `showRowColHeaders`, undoable), and a host `gridlines="hide" | "show"`
  attribute on `<nitro-xlsx>` (React: `gridlines` prop) that is view-only and never saved.
  Rewriting a sheet now also keeps its `view`, `colorId`, `defaultGridColor`,
  `showOutlineSymbols`, `showRuler` and related `sheetView` attributes.

- **Excel grid stylesheet export** (`nitro-xml/xlsx-grid.css` and
  `import { GRID_CSS } from "nitro-xml/xlsx-grid-css.js"`). Same rules as the
  visual-gate `GRID_CSS` string. Not imported by the eager loader, so the
  17 408 B brotli budget is unchanged. Document-level CSS does not pierce the
  shadow root; inject `GRID_CSS` into `el.shadowRoot` for `<nitro-xlsx>`.

- **Font supply without Google Fonts** (`fonts`, `fontSource: "page"`) — #566
  - `initCore({ fonts: [...], fontSource: "off" })` accepts an explicit font list
    (`{ family, url, weight?, style? }` entries or stylesheet URLs). Fonts are
    loaded via `FontFace` on the main thread and forwarded to the WASM worker.
  - `el.fonts = [...]` per-element override (set before `loadBuffer`/`loadFile`/`loadUrl`).
  - `fontSource: "page"` reuses font families already present in `document.fonts`
    (no Google Fonts request).
  - No request to `fonts.googleapis.com` or `fonts.gstatic.com` is made when
    `fonts` is supplied or `fontSource` is `"off"` / `"page"`.

- **No focus steal on open** (`autofocus`, `{focus:true}`) — #567
  - `loadBuffer` / `loadFile` / `loadUrl` never move focus away from whatever
    the host page had focused (e.g. a chat textarea).
  - Opt-in: `<nitro-docx autofocus>` attribute or `loadBuffer(buf, name, { focus: true })`.
  - User pointer clicks on the document area always focus the editor.

### Docs

- README **Styling** section: elements style themselves in a shadow root;
  theming via the `theme` attribute/property, `--nx-*` / `--xve-*` variables
  and `::part()`; how to import the optional grid stylesheet.
