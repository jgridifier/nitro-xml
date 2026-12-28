<!-- SPDX-License-Identifier: MIT -->
# @nitro-xml/react

SSR-safe React binding for [`nitro-xml`](https://github.com/jgridifier/nitro-xml/blob/main/packages/nitro-xml/README.md).

After publication: `npm install @nitro-xml/react@0.2.0 nitro-xml@0.2.0 react react-dom`.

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


The host persists returned bytes. `onChange` reports the user's saves (Save, Ctrl+S), not every keystroke; `ref.current.save()` returns its bytes to you and does not fire it. Mount a new editor for a new document and disable save while it loads.

## Full editor

`mode="full"` shows the whole Office frame (title bar, File, tabbed ribbon, status bar) around the document, inside the box the wrapper has:

```tsx
<NitroViewer file={file} fileName="budget.xlsx" editable mode="full" style={{ height: 720 }}
  onChange={bytes => upload(bytes)} />
```

`toolbar="plain"` keeps the small built-in toolbar instead. Details, themes and custom buttons: [Full editor](https://github.com/jgridifier/nitro-xml/blob/main/packages/nitro-xml/README.md#full-editor).

## Props

Generated from [`wrapper-contract.json`](https://github.com/jgridifier/nitro-xml/blob/main/packages/nitro-xml/wrapper-contract.json) (`node scripts/gen-readme-props.mjs`).

<!-- contract:begin -->
| Prop | Type | Notes |
|------|------|--------|
| `file` | `ArrayBuffer \| Uint8Array \| Blob \| File \| string` | Bytes or URL |
| `fileName` | `string` | Required for raw bytes (format from extension); also the `file-name` attribute shown in `mode="view"` |
| `editable` | `boolean` | Default `false`; toggles live without reopening |
| `mode` | `"embedded" \| "full" \| "view"` | Maps to the web component `mode` attribute. `"embedded"` (default) is one compact toolbar, `"full"` the whole Office frame (title bar, File, tabbed ribbon, status bar), `"view"` the calm read-first viewer (docs/view-mode.md) |
| `viewActions` | `string[] \| string` | `mode="view"` overflow menu: comma list of `download`, `print`, `edit` (`edit` adds "Open in editor"). An array is joined with `,`; element default `download,print` |
| `theme` | `NitroTheme` | Preset name or `--nx-*` token map; kept in sync on change |
| `spellcheck` | `boolean` | Word editor squiggles; `false` disables them and never loads the dictionary |
| `gridlines` | `"show" \| "hide"` | Excel sheets: `hide` paints no gridlines (default follows each sheet's own View setting); view-only, never saved; the ribbon's Gridlines checkbox supersedes it. Toggles live |
| `headings` | `"show" \| "hide"` | Excel sheets: `hide` paints no row/column headings (default follows each sheet's own View setting); view-only, never saved; the ribbon's Headings checkbox supersedes it. Toggles live |
| `contextMenu` | `"app" \| "browser"` | `"browser"` keeps the browser's own right-click menu: none of Nitro's right-click or Shift+F10 menus open. Default `"app"`; toggles live |
| `toolbar` | `"office" \| "plain"` | `mode="full"` only: `"plain"` keeps the element's small built-in toolbar in place of the Office ribbon, for a host that draws its own. Default `"office"`; toggles live |
| `spellchecker` | `NitroSpellchecker` | Host `check(words, lang)` replaces the built-in en-US dictionary |
| `commands` | `NitroCommandDef[]` | Extension API: custom ribbon buttons and dropdowns (docs/extension-api.md). Diffed by `id`; closures may change without re-registering; registration errors go to `onError` |
| `contextItems` | `NitroContextItemDef[]` | Extension API: right-click rows shown while `when(ctx)` holds |
| `panes` | `NitroPaneDef[]` | Extension API: side panes with the Comments pane chrome |
| `activePane` | `string \| null` | Id of the extension pane to show; `null` closes it. A pane the user closes stays closed until this changes (`onPaneChange` reports it) |
| `hideCommands` | `NitroCommandId[]` | Built-in commands removed from the ribbon; they still run through `executeCommand` |
| `disableCommands` | `NitroCommandId[]` | Built-in commands disabled in the ribbon, shortcuts and `executeCommand` |
| `onReady` | `(el: HTMLElement) => void` | After open + first tick |
| `onProgress` | `(detail: { phase: "download" \| "init" \| "parse" \| "fonts" \| "layout"; loaded: number; total: number }) => void` | Load progress, at most once per animation frame |
| `onLoad` | `(el: HTMLElement) => void` | Everything is loaded (`onReady` fires earlier on first paint) |
| `onError` | `(error: NitroError) => void` | Open, paint, and save failures; `code`, `limit`, `actual`, `part` when available |
| `onChange` | `(bytes: Uint8Array) => void` | The user saved (Save, Ctrl+S); not every keystroke, and not `ref.current.save()`, which returns its bytes |
| `onEdit` | `(edit: NitroEditEvent) => void` | Debounced `nitro-edit`: which range/paragraph/shape changed |
| `onHighlightClick` | `(detail: NitroHighlightClickDetail) => void` | A painted host highlight was clicked (`{ id, range }`) |
| `onCommand` | `(e: CustomEvent<{ id: string; format: string }>) => void` | Every command dispatch (ribbon, shortcut, `execCommand`); cancelable with `preventDefault()` |
| `onDirtyChange` | `(dirty: boolean) => void` | Fires only when dirty flips |
| `onHyperlink` | `(link: { href: string; text: string }) => void` | Host-controlled link clicks |
| `onSpellAdd` | `(add: { word: string; words: string[] }) => void` | Add to Dictionary chosen; session-only in core, persist host-side |
| `onModeChange` | `(mode: { readonly: boolean }) => void` | After a live readonly transition finishes |
| `onSlideShow` | `(detail: NitroSlideShowDetail) => void` | pptx only: fires when a slide show starts and ends |
| `onCommentChange` | `(detail: NitroCommentChangeDetail) => void` | docx only: a comment was added, replied to, edited, resolved, reopened or deleted (`{ action, id, parentId? }`); fires for the host API and the comments pane, not for undo/redo |
| `onRequestEdit` | `(el: HTMLElement) => void` | `mode="view"` only: "Open in editor" was chosen. The element does nothing else; the host decides what editing means |
| `onSelectionChange` | `(detail: NitroSelectionChangeDetail) => void` | Extension API: the selection settled on something new; coarse (range, caret, shape count). Call `getSelection()` for the full snapshot |
| `onCommandExecuted` | `(detail: NitroCommandExecutedDetail) => void` | Extension API: a built-in or custom command finished (`{ id, format, custom, ok }`) |
| `onPaneChange` | `(detail: { id: string; open: boolean }) => void` | Extension API: an extension pane opened or closed (including by its close button) |

Ref handle (`NitroViewerHandle`):

| Member | Type | Notes |
|--------|------|--------|
| `element` | `HTMLElement \| null` | Underlying custom element (getter) |
| `save` | `() => Promise<Uint8Array>` | Rejects when not ready or readonly |
| `applyEdit` | `(spec: NitroEditCommand \| string \| object) => Promise<string>` |  |
| `setHighlights` | `(list: NitroHighlight[]) => Promise<NitroHighlightsResult>` |  |
| `addHighlights` | `(list: NitroHighlight[]) => Promise<NitroHighlightsResult>` |  |
| `removeHighlight` | `(id: string) => Promise<boolean>` |  |
| `clearHighlights` | `() => Promise<void>` |  |
| `getHighlights` | `() => NitroHighlight[]` |  |
| `revealHighlight` | `(id: string) => Promise<boolean>` |  |
| `getSelection` | `() => Promise<NitroSelection \| null>` |  |
| `getContent` | `(opts?: NitroContentOptions) => Promise<NitroContent>` | Document as `schema: 1` data (docx blocks and outline, pptx slides, xlsx sheet list); includes unsaved edits; read-only; rejects `no_document` |
| `getRange` | `(address: string, opts?: NitroRangeOptions) => Promise<NitroRange>` | xlsx only: values, formulas and number formats of `Sheet!A1:F200`, at most 50,000 cells per call (`truncated`, `nextRange`); rejects `bad_range`, `unsupported` on docx/pptx |
| `getNames` | `() => Promise<NitroDefinedName[]>` | xlsx only: the visible defined names the Name Box and Go To list; rejects `no_document` |
| `goTo` | `(target: string) => Promise<NitroGoTo>` | xlsx only: go to a name, A1 reference, range or `Sheet!ref`; rejects `reference_invalid`, `bad_argument`, `no_document` |
| `recentGoTo` | `() => Promise<string[]>` | xlsx only: the references Go To lists above the names (last four, most recent first, session only); rejects `no_document` |
| `goToSpecial` | `(spec: NitroGoToSpecial) => Promise<string[]>` | xlsx only: Excel's Go To Special; resolves to the selected ranges as A1 strings; rejects `no_cells`, `too_many_areas`, `bad_argument`, `no_document` |
| `getComments` | `() => Promise<NitroComments>` | docx only: comment threads in document order (`schema: 1`, with anchors, excerpts and replies); rejects `no_document`, `unsupported_format` on xlsx/pptx |
| `addComment` | `(opts: NitroAddCommentOptions) => Promise<NitroComment>` | docx only, editable: comment on a `range` or the current `selection`, authored as `reviewAuthor`; one undo step; rejects `read_only`, `no_document`, `bad_argument`, `comment_bad_range`, `unsupported_format` |
| `replyComment` | `(id: string, text: string) => Promise<NitroCommentReply>` | docx only, editable: reply in the thread holding `id`; rejects `comment_not_found`, `read_only`, `bad_argument`, `unsupported_format` |
| `resolveComment` | `(id: string, done?: boolean) => Promise<NitroComment>` | docx only, editable: resolve (default) or reopen (`done: false`) a thread; rejects `comment_not_found`, `read_only`, `unsupported_format` |
| `deleteComment` | `(id: string) => Promise<void>` | docx only, editable: delete a comment with its replies and anchors; rejects `comment_not_found`, `read_only`, `unsupported_format` |
| `getRevisions` | `() => Promise<NitroRevisions>` | docx only: tracked changes (insertions, deletions, formatting, paragraph marks) as `schema: 1` JSON in document order; works read-only; rejects `no_document`, `unsupported` on xlsx/pptx |
| `acceptRevision` | `(id: string) => Promise<void>` | docx only: accept one change by `getRevisions()` id, one undo step; rejects `read_only`, `revision_not_found`, `revision_unresolvable`, `bad_argument`, `no_document` |
| `rejectRevision` | `(id: string) => Promise<void>` | docx only: reject one change by id, one undo step; same rejections as `acceptRevision` |
| `acceptAll` | `() => Promise<void>` | docx only: accept every change, one undo step; rejects `no_revisions` when none, plus the `acceptRevision` codes |
| `rejectAll` | `() => Promise<void>` | docx only: reject every change, one undo step; same rejections as `acceptAll` |
| `getPosition` | `() => NitroPosition` |  |
| `setPosition` | `(pos: NitroPositionInput) => Promise<void>` |  |
| `reload` | `(bytes: ArrayBuffer \| Uint8Array, opts?: { keepPosition?: boolean; name?: string }) => Promise<void>` |  |
| `isDirty` | `() => boolean` | True when the document has unsaved edits; false before load or in read-only mode. Pair with `onDirtyChange` |
| `startSlideShow` | `(opts?: { from?: number }) => Promise<void>` | pptx only; rejects with NitroError on other formats |
| `endSlideShow` | `() => Promise<void>` | pptx only; rejects with NitroError on other formats |
| `executeCommand` | `(id: NitroCommandId \| string, args?: unknown) => Promise<NitroCommandResult>` | Run a built-in or registered command; built-ins take no `args`. Rejects `unknown_command`, `readonly`, `disabled`, `bad_argument`, `no_document` |
| `queryCommandState` | `(id: NitroCommandId \| string) => Promise<NitroCommandState>` | `{ id, available, enabled, pressed, value }` from the live ribbon |
| `openPane` | `(id: string) => Promise<void>` | Open a registered extension pane; rejects `unknown_pane` |
| `closePane` | `(id?: string) => Promise<void>` | Close the open extension pane |

<!-- contract:end -->

WASM and custom elements load only inside `useEffect` — safe to import from
RSC / SSR bundles (no `window` at module top level).

## Theming

The viewer chrome (ribbon, title bar, panes, status bar, formula bar, menus, dialogs, grid popups) is styled only
through `--nx-*` CSS custom properties, so a host app restyles it without forking CSS. The painted document
(slide, sheet cells, page) is never recoloured. Full reference: [docs/theme.md](https://github.com/jgridifier/nitro-xml/blob/main/docs/theme.md).

```tsx
<NitroViewer file={url} theme="dark" />                          {/* 'office' | 'quiet' | 'dark' */}
<NitroViewer file={url} theme={{ accent: "#0b6e4f" }} />          {/* any subset of tokens */}
<NitroViewer file={url} theme={hostTokens} className="viewer" />  {/* custom map: see examples/vite-react/foreign-theme.html */}
```

`theme` updates live when it changes; drop it (or pass `undefined`) to clear. Keys may be `accent`, `--nx-accent` or
camelCase (`fontSans`). **Use `theme`**: it styles the whole chrome, including the ribbon, formula bar and toolbars
that the WASM core renders (the loader re-points the core's own variables at the tokens while a theme is set).
`className` and `style` reach the wrapper `<div>`, and `--nx-*` custom properties set there inherit into the viewer
(`style={{ "--nx-bg": "#1b2230" } as React.CSSProperties}`; the cast is needed for the type), but without `theme`
they only reach the Excel grid's popups/headers and the embedded toolbar, not the core ribbon. Do not set the same
token through both `theme` and `style`; `theme` wins.

| Token | Role |
| --- | --- |
| `--nx-ink` | Primary text, icons |
| `--nx-ink-muted` | Secondary text, group labels |
| `--nx-bg` | Ribbon / panel / popup surface |
| `--nx-bg-subtle` | Tab strip, status bar, embedded toolbar, formula bar, grid headers |
| `--nx-border` | Hairlines |
| `--nx-accent` | Active tab, File tab, focus ring, pressed state |
| `--nx-accent-contrast` | Text on accent |
| `--nx-sel` | Selected / open-menu background |
| `--nx-font-sans` | Chrome typeface |
| `--nx-radius` | Control corner radius (popups use +2 px) |
| `--nx-titlebar`, `--nx-titlebar-ink` | Title bar fill and text (default: accent / accent-contrast) |
| `--nx-canvas` | Backdrop behind pages and slides |
| `--nx-shadow` | Popup shadow (optional) |

The minimal custom theme is `accent`, `ink`, `bg` and `font-sans`; hover fills derive from them. Dialog and
dropdown surfaces in the Excel grid read the same tokens (the grid's own `--xve-*` variables, listed in the
`nitro-xml` README, still win when set).

## Peer deps

`react`, `react-dom` (≥18). Runtime dependency: `nitro-xml ^0.2.0`.

## Editing with `ref.current.applyEdit`

`applyEdit(spec)` runs one edit command headlessly (the same path the ribbon uses, so it is undoable
and marks the document dirty). `spec` is an object (or its JSON string) with a `command` id plus that
command's arguments. All indexes are 0-based. Types: `NitroEditCommand` (`nitro-xml/loader`, re-exported types via `NitroViewerHandle`).

```ts
// xlsx
await ref.current!.applyEdit({ command: "setCellInput", sheet: 0, row: 0, col: 0, text: "=SUM(B1:B3)" });
// docx
await ref.current!.applyEdit({ command: "setRunFormatting", blockIndex: 2, runIndex: 0, bold: true });
// pptx
await ref.current!.applyEdit({ command: "setShapeText", slideIndex: 0, elementIndex: 1, text: "Q4 results" });
```

It resolves to a JSON string; parse it as `NitroEditResult`:
`{"save":false,"ribbonAction":null,...}` (`save` is `true` only for `file.save`; further keys are
chrome updates for host UIs and may grow). Failures reject; a failed command is rolled back whole.

| Format | Command ids (`command`) |
|--------|-------------------------|
| xlsx | `setCellInput`, `setCellValue`, `applyStyle`, `applyCellStyle`, `addSheet`, `renameSheet`, `deleteSheet`, `insertRows`, `deleteRows`, `insertColumns`, `deleteColumns` |
| docx | `setParagraphText`, `setRunFormatting`, `setParagraphAlign`, `setTableCellText`, `insertTableRow`, `deleteTableRow`, `insertTableColumn`, `deleteTableColumn`, `acceptRevision`, `rejectRevision`, `acceptAllRevisions`, `rejectAllRevisions`, `addComment`, `replyToComment`, `resolveComment`, `deleteComment` |
| pptx | `setShapeText`, `patchShapeGeometry`, `setShapeTextStyle`, `setShapeRunStyle`, `setShapeParagraphAlign`, `setShapeBullets`, `setShapeAutofit`, `addShape`, `addEquation`, `setEquation`, `addSmartArt`, `setSmartArt`, `deleteShape`, `duplicateShape`, `bringForward`, `sendBackward`, `bringToFront`, `sendToBack`, `groupShapes`, `ungroupShapes`, `setShapeFill`, `setShapeLine`, `addSlide`, `deleteSlide`, `duplicateSlide`, `reorderSlide`, `setNotesText`, `setSlideCellText`, `insertSlideTableRow`, `deleteSlideTableRow`, `insertSlideTableColumn`, `deleteSlideTableColumn` |

Ribbon ids such as `home.bold`, `edit.undo` and `file.save` also work; some differ from the corpus ops
(for example `insert.move-slide-to`). Required and optional arguments per command are in
[`edits/schema.json`](https://github.com/jgridifier/nitro-xml/blob/main/edits/schema.json) and the
`*EditCommand` types. An unknown `command` rejects with
`unsupported edit op \`x\`; valid ops for this document: ...`, and a spec that is not valid JSON rejects with
`applyEdit: spec is not valid JSON: ...`.

## Example

See [`examples/vite-react`](https://github.com/jgridifier/nitro-xml/blob/main/examples/vite-react) (Vite + Playwright open /
edit / save for xlsx, docx, pptx).

Failed imperative saves reject as well as notifying `onError`. Element `loadBuffer`, `loadFile`, and `loadUrl` reject on open failure and emit an `error` CustomEvent (`detail` is the error). Size limits use the existing `input_too_large`, `part_too_large`, `total_too_large`, `too_many_parts`, and `compression_ratio` codes. Worker requests exceeding the existing 120-second harness ceiling terminate the worker and reject with `NITRO_TIMEOUT` (milliseconds). VBA parts are preserved as opaque package data and are never executed.

## Extension API

`commands`, `contextItems`, `panes`, `activePane`, `hideCommands` and `disableCommands` are declarative: pass lists and the wrapper registers, updates and disposes entries by `id`. Closures may change on every render without re-registering. Registration errors reach `onError`. The ref exposes `executeCommand`, `queryCommandState`, `openPane` and `closePane`. See [docs/extension-api.md](https://github.com/jgridifier/nitro-xml/blob/main/docs/extension-api.md) and [`examples/vite-react`](https://github.com/jgridifier/nitro-xml/blob/main/examples/vite-react).

## Host API

See the [Nitro XML Host API](https://github.com/jgridifier/nitro-xml/blob/main/packages/nitro-xml/README.md#host-api) for element
signatures, event details, examples, and current selection limitations,
including position, reload and live readonly APIs.

See the shared [Host API contract](https://github.com/jgridifier/nitro-xml/blob/main/packages/nitro-xml/README.md#host-api) for CSP, `nitro-hyperlink` event details, font options, examples and stable `data-testid` selectors.
