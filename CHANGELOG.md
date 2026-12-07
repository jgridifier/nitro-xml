<!-- SPDX-License-Identifier: MIT -->
# Changelog

## 0.4.0 — 2026-12-07

**0.3.0 was tagged (Dec 3, `v0.3.0`) but never published to npm, crates.io or PyPI, and has no
GitHub Release. 0.4.0 is the first release that carries the changes below and the 0.3.0 notes
that follow them; there is no 0.3.0 package to upgrade from. The last published version is 0.2.0.**

Added since the `v0.3.0` tag (merged PR titles, grouped):

- **View mode** for embedding: a calm, read-first viewer with find, outline and a theming
  playground; `mode="view"`, `viewActions`, `fileName` and `onRequestEdit` on the React and Vue
  wrappers; docx fit-width and fit-page zoom; a landing-page hero that uses it (#935 series).
- **Excel**: conditional formatting Rules Manager; Sort & Filter (Data tab sort, Custom Sort,
  AutoFilter); data-validation dropdowns and enforcement; edit existing charts and Insert > Chart
  (column, bar, line, pie); Freeze Panes, Top Row and First Column; AutoSum and Alt+=; fill and
  font colour, borders and Merge & Center; sheet tab add, rename, reorder, colour and hide;
  header drag-resize, hide and AutoFit; Format Painter; Find & Replace; cell right-click menu
  (Sort, Filter, Insert Chart); Show Formulas, gridline colour, saved zoom and headings option;
  Insert/Delete Cells that move conditional formats and data validations; undo of Delete Sheet
  restores charts and drawings; the formula bar is reserved from first paint.
- **Word**: paste is one engine command, not one key per character; comments (view, add, reply, resolve, delete in a pane); Review tab with tracked-change
  markup, Accept/Reject and a revision host API; editable tables (cell caret, navigation, edits);
  Styles gallery driven by the engine; word count and Word Count dialog; spelling squiggles,
  suggestions and a host hook; page-1-first open for long documents; edit view refreshes
  paragraph by paragraph instead of saving and reopening the package (#557).
- **PowerPoint**: Slide Show (F5 / Shift+F5, Slide Show ribbon tab, `startSlideShow` and
  `endSlideShow`, `nitro-slideshow`), now playing the file's transitions and build animations;
  Presenter View (popup with notes, next slide and timer, with an in-page fallback);
  speaker notes pane and notes writer; Insert > Shape preset gallery; live move, resize and rotate
  preview with marquee selection; PowerPoint selection and text-edit model; slide rail with live
  thumbnails, drag-reorder and keyboard navigation; true zoom percent and Fit to Window; Format
  Painter and Find & Replace; rotated text boxes paint rotated; save keeps run properties and
  stays anchored to the opened package.
- **Ribbon and chrome**: Office-style ribbon collapse (Ctrl+F1, tab double-click); ribbon toggles
  reflect the selection; Tab from a tab lands in the panel; right-click / Shift+F10 context menus
  for Excel and PowerPoint; design tokens v2, base motion and typography/icon consistency; empty,
  loading and error states in all three apps; dark-theme audit; focus rings and focus return.
- **Host API and wrappers**: `@nitro-xml/angular`, `@nitro-xml/svelte` (with a SvelteKit
  example) and `@nitro-xml/vue` adapters; vanilla web component packaging with global DOM types
  and an import-map example; `getContent()` and `getRange()` read the document as data; ribbon
  option, `execCommand` and the cancelable `nitro-command` event; highlights for cells (xlsx);
  React `onDirtyChange` / `isDirty`; load events, progress and `{signal}` abort; request hook for
  URL sources; Vue `onProgress` / `onLoad`; saveAs returns named OOXML Blobs; `@nitro-xml/node`
  save receiver with signed webhook; typed `applyEdit` command union; Slide Show in the wrapper
  contract; generated command-ID and shortcut reference.
- **Security and loading**: hostile-file threat model, zip audit, host limits and bounded recalc
  (part 1 of 3, #1020); loader moves input binding, wasm cache and download to lazy chunks.
- **Quality gates** (CI only, no runtime change): large-file benchmarks on every commit
  (300-page docx, 100k x 20 sheet, 50 sheets, 1M cells, 200 slides), selection-parity stage
  files, flake fixes, and heavy jobs skipped on docs-only PRs.

### 0.3.0 notes (tagged, never published; included in 0.4.0)

- **Extension API v1** (`docs/extension-api.md`): `registerCommand` (ribbon buttons and dropdowns with icon, tooltip, shortcut, enabled/pressed callbacks), `registerContextItem`, `registerPane`/`openPane`/`closePane`, `configureCommands` (hide or disable built-ins by id), `executeCommand`, `queryCommandState`, and the `nitro-selectionchange`, `nitro-commandexecuted` and `nitro-pane` events. Lazy chunk; no change to the eager loader size. Types in `loader/extension.d.ts`.

- **`nitro-edit`** event and React `onEdit`: debounced (350 ms) typed payload `{format, kind, target}` (xlsx sheet + range, docx paragraph range, pptx slide + shapeId); no values, silent on load/selection/`reload()` (#755).
- `nitro-edit` payload gains `cause` (`edit` | `undo` | `redo`, from keyboard shortcuts) and a per-element monotonic `seq` (#755).

- **New packages** (not yet published; every package shares the 0.4.0 version
  and passes the same dry-run gates, `scripts/ci/npm_pack_check.mjs` and
  `scripts/ci/pypi_build_dry_run.sh`): `@nitro-xml/node`, `@nitro-xml/server`,
  `@nitro-xml/vue`, `@nitro-xml/angular`, `@nitro-xml/svelte`, and the
  `nitro-xml` on PyPI wheel (`import nitro_xml`). `nitro-xml`,
  `@nitro-xml/react`, the Rust workspace crates and the Python wheel all move
  to 0.4.0 (#761). `@nitro-xml/server` is listed in the publish manifest but its package
  is not in the tree yet, so it is not part of 0.4.0.

- **Breaking:** `nitro-hyperlink` now bubbles and is `composed`, and its detail
  changes. Before (0.2.0): `{ target?: string, location?: string, open: boolean,
  tooltip?: string }`, with Nitro deciding whether to open a window. After:
  `{ href: string, text: string }`, with Nitro never navigating or opening a
  window (#573). Migration: read `event.detail.href` where you read `target`
  (an internal bookmark link arrives as `#<bookmark>`, formerly `location`),
  `event.detail.text` is the clicked text, and drop any use of `open` and
  `tooltip`; call `window.open` or route yourself in your listener. Listeners
  may now sit on an ancestor of the viewer instead of the element itself.

- Corrected the `initCore()` return type to `Promise<NitroCore>` matching its
  existing `{glue, exports, memory}` result.
- Stable `data-testid` selectors for host automation, guarded across all formats
  and full/embedded modes. Selector renames/removals require a breaking release (#574).
- Six self-generated MIT fixtures from Python/npm Office generators, real browser
  edit/save/reopen checks, and a strict-CSP host sample with request allowlisting (#570).
- **Real text-range selection in Word body and PowerPoint text boxes** (#561).
  `getSelection()` now returns `collapsed: false` with `text` and `start`/`end`
  offsets for drag, Shift+Arrow, double-click (word), and triple-click (paragraph)
  selections in `<nitro-docx>`. In `<nitro-pptx>`, dragging or using Shift+Arrow
  inside a text box fills `textRange: { text, start, end }` and sets `collapsed: false`.
  Typing or paste replaces the selection; Backspace/Delete removes it; Undo restores.
  Visible highlight overlay uses `Range.getClientRects()` with no simulated selection.
  The caret-only / clicked-shape-only restriction from v0.2.0 is lifted.
## 0.2.0 — 2026-11-20

- **docx repaint after edit**: typed text now appears in the rendered page of a
  multi-page Word document immediately after typing (#593). The root cause was
  `refresh_view` opening a fresh view on the edited bytes and then
  `flush_pending_body` re-loading from the original (pre-edit) handle bytes,
  wiping the edit from the view session. Fix: eagerly complete the deferred body
  parse inside `refresh_view` using the edited bytes so the deferred load never
  fires with the wrong bytes. Covered by a new Playwright e2e check that
  asserts the typed sentinel is visible in a rendered span.

- `getSelection()` payloads (Part of #561). XLSX returns the stored values of
  the selected range (numbers stay numbers, capped at 10,000 cells with
  `truncated`). PPTX returns the clicked shape's id, name and text. Reading the
  selection goes straight to the worker, so it never repaints or marks the
  document dirty. The host-API browser harness now runs
  `position_reload_readonly.py` on CI's bundled Chromium, and checks that a live
  readonly round trip keeps unsaved edits in the saved package (#565).
- Host API browser checks now require real focus, committed edits and exact
  selection payloads; missing events or selection data fail the run (#561, #562).
  Fixed the demo host's zero-height editing surface and malformed chat heading.
  At that point text ranges, XLSX values and PPTX shape fields were incomplete;
  XLSX values and PPTX shape fields are now filled (above), and text ranges
  remain open in #561. No runtime API change.

### Known limits (v0.2.0)

- In Word and PowerPoint, `getSelection()` returns the caret or the clicked shape
  only, with `collapsed: true` and no selected text range. Text-range selection
  is tracked in #561.
- ~~In multi-page Word documents, typed text is saved but does not repaint~~ — fixed (#593).
- The host-API browser checks (`scripts/ci/host_api_e2e.sh`) do not run in CI yet;
  the `ci.yml` job is pending. For this release they were run once on the
  tagged commit and passed (see #575).

### Host API additions

- **`getSelection(): Promise<NitroSelection | null>`** on `<nitro-docx>`,
  `<nitro-xlsx>` and `<nitro-pptx>` (#561). Returns format-typed snapshot of the
  current selection (docx paragraph/run/offset, xlsx sheet+range+anchor+values,
  pptx slide/shape). Works in both read-only and edit mode.
- **`dirty: boolean`** getter and **`nitro-change`** event `{ detail: { dirty } }`
  (#562, Part of #548). Fires only when `dirty` flips — once on first user edit
  (`true`) and once after `save()` resets it (`false`). Never fires during load,
  scroll, zoom, selection, or navigation.
- **`save()` no-op guarantee** (#571): `save()` on an unedited document returns
  byte-identical content and fires no `nitro-change` or other host events.
- Types exported as `NitroSelection`, `NitroDocxSelection`, `NitroXlsxSelection`,
  `NitroPptxSelection` in `loader/index.d.ts`.
- Docs: `loader/README.md` and `packages/nitro-xml/README.md` both have a "Host
  API" section with signatures, event tables, and copy-paste examples.
- Add host position capture/navigation and open-at-position, in-place reload, and
  live readonly toggling with `nitro-mode` on DOCX/XLSX/PPTX elements.

## 0.1.0 — release candidate

- Browser viewing/editing of DOCX, XLSX and PPTX via Rust/WASM and the SSR-safe
  React `NitroViewer`; host-provided persistence via `save(): Promise<Uint8Array>`.
- Cell/format/sheet, paragraph/run/table and shape/slide edits, undo/redo,
  package size errors, opaque macro preservation and worker crash recovery.
- Bundler-recognizable worker URLs fix production Vite worker crashes.
- Published-file allowlists and tarball-only production Vite consumer checks;
  OOXML/LibreOffice validation and an Office hand-check pack generator.
- Known losses: accepted XLSX S / DOCX S–M first-open memory losses; separate
  DOCX L peak-memory regression (1.151×), still unattributed. UX and persisted
  edit coverage limits remain documented.

See [full release notes](docs/releases/0.1.0.md), including the actual React API,
limits, corpus evidence and [M1 measurements](docs/M1-REPORT.md). Publication
awaits Head of Product PASS; this entry does not claim that approval.
