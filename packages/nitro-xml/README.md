<!-- SPDX-License-Identifier: MIT -->
# nitro-xml (npm)

Open, view, edit and save `.xlsx`, `.docx` and `.pptx` in the browser via
Rust/WebAssembly. This package ships the **WASM binary**, the **tiny loader**
(eager first-load budget ≤ 17 408 B brotli) and **TypeScript types**.

## Install

```bash
npm install nitro-xml
# React binding (separate package; does not grow the eager loader):
npm install @nitro-xml/react react react-dom
```

### EMF/WMF images (lazy `emf-converter` chunk)

Browsers cannot draw EMF/WMF images, so the loader converts them with the
[`emf-converter`](https://www.npmjs.com/package/emf-converter) runtime
dependency. It is loaded with a dynamic `import()` only when a document
actually contains an EMF/WMF image; nothing is fetched otherwise. Bundlers emit
it as a separate chunk (about 844 kB, 387 kB gzip, in a Vite build), which can
trigger the "chunks are larger than 500 kB" warning. It is not part of the
eager loader budget. If you never open documents with EMF/WMF images, you can
silence the warning with `build.chunkSizeWarningLimit` (Vite) or keep the
package out of the bundle with `build.rollupOptions.external: ["emf-converter"]`
and serve it yourself (e.g. via an import map); such images then stay blank.

## ESM + lazy WASM

```js
import {
  wasmSupported,
  initCore,
  defineNitroXlsx,
  defineNitroDocx,
  defineNitroPptx,
} from "nitro-xml/loader";

if (!wasmSupported()) throw new Error("WebAssembly required");
await initCore(); // compileStreaming / instantiateStreaming; Module cached
defineNitroXlsx();
defineNitroDocx();
defineNitroPptx();
```

- Default import `"nitro-xml"` re-exports the loader (tree-shakeable; side-effect
  free except `loader/element.js` / `loader/index.js` when you call `define*`).
- Importing `"nitro-xml"` or `"nitro-xml/loader"` in TypeScript also registers
  global `HTMLElementTagNameMap` and `HTMLElementEventMap` entries for all
  `nitro-*` tags and events (`nitro-hyperlink`, `nitro-change`, `nitro-mode`, `nitro-spell-add`,
  `nitro-save`, `nitro-copy`, `nitro-find`).
- WASM bytes load only when `initCore` / `WorkerDocument.open` run — not at
  module evaluate time.
- Advanced: `"nitro-xml/wasm"` is the raw wasm-bindgen glue; `"nitro-xml/nitro_xml_wasm_bg.wasm"` is the binary URL for bundlers.
- Using only the `<nitro-*>` elements? Skip `initCore()` and call `preload()` at app start instead: the elements
  open in a worker, so a main-thread engine is extra work. The full setup for documents that open instantly
  (preload, events to wait for, server headers, prefetching), with a checklist for coding agents:
  [docs/fast-loading.md](https://github.com/jgridifier/nitro-xml/blob/main/docs/fast-loading.md).

### Use without a framework

You can use `<nitro-docx>`, `<nitro-xlsx>`, and `<nitro-pptx>` in plain HTML
with `<script type="importmap">` and no build step (see
[`examples/vanilla-importmap/`](https://github.com/jgridifier/nitro-xml/tree/main/examples/vanilla-importmap)):

```html
<script type="importmap">
{
  "imports": {
    "nitro-xml/loader": "https://unpkg.com/nitro-xml@0.7.0/loader/index.js",
    "nitro-xml/xlsx-grid-css.js": "https://unpkg.com/nitro-xml@0.7.0/styles/xlsx-grid-css.js"
  }
}
</script>
<nitro-xlsx id="sheet" style="height: 600px"></nitro-xlsx>
<script type="module">
  import { initCore, defineNitroXlsx } from "nitro-xml/loader";
  import { GRID_CSS } from "nitro-xml/xlsx-grid-css.js";

  await initCore({ fontSource: false });
  defineNitroXlsx();

  const el = document.querySelector("#sheet");
  if (el.shadowRoot && !el.shadowRoot.querySelector("style[data-nitro-grid]")) {
    const style = document.createElement("style");
    style.dataset.nitroGrid = "";
    style.textContent = GRID_CSS;
    el.shadowRoot.appendChild(style);
  }
  await el.loadUrl("/budget.xlsx");
</script>
```

## React

```tsx
import { useRef, useState } from "react";
import { NitroViewer, type NitroViewerHandle } from "@nitro-xml/react";

export function Editor({ file, fileName, persist }: {
  file: File | Uint8Array;
  fileName: string; // e.g. report.docx, budget.xlsx or slides.pptx
  persist: (bytes: Uint8Array) => Promise<void>;
}) {
  const ref = useRef<NitroViewerHandle>(null);
  const [ready, setReady] = useState(false);
  const [error, setError] = useState("");
  async function save() {
    try {
      if (ref.current) await persist(await ref.current.save());
    } catch (e) { setError(String(e)); }
  }
  return <>
    <button disabled={!ready} onClick={save}>Save</button>
    <p role="alert">{error}</p>
    <NitroViewer key={fileName} ref={ref} file={file} fileName={fileName}
      editable mode="embedded" style={{ height: 600 }}
      onReady={() => setReady(true)} onError={e => setError(e.message)} />
  </>;
}
```

For Vite production builds, keep dynamically imported worker chunks as ES modules:

```js
// vite.config.js
import { defineConfig } from "vite";
export default defineConfig({ worker: { format: "es" } });
```


The host owns persistence; `save()` returns bytes and `onChange` reports saves.
See the [0.2.0 changes and known limits](https://github.com/jgridifier/nitro-xml/blob/main/CHANGELOG.md#020--2026-11-20) in the CHANGELOG, and the [0.1.0 release notes](https://github.com/jgridifier/nitro-xml/blob/main/docs/releases/0.1.0.md) for earlier limits and known losses.

## Full editor

`mode="full"` gives an element the whole Office frame: title bar with Quick Access, the File menu, the tabbed ribbon,
slide thumbnails and panes, sheet tabs and status bar. There is nothing else to call.

```html
<nitro-xlsx mode="full" readonly="false" src="/budget.xlsx" style="height: 720px"></nitro-xlsx>
<script type="module">
  import { defineNitroXlsx } from "nitro-xml/loader";
  defineNitroXlsx();
  const el = document.querySelector("nitro-xlsx");
  // Save in the ribbon, or Ctrl+S: save to your own storage instead of downloading a copy.
  el.addEventListener("nitro-command", async (e) => {
    if (e.detail.id !== "file.save") return;
    e.preventDefault();
    await upload(await el.save());
  });
</script>
```

```tsx
<NitroViewer file={file} fileName="budget.xlsx" editable mode="full" style={{ height: 720 }} />
```

- **Size.** The frame fills the element's box and never grows past it, so give the element (or the React wrapper) a
  height. The ribbon and bars take about 220 px of it; groups fold into menus as the box gets narrower.
- **Read-only.** Without `readonly="false"` (React: `editable`) the frame is a viewer's: Home, View and what reads the file.
  Changing it later swaps the ribbon in place; the document stays open.
- **Look.** `theme`, `--nx-*` variables and `createTheme` colour the frame as they colour the rest. The page's own CSS
  does not reach into it: the frame is inside the element's shadow root.
- **Your own commands** (`el.ribbon`, `registerCommand`, `configureCommands`) show on its Home tab.
- **File > Save** fires `nitro-save` with the bytes and downloads a copy, unless you cancel `nitro-command` as above.
- **File > Open and New** load into the same element and ask first when there are unsaved edits. Hide them with
  `el.ribbon = { hide: ["file.open", "file.new"] }`, or cancel `nitro-command` and open a file your own way.
- **Cost.** The frame is a lazy chunk, fetched only by an element that has `mode="full"`. If it cannot be fetched, the
  element reports the error and opens with the plain toolbar.
- **Opting out.** `toolbar="plain"` (React, Vue, Svelte, Angular: the `toolbar` prop) keeps the small built-in toolbar
  that `mode="full"` showed before, for a host that draws its own. An element with no `mode` attribute keeps it too, and
  `mode="embedded"` is one compact toolbar. A frame you mount yourself with `mountOffice` takes the place of this one.

## Editing with `applyEdit`

`applyEdit(spec)` runs one edit command headlessly (the same path the ribbon uses, so it is undoable
and marks the document dirty). `spec` is an object (or its JSON string) with a `command` id plus that
command's arguments. All indexes are 0-based. Types: `NitroEditCommand` (`nitro-xml/loader`).

```ts
// xlsx
await viewer.applyEdit({ command: "setCellInput", sheet: 0, row: 0, col: 0, text: "=SUM(B1:B3)" });
// docx
await viewer.applyEdit({ command: "setRunFormatting", blockIndex: 2, runIndex: 0, bold: true });
// pptx
await viewer.applyEdit({ command: "setShapeText", slideIndex: 0, elementIndex: 1, text: "Q4 results" });
```

It resolves to a JSON string; parse it as `NitroEditResult`:
`{"save":false,"ribbonAction":null,...}` (`save` is `true` only for `file.save`; further keys are
chrome updates for host UIs and may grow). Failures reject; a failed command is rolled back whole.

| Format | Command ids (`command`) |
|--------|-------------------------|
| xlsx | `setCellInput`, `setCellValue`, `applyStyle`, `applyCellStyle`, `addSheet`, `renameSheet`, `deleteSheet`, `insertRows`, `deleteRows`, `insertColumns`, `deleteColumns` |
| docx | `setParagraphText`, `setRunFormatting`, `setParagraphAlign`, `setTableCellText`, `insertTableRow`, `deleteTableRow`, `insertTableColumn`, `deleteTableColumn`, `acceptRevision`, `rejectRevision`, `acceptAllRevisions`, `rejectAllRevisions`, `addComment`, `replyToComment`, `resolveComment`, `deleteComment` |
| pptx | `setShapeText`, `patchShapeGeometry`, `setShapeTextStyle`, `setShapeRunStyle`, `setShapeParagraphAlign`, `setShapeBullets`, `setShapeAutofit`, `setNotesText`, `addShape`, `addEquation`, `setEquation`, `addSmartArt`, `setSmartArt`, `deleteShape`, `duplicateShape`, `bringForward`, `sendBackward`, `bringToFront`, `sendToBack`, `groupShapes`, `ungroupShapes`, `setShapeFill`, `setShapeLine`, `addSlide`, `deleteSlide`, `duplicateSlide`, `reorderSlide`, `setNotesText`, `setSlideCellText`, `insertSlideTableRow`, `deleteSlideTableRow`, `insertSlideTableColumn`, `deleteSlideTableColumn` |

Ribbon ids such as `home.bold`, `edit.undo` and `file.save` also work; some differ from the corpus ops
(for example `insert.move-slide-to`). Required and optional arguments per command are in
[`edits/schema.json`](https://github.com/jgridifier/nitro-xml/blob/main/edits/schema.json) and the
`*EditCommand` types. An unknown `command` rejects with
`unsupported edit op \`x\`; valid ops for this document: ...`, and a spec that is not valid JSON rejects with
`applyEdit: spec is not valid JSON: ...`.

### Agents: `nitro-xml/agent`

`createAgentKit(el)` turns these commands into MCP-style tools for an LLM, resolves addresses such as
`Data!C2` or a paragraph's `blockId` to indexes, and previews a plan on a scratch copy (`kit.preview(calls)`
returns the changed cells, blocks or shapes) before `kit.apply(calls)` touches the live document. It also
works on a wasm `Handle` in Node. See [docs/agent-api.md](https://github.com/jgridifier/nitro-xml/blob/main/docs/agent-api.md).

```js
import { createAgentKit } from "nitro-xml/agent";
const kit = createAgentKit(viewer);
const preview = await kit.preview([{ name: "set_cell_input", arguments: { cell: "Data!C10", text: "=SUM(C2:C9)" } }]);
```

To let Claude or another MCP client edit files in a folder directly, run the bundled MCP server:
`npx -p nitro-xml nitro-xml-mcp ./reports` (setup for Claude Desktop and Claude Code is in the same doc).

## Styling

`<nitro-docx>`, `<nitro-xlsx>` and `<nitro-pptx>` style themselves inside an
open shadow root. There is no stylesheet the eager loader imports, and you do
not need one for the element chrome to appear:

- Base CSS is inlined from `_css()` in `loader/element.js` (shell elements use
  `:host { display: flex; flex-direction: column; min-height: 12rem; }`).
- The Rust/WASM renderer emits grid classes (`xg-*`) and inline styles.
- The ribbon skin is compiled into the WASM chrome from
  `rs/crates/nitro-xml-wasm/src/chrome/ribbon_skin.css`.

Give the element an explicit height (or a flex parent). The `:host` rule only
sets a `min-height` of `12rem`.

### Excel grid stylesheet

`<nitro-xlsx>` adopts the `.xg-*` grid stylesheet into its own shadow root when
a workbook opens (from a lazy chunk, so the eager loader budget is untouched).
A plain page needs no host CSS for the grid to show.

To override or extend it, append your own `<style>` to `el.shadowRoot`; the
built-in one is `style[data-nitro-grid]` and sits first. The same string is a
package export, and a document-level copy is available too (neither is required):

```js
import { GRID_CSS } from "nitro-xml/xlsx-grid-css.js";
import "nitro-xml/xlsx-grid.css"; // document stylesheet; does not pierce the shadow root
```

`parity/visual/xlsx-grid-css.js` is the visual-gate copy of the same stylesheet.

### Theming

Set the `theme` attribute or property to `"office"`, `"quiet"`, `"dark"`,
`"auto"` (follows the OS light or dark setting), or a token object. For your own
brand, `createTheme({ accent: "#0b6e4f" })` from `nitro-xml/theme` builds a full
theme with readable contrast; try it in the
[theme studio](https://jgridifier.github.io/nitro-xml/demo/theme-studio.html). That sets `data-theme` and the `--nx-*` variables on the element
(lazy-loaded; see [`docs/theme.md`](https://github.com/jgridifier/nitro-xml/blob/main/docs/theme.md)). Themes restyle
**chrome only** — the painted document stays document-faithful.

```html
<style>
  nitro-xlsx {
    height: 600px;
    --nx-accent: #0b6e4f;
    --xve-sheet-bg: #fafafa;
  }
  nitro-xlsx::part(formula-bar) { font-size: 13px; }
</style>
<nitro-xlsx src="model.xlsx" theme="quiet"></nitro-xlsx>
```

You can also set tokens in CSS on the element or an ancestor, or assign
`el.theme = { "--nx-accent": "#0b6e4f", fontSans: "Georgia, serif" }`.

Chrome tokens (`--nx-*`): `--nx-ink`, `--nx-ink-muted`, `--nx-bg`,
`--nx-bg-subtle`, `--nx-border`, `--nx-accent`, `--nx-accent-contrast`,
`--nx-sel`, `--nx-highlight`, `--nx-font-sans`, `--nx-radius`, `--nx-space`, `--nx-titlebar`,
`--nx-titlebar-ink`, `--nx-canvas`, `--nx-shadow`. `--nx-fg` still works as a
fallback for `--nx-ink`.

Excel grid tokens (`--xve-*`, used by the shipped grid stylesheet and a cell
paint fallback; they inherit into the shadow tree): `--xve-sheet-bg`,
`--xve-grid-line`, `--xve-selection`, `--xve-selection-border`, `--xve-font`,
`--xve-header-bg`, `--xve-header-fg`, `--xve-header-line`,
`--xve-header-active-bg`, `--xve-header-full-bg`, `--xve-freeze-line`,
`--xve-popover`, `--xve-popover-foreground`, `--xve-border`, `--xve-accent`,
`--xve-secondary`.

`::part()` names that exist in the shipped tree:

- Always: `canvas`, `dom`, `message`
- Embedded mode: `embedded-toolbar`, `embedded-group`, `embedded-button`
- Shell chrome (when it is rendered; the Office frame of `mode="full"` replaces the ribbon, toolbar, zoom and tabs here,
  and is themed with `--nx-*` variables): `toolbar`, `zoom`, `find`, `find-status`,
  `tabs`, `diagnostics`
- Excel formula bar: `formula-bar`, `name-box`, `formula-input`
- Excel ribbon: `ribbon`, `ribbon-tabs`, `ribbon-panel`, `ribbon-group`
- Dialogs and menus: `dialog` (every modal dialog), `find-replace` (also a
  `dialog`), `context-menu`, `popup` and `filter-menu` (the AutoFilter drop-down)
- Notices: `limit-notice`, `repair-notice`, `repair-details`

```css
nitro-xlsx::part(ribbon) { border-bottom: 2px solid var(--nx-accent); }
nitro-xlsx::part(dialog) { border-radius: 12px; }
nitro-docx::part(context-menu) { font-size: 14px; }
```

## Host API

For hosts embedding Nitro inside a chat UI or agent harness — full docs in
[`loader/README.md#host-api`](loader/README.md#host-api).

### `getSelection(): Promise<NitroSelection | null>`

Returns a snapshot of the current selection (#561). Call after loading
completes and after the user's selection gesture. The coarse
`nitro-selectionchange` event says when to call it; reading the selection never
marks the document dirty.

- **DOCX**: the caret position or a text range. Returns `start`/`end`
  `{paragraph, run, offset}` (zero-based paragraph, run within that paragraph,
  and code-point offset within that run). `collapsed: true` = caret only,
  `text: ""`; `collapsed: false` = drag / Shift+Arrow selection with `text`
  filled. With no caret, `start`/`end` are `null`.
- **XLSX**: `{format, sheet, sheetIndex, range, anchor, values, truncated, ranges}`.
  `values` holds the stored cell values row by row of the first selected range:
  numbers, strings, booleans, error text such as `"#DIV/0!"`, or `null` for an
  empty cell. At most 10,000 cells are returned per range; past that, whole rows
  are dropped and `truncated` is `true`. `ranges` lists every selected range
  (`{range, anchor, values, truncated}`), including extra ranges added with
  Ctrl/Cmd+click or Ctrl/Cmd+drag (when `range` is comma-separated).
- **PPTX**: the clicked shape plus an optional text range within a text box.
  Returns `shapeId`, `shapeName` and whole shape `text`. When text is drag- or
  Shift+Arrow-selected inside a text box: `textRange: {text, start, end}` and
  `collapsed: false`. With nothing selected, shape fields are `null`.

```js
const selection = await viewer.getSelection();
console.log(selection); // e.g. { format: "xlsx", range: "B2:C3", values: [[4, 6], [6, 9]], ... }
```

### `dirty: boolean` getter + `nitro-change` event

For `readonly="false"`, real typing (and committed XLSX cell edits) sets the
read-only getter to `true`. The bubbling, composed event has
`detail: { dirty: boolean }`. `save(): Promise<Uint8Array>` returns the package
bytes and resets dirty after success.

```js
el.addEventListener("nitro-change", (e) => {
  console.log("dirty:", e.detail.dirty, el.dirty); // true on first edit, false after save()
});
await el.save(); // resets dirty → false, fires nitro-change {dirty:false}
```

Fires only when `dirty` flips. Never fires during load, scroll, zoom, navigation,
or `save()` on an unedited document.

### `nitro-edit` event (#755)

`nitro-edit` says *what* changed; `nitro-change` says whether the document is dirty. It is a
bubbling, composed `CustomEvent<NitroEditEvent>` (typed union in `loader/index.d.ts`):

| format | `kind` | `target` |
| --- | --- | --- |
| xlsx | `cell-range` | `{ sheet, sheetIndex, range }` (e.g. `B2`) |
| docx | `paragraph-range` | `{ startParagraph, endParagraph }` (zero-based) |
| pptx | `shape` | `{ slide, shapeId }` |

The target is the selection at the first key/clipboard event of the burst, so an xlsx `Enter` that
moves the cursor still reports the edited cell. **Debounce:** one event per edit burst, 350 ms after the
last key/clipboard/pointer activity, and only if the saved bytes changed. Nothing fires on load,
selection, navigation or `reload()`. The payload carries no cell values or text. React: `onEdit`.

Every payload also has `cause` (`"edit"`, or `"undo"`/`"redo"` when the burst began with a keyboard
undo/redo shortcut) and `seq`, a 1-based counter per element that increases with each event so hosts can
order and de-duplicate them. Ribbon-button undo/redo reports `"edit"`.

### Shared storage: `versionTag`, `saveVersion`, `mergeRemote`, `nitro-conflict` (#698)

For a file in OneDrive, SharePoint or any store with version tags. Open with
`loadBuffer(bytes, name, { versionTag })` (`loadUrl` reads the `ETag` header itself). Save with
`el.saveVersion(put)`, where `put(bytes, { versionTag })` is your own storage call with `If-Match`.
A refused save fires `nitro-conflict` and rejects with `save_conflict`; fetch the newer copy and call
`el.mergeRemote(theirs, { versionTag })` (Excel only), then save again. The copy in storage wins a
cell both sides changed unless `el.conflictPrefer = "mine"`. Sign-in, retries and locks stay in your
app. Word paragraphs carry a stable `paraId` in `getContent()` that survives saves and other
people's edits; `applyEdit` takes it in place of `blockIndex`, and `el.getEditList()` lists what
changed since open (inserts, text, formatting, moves, deletes) by those ids. The full loop is in
[`docs/co-editing.md`](https://github.com/jgridifier/nitro-xml/blob/main/docs/co-editing.md).

### Position, reload, and live readonly

The following APIs apply to `<nitro-docx>`, `<nitro-xlsx>` and `<nitro-pptx>`.
Indices are zero-based, zoom is a percentage, and scroll offsets use CSS pixels.

- `getPosition(): NitroPosition` synchronously returns the last painted
  `{page?, sheet?, sheetName?, slide?, scrollTop, scrollLeft, zoom?}`. Only the
  current format's index is present. Before open it returns zero scroll offsets.
- `setPosition(pos: NitroPositionInput): Promise<void>`
  applies supplied fields, clamps numeric indices/scroll/zoom, and leaves omitted
  fields unchanged. `sheet` accepts an index or exact sheet name; an unknown name
  or non-finite number rejects. It neither focuses the editor nor emits `nitro-change`.
- `loadBuffer(bytes: ArrayBuffer | Uint8Array, name?: string, opts?: {position?: NitroPositionInput}): Promise<void>`,
  `loadFile(file: Blob, name?: string, opts?: {position?: NitroPositionInput}): Promise<void>`,
  and `loadUrl(url: string, opts?: {position?: NitroPositionInput}): Promise<void>`
  apply the optional position at the opening frame. Omit `position` for the file's
  default location (xlsx `topLeftCell`, saved scroll/zoom). The viewport is stabilised
  before the saved position is applied, so chrome layout during open does not shift it.
  These calls do not emit `nitro-change` or request focus.
- `reload(bytes: ArrayBuffer | Uint8Array, opts?: {keepPosition?: boolean, name?: string}): Promise<void>`
  replaces the file in the existing worker and retains the element and shadowRoot.
  `keepPosition` defaults to `true`; restored indices and scroll clamp to the new
  file. `false` opens at the default location. `name` defaults to the previous name.
  Mode stays unchanged; dirty resets silently to false and the edit journal starts clean. No `nitro-change` or focus change.
- `readonly: boolean` is writable. `el.readonly = false` enables editing in place;
  `true` disables editing and makes `save()` reject. Attribute changes work too:
  `readonly="false"` enables editing; absent, empty and other values mean readonly
  (the existing default). Changes preserve the document, position, and host focus.
- `nitro-mode: CustomEvent<{readonly: boolean}>` bubbles and is composed. It fires
  after a live mode transition finishes, not on initial open or a redundant assignment.
  Mode switches do not emit `nitro-change`.

```js
const editor = document.querySelector('nitro-docx');
await editor.loadUrl('/report.docx', { position: { page: 1, zoom: 100 } });
const position = editor.getPosition();
await editor.setPosition({ page: 2, scrollTop: 40 });
await editor.loadFile(fileInput.files[0], 'report.docx', { position });
await editor.loadBuffer(bytes, 'report.docx', { position });
await editor.reload(updatedBytes); // keep position and mode
await editor.reload(updatedBytes, { keepPosition: false, name: 'updated.docx' });
editor.addEventListener('nitro-mode', ({ detail }) => console.log(detail.readonly));
editor.readonly = false; // async transition; nitro-mode signals completion
editor.setAttribute('readonly', 'true');
// Spreadsheet example: await sheetEditor.setPosition({ sheet: 'Budget' });
```

### Excel Name Box, named ranges and Go To (`<nitro-xlsx>`) — #1060

- The Name Box is editable. Its ▾ lists every visible defined name (workbook and sheet scope) with its reference; picking
  one selects it, switching sheets if needed. Typing a name, `B2:D9`, `Sheet!B3` or `'My Sheet'!B3` and pressing Enter
  goes there; an entry that leads nowhere shows Excel's message and leaves the selection alone. Typing a new valid name
  over a selection defines it (one undo step, saved as a `definedName`); a name that exists is selected instead, and
  names Excel refuses (`A1`, spaces, a leading digit, `R`, `C`) get its message. F5 / Ctrl+G open Go To.
- `await el.getNames()` resolves to `{ name, ref, scope }[]` (`scope` is `"Workbook"` or the sheet's name; hidden and built-in
  names are left out). `await el.goTo(nameOrRef)` selects and scrolls, and rejects (`reference_invalid`) for an unknown
  target. `nitro-goto: CustomEvent<{ target, ref, sheet, sheetName, source }>` bubbles and is composed.
- Go To lists the references you went to recently above the defined names, most recent first, as Excel does: absolute with
  their sheet (`Sheet2!$A$1:$B$4`), no duplicates, the last four. Every successful Go To pushes its target (the dialog, the
  Name Box, `el.goTo()`). The list lives for the session only; Excel does not write it to the file either. `await
  el.recentGoTo()` resolves to that `string[]`, read-only.
- Go To Special (Go To's **Special…**, or Home > Find & Select > Go To Special): Constants and Formulas (each by Numbers /
  Text / Logicals / Errors; a formula's type is its result's), Blanks, Current region, Last cell, Visible cells only, Notes,
  Conditional formats and Data validation (All, or Same as the active cell's rules), Row and Column differences (against
  the active cell's column or row; formulas compare as relative formulas, not by value), Precedents and Dependents
  (Direct only, or All levels; on the active sheet only) and Current array. Objects is not offered: the engine's
  selection holds cells, not drawings. More than one cell selected searches within it; one cell searches the used range
  (the whole sheet for Notes, formats and validation, which can sit below the data; Precedents and Dependents take the
  selection itself). Home > Find & Select's Notes, Conditional Formatting and Data Validation (and Constants and Formulas)
  run the same search. The matches become a multi-range
  selection (adjacent cells joined into rectangles, the first match active); none shows "No cells were found." and keeps
  the selection; more than 1000 rectangles is refused, never truncated. `await el.goToSpecial({ type, values?, which?, levels? })` does the
  same and resolves to the ranges (`no_cells`, `too_many_areas`, `bad_argument` reject).

### PowerPoint Slide Show (`<nitro-pptx>`) — #921

- F5 starts the show from the first slide and Shift+F5 from the current slide while the viewer (or its Office-style
  frame) has focus; elsewhere F5 stays the browser's reload. The Slide Show ribbon tab has From Beginning / From Current Slide.
- `await el.startSlideShow({ from?: number })` (zero-based slide, clamped; omitted = the slide showing in the editor)
  and `await el.endSlideShow()`. The show is the editor's own slide paint scaled to the viewport, full-screen via the
  Fullscreen API with a full-viewport overlay fallback when the browser refuses (`data-slideshow="fullscreen" | "overlay"`).
- Keys: Right/Down/Space/PageDown/click next; Left/Up/PageUp back; Home/End; number then Enter; Esc exits on the slide shown.
- `nitro-slideshow: CustomEvent<{ state: "start" | "end"; slide: number; mode?; fullscreenError?; setup? }>` bubbles and is composed.
- The show follows the deck's Set Up Slide Show (#1443; Slide Show > Set Up, or `slideshow.setup` with `kind`, `loop`,
  `timings`, `animations`, `from`/`to` or `all`): a loop starts again after the last slide, a kiosk loops and takes
  only Esc and links, "browsed by an individual" stays in the window, timings off ignores saved "After" times,
  animations off shows every slide finished, and a slide range bounds the show (From Beginning starts at its first slide).

### Font supply without Google Fonts (`fonts`, `fontSource`) — #566

By default Nitro may request webfont stylesheets from `fonts.googleapis.com`.
To avoid that, supply fonts explicitly:

```js
// Global default — applies to all future WorkerDocument / element loads.
await initCore({
  fontSource: "off",          // stop any Google Fonts fallback
  fonts: [
    // Load from an explicit URL (served from your CDN / bundle):
    { family: "Inter", url: "/fonts/Inter.woff2", weight: "400", style: "normal" },
    // Or reuse a system font under a custom family name:
    { family: "NitroMono", url: "local(monospace)" },
    // Stylesheet URL — all @font-face rules inside are injected:
    "/fonts/custom.css",
  ],
});
```

**Per-element override** (set before `loadBuffer`/`loadFile`/`loadUrl`):

```js
el.fonts = [{ family: "Inter", url: "/fonts/Inter.woff2" }];
await el.loadBuffer(buf, "doc.docx");
```

**Reuse fonts the host page already loaded** (`fontSource: "page"`):

```js
await initCore({ fontSource: "page" });
// Nitro forwards families from document.fonts to the WASM worker — no Google request.
```

**`fontSource` values:**

| Value | Behaviour |
|---|---|
| omitted | CSS2 base URL (`https://fonts.googleapis.com/css2`) |
| `"off"` / `false` | No remote fetch; unknown families get substitution diagnostics |
| `"page"` | Reuse families already in `document.fonts`; forward to worker |
| `string` (URL) | CSS2 mirror base URL (alternative CDN) |

The `fonts` array is loaded via `FontFace` on the main thread **and** forwarded to
the WASM worker (where text is measured). No request to `fonts.googleapis.com` or
`fonts.gstatic.com` is made when `fonts` is set or `fontSource` is `"off"` / `"page"`.

### Ribbon option, `execCommand`, and `nitro-command` event — #590

#### `el.ribbon = { hide?, add? }`

Control which commands appear in the ribbon and inject custom host buttons.

```js
el.ribbon = {
  // Hide built-in commands by id (removes button from ribbon, shortcuts still work
  // unless the host also cancels the event).
  hide: ["file.open", "file.new"],

  // Inject host-defined buttons. These fire `nitro-command` only; Rust has no
  // handler for them. SVG icon is a path `d` string (strict-CSP safe, no innerHTML).
  add: [
    {
      id:      "host.review",        // must be unique; returned in el.commands
      label:   "Send for review",    // visible label
      icon:    "M12 2L2 7l10 5…",    // optional SVG path data
      tab:     "Home",               // optional (reserved for future full-mode tab routing)
      group:   "Actions",            // optional
      editing: false,                // true = disabled when el.readonly; default true
    },
  ],
};

// Clear all ribbon overrides:
el.ribbon = null;
```

The React `NitroViewer` component accepts a matching `ribbon` prop and a `onCommand`
handler; both are synchronised without remounting:

```tsx
<NitroViewer
  file={buf} fileName="report.xlsx" editable
  ribbon={{ hide: ["file.open"], add: [{ id: "host.review", label: "Review" }] }}
  onCommand={e => { if (e.detail.id === "host.review") openReviewPanel(); }}
/>
```

#### `el.commands → NitroCommandEntry[]`

Returns a snapshot of all commands (built-in + host-added) with their current state:

```ts
interface NitroCommandEntry {
  id:        string;         // e.g. "home.bold"
  label:     string;         // e.g. "Bold"
  shortcut:  string | null;  // e.g. "Ctrl+B"
  enabled:   boolean;        // false when el.readonly and editing:true
}
```

#### `el.execCommand(id: NitroCommandId | string): boolean`

Programmatically dispatch any registered command. Returns `false` for unknown ids
and logs the full list to the console.

```js
el.execCommand("home.bold");        // true — dispatches the command
el.execCommand("host.review");      // true — fires nitro-command only (host-added)
el.execCommand("bad.id");           // false — console.error with valid ids listed
```

#### `nitro-command` event (cancelable)

Fires **before** every command dispatch: ribbon clicks, keyboard shortcuts,
`execCommand`, and host-added button clicks.

```js
el.addEventListener("nitro-command", (e) => {
  console.log(e.detail.id, e.detail.format); // e.g. "home.bold", "xlsx"

  // Prevent the built-in handler (e.g. replace file.save with your own):
  if (e.detail.id === "file.save") {
    e.preventDefault();
    myCustomSave(el);
  }
});
```

`e.detail.format` is `"xlsx"`, `"docx"`, or `"pptx"`.

#### Built-in command ids (`NitroCommandId`)

A representative sample — the full union is in `loader/index.d.ts`:

| id | Label | Shortcut | editing |
|----|-------|----------|---------|
| `home.bold` | Bold | Ctrl+B | ✓ |
| `home.italic` | Italic | Ctrl+I | ✓ |
| `home.copy` | Copy | Ctrl+C | — |
| `home.find` | Find… | Ctrl+F | — |
| `edit.undo` | Undo | Ctrl+Z | ✓ |
| `edit.redo` | Redo | Ctrl+Y | ✓ |
| `file.save` | Save | Ctrl+S | ✓ |
| `insert.link` | Insert link | Ctrl+K | ✓ |

Editing commands (`editing: true`) are **disabled** (`enabled: false` in `el.commands`)
while `el.readonly` is `true`. Host-added buttons with `editing: true` follow the same
rule and are rendered as `disabled` in the toolbar.

### Focus — load never steals focus (`autofocus`, `{focus:true}`) — #567

By default, `loadBuffer` / `loadFile` / `loadUrl` **never move focus** away from
whatever the host page has focused (e.g. a chat textarea). The editor only receives
focus on explicit user interaction (pointer click on the document area).

**Opt-in focus after load:**

```js
// Option A: attribute (declarative)
<nitro-docx autofocus></nitro-docx>

// Option B: loadBuffer option
await el.loadBuffer(buf, "doc.docx", { focus: true });
```

User clicks on the document always focus the editor regardless of these options.

### Highlights (`setHighlights`, `revealHighlight`, `nitro-highlight-click`) — #620 (xlsx phase 1)

Paint non-destructive overlay highlights on `<nitro-xlsx>` (`dirty` stays `false`, no `nitro-change`, `save()` bytes unchanged). Phase 1 supports `<nitro-xlsx>` only; `<nitro-docx>` and `<nitro-pptx>` expose the methods and report all items as dropped (`"not supported yet (phase 2, #620)"`).

```js
await el.setHighlights([
  { id: "h1", range: "B11:B20", label: "1" },
  { id: "h2", range: "Sheet2!E14:G14", color: "#0b6e4f", label: "Check" },
]);
el.addEventListener("nitro-highlight-click", (e) => console.log(e.detail)); // { id, range }
await el.revealHighlight("h2"); // switches sheet / scrolls without changing selection or focus
```

Also available: `addHighlights(list)`, `removeHighlight(id)`, `clearHighlights()`, and `getHighlights()`. Default colour uses `--nx-highlight` (fallback `#d97706`). Valid highlights survive `reload(bytes)`.

## Loader size gate

```bash
bash scripts/ci/bundle_budget.sh   # must stay ≤ 17408 B brotli (eager path)
```

`loader/lazy/**` is excluded from the eager measure (dynamic `import()` only).

### CSP and host-controlled hyperlinks

`initCore({ fontSource: false }): Promise<NitroCore>` disables automatic remote font
fetches. It resolves to `{glue, exports, memory}` (the loaded module, WASM exports,
and WASM memory or `null`); hosts normally only await readiness. Call it before creating viewers. With no explicit `fonts` list, opening
a document requests only same-origin loader modules, module workers, WASM and the
document bytes. Explicit font URLs still request the resources the host supplied.
No font or hyperlink event fires merely because a document opens.

Serve the loader, worker and WASM from the same origin. No inline script, blob
worker, `eval` or `new Function` is required. The renderer currently requires
inline styles; document images use data/blob URLs. The tested CSP is:

```http
Content-Security-Policy: default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:
```

Use an external module (for example `<script type="module" src="host.js"></script>`):

```js
// host.js
import { initCore, defineNitroDocx } from 'nitro-xml/loader';
await initCore({ fontSource: false });
defineNitroDocx();
const viewer = document.querySelector('nitro-docx');
viewer?.addEventListener('nitro-hyperlink', event => {
  const { href, text } = event.detail;
  // Display a host-owned confirmation or route internally; Nitro never opens it.
  const preview = document.querySelector('#link-preview');
  if (preview) preview.textContent = `${text}: ${href}`;
});
await viewer?.loadUrl('/documents/report.docx');
```

**Breaking change:** `nitro-hyperlink: CustomEvent<{ href: string; text: string }>`
now bubbles and crosses shadow boundaries (`composed: true`). It fires when a
rendered document hyperlink is clicked or a shell hyperlink action returns a
link. Nitro does not navigate or open a window. The event does not fire on load,
ordinary text clicks or selection. `href` is the target (or `#bookmark` for an
internal link); `text` is the clicked rendered text. Programmatic shell actions
without rendered text return `text: ""`. Hosts must choose whether/how to navigate.
The former `{target, open, ...}` detail is replaced by `{href, text}`.

### Excel gridlines and headings

`<nitro-xlsx gridlines="hide">` paints no gridlines and `gridlines="show"` forces them on;
`headings="hide" | "show"` does the same for the row and column headings (React: `headings`).
Without the attributes each sheet follows its own View setting. It is a view default, not an
edit: it never marks the document dirty and is never written to the file. The ribbon's
View > Show > Gridlines checkbox (editable viewers) supersedes it and, as in Excel, saves the
per-sheet `showGridLines` / `showRowColHeaders` flags and goes through Undo. In React use
`<NitroViewer gridlines="hide" />`; `applyEdit({ command: "setSheetView", sheet: 0, showGridLines: false, showHeaders: false })`
sets the saved flags from code (`showFormulas` and `gridColorId` (an indexed colour, `null` for
automatic) work the same way). The View tab also has Show Formulas, a per-sheet Gridline color,
and zoom changes made from the ribbon or status bar are kept per sheet and saved as `zoomScale`.

### Excel scrollbars

Editable sheets have scrollbars like Excel's: drag the thumb (a tip names the row or column), hold an arrow, or press the
track to go a screen. `scrollbars="hide"` removes them, for example on a small embed, and `scrollbars="show"` adds them to
a read-only viewer; both can change at any time. They use the `--nx-bg-subtle`, `--nx-border-strong` and `--nx-ink-muted`
theme colours. Ctrl+wheel and a trackpad pinch zoom the sheet in steps of 15%.

### Right-click menus

Right-click (or Shift+F10 / the Menu key) opens Nitro's own Office-style menu: cells, row and
column headings, charts and sheet tabs in Excel; shapes, text and the slide thumbnails in PowerPoint;
spelling suggestions and host `registerContextItem` rows in Word. A host that wants the browser's
own menu instead sets `contextmenu="browser"` on the element (React and the other wrappers:
`contextMenu="browser"`). None of Nitro's right-click menus open then, and right-click and Shift+F10
are left to the browser. Removing the attribute brings them back; it is read at each right-click.

### PowerPoint: Format Shape pane and AutoCorrect

Shape Format (or Picture Format) > Format Pane, or Format Shape on a shape's right-click menu, opens a pane with the exact
size, position, fill, line, shadow, text box and picture settings of the selected shapes. From code the same settings are
commands: `el.shellAction("cmd", 'format.position={"x":1.5,"y":"3 cm"}')`, `format.width=2.5`,
`format.shadow={"blur":6,"distance":4,"angle":45,"transparency":60,"color":"C00000"}`, `format.line-transparency=40`.

Typing in PowerPoint and Word is corrected as Office does it: capitals, curly quotes, common slips, and `* ` or `1. ` at the
start of a paragraph starts a list. In Word a web or email address becomes a link, `1st` gets raised letters, and `---` and
Enter draws a line. Ctrl+Z right after a correction takes it back. Users choose what is corrected in
Review > AutoCorrect Options; a host turns it all off with `autocorrect="off"` on the element (it applies at once).

### PowerPoint: editing keys

- **Ctrl+D** duplicates the selected shapes. Move the copy (or Ctrl+drag one), press Ctrl+D again, and the next copy lands
  the same distance further on. Any other action ends the run.
- **F4**, or **Ctrl+Y** with nothing to redo, does the last action again on what is selected now: a fill, a font, a
  paragraph format, a size, a move, New Slide. From code it is `edit.repeat`. Toggles can also be set one way instead of
  flipped: `home.bold=on`, `home.bullets=off`.
- **Ctrl+K** links the selected text, or the selected shapes as a whole, to a web page, an email address or a slide of the
  deck (first, last, next, previous, or a picked one). From code: `insert.link=https://example.com`, `insert.link=#next`,
  `insert.link=#slide=3` or `insert.link={"slide":3}`. The slide show and the read-only viewer follow a link to a slide
  themselves; in the editor Ctrl+click on linked text does. Only links that leave the deck raise `nitro-hyperlink`.
- **Alt+Shift+Up / Down** moves the paragraphs at the caret or in the selection past the one above or below
  (`home.move-paragraph-up`, `home.move-paragraph-down`); **Alt+Shift+Left / Right** promotes or demotes them.
- **Lines stay attached to shapes.** Draw a line or an arrow, or drag one of its ends, near a shape: its connection points
  show, the end jumps to the nearest one (Alt draws free) and is saved as PowerPoint's own `a:stCxn` / `a:endCxn`. It
  follows when the shape is moved, resized, turned or aligned, in the same undo step, and so do the connectors a file came
  with. Dragging the line away lets go. From code, `attach: "start" | "end" | "both"` on `addShape`, `patchShapeGeometry`
  or `insert.shape` attaches ends within 10 px of a connection point.

### Excel comments and notes

Review > New Comment (Ctrl+Shift+F2) opens the Comments pane beside the grid with a draft for the active cell:
a comment holds a conversation, with replies, an author and a time per message, and Resolve. They are Excel's
own threaded comments, so people who open the file in Excel can answer them. Notes (Shift+F2) are the older
yellow boxes with one text. A comment or note moves, sorts, copies and is deleted with its cell.

```js
el.reviewAuthor = "Ann Lee";
const c = await el.addComment({ cell: "D7", text: "Does this include Q4?" });
await el.replyComment(c.id, "Yes, from the December close.");
await el.resolveComment(c.id);
const { comments } = await el.getComments(); // every sheet; works in a read-only viewer too
```

`nitro-comment-change` tells the host of each change, and `applyEdit` takes the same as commands
(`XlsxAddCommentEdit` and the ones beside it).

### Excel Paste Special

Home > Paste, the right-click menu and the Paste Options button have Excel's options: formulas, values and formats each on
their own or together, No Borders, Keep Source Column Widths, Transpose (formulas too) and Paste Link. Ctrl+Alt+V opens the
Paste Special dialog, which adds Comments and Notes, Validation, Column widths, Add / Subtract / Multiply / Divide, and Skip
blanks. From code, one `applyEdit` (type: `XlsxPasteCellsEdit`) copies cells the same way, without the clipboard:

```js
await el.document.applyEdit(JSON.stringify({
  command: "pasteCells", from: { sheet: 0, range: "A1:D20" }, sheet: 1, row: 0, col: 0, mode: "link",
}));
```

### Excel PivotTables

Insert > PivotTable makes a report from the list around the active cell, on a new sheet or at a cell you
name. The PivotTable Fields pane beside the grid is laid out as in Excel: tick a field, or drag it into
Filters, Columns, Rows or Values; a value's menu has Value Field Settings (function, name, number format, and Show Values As: a share of a total, a running
total, or the difference from or share of another item).
The button on a field heading (Alt+Down on the keyboard) sorts and filters it, the boxes beside row items
fold them, and the PivotTable Analyze and PivotTable Design tabs hold Refresh, Change Data Source, layouts,
totals and the built-in styles. Group Field shows a column of dates by days, months, quarters or years, and a column of
numbers in equal steps. Calculated Field adds a formula over the other fields, such as `Profit/Sales`, worked out on every
line from the sums there, totals included. Every change is one undo step. As in Excel, editing the data changes nothing
until Refresh or Data > Refresh All.

The same from code, one `applyEdit` each (types: `XlsxCreatePivotTableEdit` and the ones beside it):

```js
await el.document.applyEdit(JSON.stringify({
  command: "createPivotTable", sheet: 0, source: "Sales!A1:F500",
  rows: ["Region"], columns: ["Quarter"], values: [{ field: "Sales", function: "sum", numberFormat: "#,##0" }],
}));
await el.document.applyEdit(JSON.stringify({ command: "refreshPivotTables", sheet: 0, all: true }));
// A margin, ages in tens, and a running total along them.
await el.document.applyEdit(JSON.stringify({
  command: "setPivotTable", sheet: 1, pivot: "PivotTable1",
  calculated: { Margin: "Profit/Sales" }, group: { Age: { by: 10 } }, rows: ["Age"],
  values: ["Margin", { field: "Sales", showAs: "runTotal", base: "Age", name: "Sales so far" }],
}));
```

`setPivotTable` changes fields, filters, layout and style, and `removePivotTable` takes a report off its
sheet. A report that would cover other cells is refused with `pivot_would_overwrite` until `replace: true`.

PivotTables that came with a file can be changed the same way. One that uses something Nitro does not work
out (an outside data source, groups made by hand, calculated items, ranks, a timeline) is shown as saved
and stays read-only, and the status bar says so. A report nobody changed keeps its parts byte for byte.
The cells of a report cannot be typed over ("We can't change this part of the PivotTable.", a `nitro-error`
with code `pivot_cell_read_only`). Inserting or deleting rows, columns or cells at or above a report's last
row or column is refused with `pivot_would_move`, although Excel allows it above or left of one, and so are
sort, filter, merge and fill over it. Renaming or removing a report that a PivotChart draws is refused too.

`getPivots()` lists every report with its source, fields and layout, in a read-only viewer too, and
`nitro-pivot-change` names the sheets (`detail.sheets`) whose reports changed, by a person, by code or by undo.

### Excel slicers

Insert > Slicer (also on the Table Design and PivotTable Analyze tabs) puts filter buttons on the sheet for the
fields you tick. A click shows one item, Ctrl+click adds one, Shift+click takes a run; Alt+S keeps several
pressed and Alt+C clears. A slicer moves, resizes and is deleted like a chart, and its Slicer tab holds the
styles, columns, order and settings. A PivotTable can be filtered by a field that is not in the report. In a
read-only viewer a table's slicer still filters what is shown; a PivotTable's needs the editor.

```js
await el.document.applyEdit(JSON.stringify({ command: "insertSlicer", sheet: 0, pivot: "PivotTable1", fields: ["Rep"] }));
await el.document.applyEdit(JSON.stringify({ command: "setSlicerItems", name: "Rep", items: ["Ann", "Bo"] }));
const { slicers } = await el.getSlicers(); // caption, field, buttons, which are pressed
```

To restyle them, set `--nx-slicer-bg`, `--nx-slicer-ink` and `--nx-slicer-border`, or use
`::part(slicer)`, `::part(slicer-header)` and `::part(slicer-button)`.

### Authenticated document URLs

`loadUrl(url, { headers })` adds headers to every request; `headers` may be a function
called per request. `loadUrl(url, { fetch: (url, init) => Response })` replaces `fetch`
(the hook receives the `init` Nitro built, including any `Range` header). In React pass
`headers` / `fetch` props next to a URL `file` (changing them does not reopen).
A throwing hook rejects the open with `code: "request_hook_failed"` and the thrown error
as `cause`; credentials are never logged or placed in Nitro error messages. Token
refresh is the host's job.

Cross-origin document URLs (an API host, S3 or a range-capable CDN) need that origin in
`connect-src` (otherwise `default-src 'self'` blocks the fetch), and the server must
answer CORS preflight for the `Authorization`/`Range` headers you send:

```http
Content-Security-Policy: ...; connect-src 'self' https://docs.example.com
```

### Stable `data-testid` contract

These attributes add no visible UI. Additions are compatible; renames/removals
are breaking changes. Query inside `viewer.shadowRoot` for the element surface
and shell, or the Office frame container for its chrome. IDs are scoped to that
container, not globally unique. Only mounted controls and painted cells exist;
offscreen virtualized cells, inactive ribbon panels and unopened menus may be absent.
Sheet/page/slide indices are zero-based; cell references are one-based A1.

| Control | Stable ID |
| --- | --- |
| Editing surface | `nitro-surface` |
| Find bar/input | `find-bar`, `find-input`, `find-status` |
| Ribbon tab | `ribbon-tab-home`, `ribbon-tab-view`, and `ribbon-tab-<lowercase tab>` |
| Ribbon command | `ribbon-command-<engine command or shell operation>`; menu-only controls use their lowercase hyphenated label |
| File menu/items | `file-menu`, `file-items`, `file-open`, `file-sample`, `file-save`, `file-close` |
| Status and items (Office frame) | `status`, `status-bar`, `status-position`, `status-find`, `status-<readout>` |
| Zoom (Office frame) | `zoom-control`, `zoom-input`, `zoom-zoom-in`, `zoom-zoom-out`, `zoom-reset` |
| Shell actions/zoom readout | `shell-<operation>`, `zoom-value` |
| Sheet tabs | `sheet-tabs` (Office frame), `sheet-tab-<index>` |
| Painted spreadsheet cell | `cell-A1`, `cell-B2`, etc. |
| Slide thumbnails/page tabs | `slide-thumb-<index>`, `page-tab-<index>` |
| Embedded toolbar/buttons | `embedded-toolbar`, `embedded-<lowercase hyphenated accessible label>` |

```js
const surface = viewer.shadowRoot.querySelector('[data-testid="nitro-surface"]');
const firstCell = viewer.shadowRoot.querySelector('[data-testid="cell-A1"]');
// Playwright pierces open shadow roots automatically:
// await page.getByTestId('cell-A1').click();
// await page.getByTestId('ribbon-tab-view').click();
```

The checked-in `scripts/e2e/host-api/testids.json` lists the required selectors
and ribbon commands by format/tab. `testids.py` guards all three formats in full
and embedded modes, including chrome replacement. The sample host is
`demo/host-api/csp.html`; its external scripts also drive the generated-fixture
round trips. `agent_fixtures.py` and `csp.py` exit non-zero on any failed check.

### Extension API

Custom ribbon commands, context-menu rows, side panes, `executeCommand` /
`queryCommandState` and typed events, versioned and lazily loaded: see
[docs/extension-api.md](https://github.com/jgridifier/nitro-xml/blob/main/docs/extension-api.md).
