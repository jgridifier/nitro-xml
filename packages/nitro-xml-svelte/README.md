# @nitro-xml/svelte

SSR-safe Svelte 5 `<NitroViewer>` for Nitro XML (xlsx, docx, pptx). Props and callbacks follow the shared wrapper contract (`packages/nitro-xml/wrapper-contract.json`, docs/wrapper-contract.md). Svelte 4 is not supported.

```svelte
<script>
  import { NitroViewer } from "@nitro-xml/svelte";
  let viewer;
  let dirty = false;
</script>

<NitroViewer
  bind:this={viewer}
  file="/report.xlsx"
  editable
  onDirtyChange={(d) => (dirty = d)}
  onChange={(bytes) => console.log("saved", bytes.length)}
/>
<button onclick={() => viewer.save()}>Save</button>
```

The loader and WASM are imported inside `$effect`, so the component renders an empty host `<div>` on the server and loads in the browser only (SvelteKit SSR safe). The package ships `.svelte` source; your bundler needs `@sveltejs/vite-plugin-svelte` (SvelteKit includes it).

## Props and callbacks

| Prop | Type | Notes |
|------|------|-------|
| `file` | `ArrayBuffer \| Uint8Array \| Blob \| File \| string` | Bytes or URL |
| `fileName` | `string` | Required for raw bytes (format from extension); also the `file-name` attribute shown in `mode="view"` |
| `editable` | `boolean` | Default `false`; toggles live without reopening |
| `mode` | `"embedded" \| "full" \| "view"` | Maps to the web component `mode` attribute. `"embedded"` (default) is one compact toolbar, `"full"` the whole Office frame (title bar, File, tabbed ribbon, status bar), `"view"` the calm read-first viewer (docs/view-mode.md) |
| `viewActions` | `string[] \| string` | `mode="view"` overflow menu: comma list of `download`, `print`, `edit` (`edit` adds "Open in editor"). An array is joined with `,`; element default `download,print` |
| `theme` | `NitroTheme` | Preset name or `--nx-*` token map; kept in sync on change |
| `spellcheck` | `boolean` | Word editor squiggles; `false` disables them and never loads the dictionary |
| `gridlines` | `"show" \| "hide"` | Excel sheets: `hide` paints no gridlines (default follows each sheet's own View setting); view-only, never saved; the ribbon's Gridlines checkbox supersedes it. Toggles live |
| `headings` | `"show" \| "hide"` | Excel sheets: `hide` paints no row/column headings (default follows each sheet's own View setting); view-only, never saved; the ribbon's Headings checkbox supersedes it. Toggles live |
| `contextMenu` | `"app" \| "browser"` | `"browser"` keeps the browser's own right-click menu: none of Nitro's right-click or Shift+F10 menus open. Default `"app"`. Toggles live |
| `toolbar` | `"office" \| "plain"` | `mode="full"` only: `"plain"` keeps the element's small built-in toolbar in place of the Office ribbon, for a host that draws its own. Default `"office"`. Toggles live |
| `spellchecker` | `NitroSpellchecker` | Host `check(words, lang)` replaces the built-in en-US dictionary |
| `commands` | `NitroCommandDef[]` | Extension API: custom ribbon buttons and dropdowns (docs/extension-api.md). Diffed by `id`; closures may change without re-registering; registration errors go to `onError` |
| `contextItems` | `NitroContextItemDef[]` | Extension API: right-click rows shown while `when(ctx)` holds |
| `panes` | `NitroPaneDef[]` | Extension API: side panes with the Comments pane chrome |
| `activePane` | `string \| null` | Id of the extension pane to show; `null` closes it |
| `hideCommands` | `NitroCommandId[]` | Built-in commands removed from the ribbon; they still run through `executeCommand` |
| `disableCommands` | `NitroCommandId[]` | Built-in commands disabled in the ribbon, shortcuts and `executeCommand` |
| `onSelectionChange` | `(detail: NitroSelectionChangeDetail) => void` | The selection settled on something new; coarse (`getSelection()` has the full snapshot) |
| `onCommandExecuted` | `(detail: NitroCommandExecutedDetail) => void` | A built-in or custom command finished: `{ id, format, custom, ok }` |
| `onPaneChange` | `(detail: NitroPaneDetail) => void` | An extension pane opened or closed: `{ id, open }` |
| `onReady` | `(el: HTMLElement) => void` | After open + first tick |
| `onProgress` | `(detail: { phase: "download" \| "init" \| "parse" \| "fonts" \| "layout"; loaded: number; total: number }) => void` | Load progress, at most once per animation frame |
| `onLoad` | `(el: HTMLElement) => void` | Everything is loaded (`onReady` fires earlier on first paint) |
| `onError` | `(error: NitroError) => void` | Open, paint, and save failures; `code`, `limit`, `actual`, `part` when available |
| `onChange` | `(bytes: Uint8Array) => void` | The user saved (Save, Ctrl+S); not every keystroke, and not `save()`, which returns its bytes |
| `onEdit` | `(edit: NitroEditEvent) => void` | Debounced `nitro-edit`: which range/paragraph/shape changed |
| `onDirtyChange` | `(dirty: boolean) => void` | Fires only when dirty flips |
| `onHyperlink` | `(link: { href: string; text: string }) => void` | Host-controlled link clicks |
| `onSpellAdd` | `(add: { word: string; words: string[] }) => void` | Add to Dictionary chosen; session-only in core, persist host-side |
| `onCommand` | `(e: CustomEvent<{ id: string; format: string }>) => void` | Every command dispatch (ribbon, shortcut, `execCommand`); receives the event itself, cancelable with `preventDefault()` |
| `onHighlightClick` | `(detail: NitroHighlightClickDetail) => void` | A painted host highlight was clicked (`{ id, range }`) |
| `onSlideShow` | `(detail: NitroSlideShowDetail) => void` | pptx only: a slide show started or ended |
| `onCommentChange` | `(detail: NitroCommentChangeDetail) => void` | docx only: a comment was added, replied to, edited, resolved, reopened or deleted (`{ action, id, parentId? }`) |
| `onModeChange` | `(mode: { readonly: boolean }) => void` | After a live readonly transition finishes |
| `onRequestEdit` | `(el: HTMLElement) => void` | `mode="view"` only: "Open in editor" was chosen. The element does nothing else; the host decides what editing means |
| `class`, `style` | `string` | Applied to the host `<div>` |

## `bind:this` handle

| Member | Type | Notes |
|--------|------|-------|
| `element` | `HTMLElement \| null` | Underlying custom element (read-only by convention) |
| `save` | `() => Promise<Uint8Array>` | Rejects when not ready or readonly |
| `applyEdit` | `(spec: string \| object) => Promise<string>` | |
| `getSelection` | `() => Promise<NitroSelection \| null>` | |
| `getContent` | `(opts?: NitroContentOptions) => Promise<NitroContent>` | Document as `schema: 1` data, with unsaved edits; read-only; rejects `no_document` |
| `getRange` | `(address: string, opts?: NitroRangeOptions) => Promise<NitroRange>` | xlsx only; rejects `bad_range`, `unsupported` on docx/pptx |
| `getNames` | `() => Promise<NitroDefinedName[]>` | xlsx only: the visible defined names the Name Box and Go To list; rejects `no_document` |
| `goTo` | `(target: string) => Promise<NitroGoTo>` | xlsx only: go to a name, A1 reference, range or `Sheet!ref`; rejects `reference_invalid`, `bad_argument`, `no_document` |
| `recentGoTo` | `() => Promise<string[]>` | xlsx only: the references Go To lists above the names (last four, most recent first, session only); rejects `no_document` |
| `goToSpecial` | `(spec: NitroGoToSpecial) => Promise<string[]>` | xlsx only: Excel's Go To Special; resolves to the selected ranges; rejects `no_cells`, `too_many_areas`, `bad_argument`, `no_document` |
| `getComments` | `() => Promise<NitroComments>` | docx only: comment threads in document order; rejects `no_document`, `unsupported_format` on xlsx/pptx |
| `addComment` | `(opts: NitroAddCommentOptions) => Promise<NitroComment>` | docx only, editable: comment on `range` or the selection; rejects `read_only`, `bad_argument`, `comment_bad_range` |
| `replyComment` | `(id: string, text: string) => Promise<NitroCommentReply>` | docx only, editable; rejects `comment_not_found`, `read_only` |
| `resolveComment` | `(id: string, done?: boolean) => Promise<NitroComment>` | docx only, editable: resolve (default) or reopen; rejects `comment_not_found`, `read_only` |
| `deleteComment` | `(id: string) => Promise<void>` | docx only, editable: removes the comment, its replies and anchors; rejects `comment_not_found`, `read_only` |
| `getRevisions` | `() => Promise<NitroRevisions>` | docx only: tracked changes as `schema: 1` data, in document order; works read-only; rejects `no_document`, `unsupported` on xlsx/pptx |
| `acceptRevision` | `(id: string) => Promise<void>` | docx only: accept one change by `getRevisions()` id, one undo step; rejects `read_only`, `revision_not_found`, `revision_unresolvable`, `bad_argument` |
| `rejectRevision` | `(id: string) => Promise<void>` | docx only: reject one change by id, one undo step; same rejections |
| `acceptAll` | `() => Promise<void>` | docx only: accept every change, one undo step; rejects `no_revisions` when none |
| `rejectAll` | `() => Promise<void>` | docx only: reject every change, one undo step; rejects `no_revisions` when none |
| `executeCommand` | `(id: NitroCommandId \| string, args?: unknown) => Promise<NitroCommandResult>` | Run a built-in or registered command; built-ins take no `args`; rejects `unknown_command`, `readonly`, `disabled`, `bad_argument`, `no_document` |
| `queryCommandState` | `(id: NitroCommandId \| string) => Promise<NitroCommandState>` | `{ id, available, enabled, pressed, value }` from the live ribbon |
| `openPane` | `(id: string) => Promise<void>` | Open a registered extension pane; rejects `unknown_pane` |
| `closePane` | `(id?: string) => Promise<void>` | Close the open extension pane |
| `getPosition` | `() => NitroPosition` | |
| `setPosition` | `(pos: NitroPositionInput) => Promise<void>` | |
| `reload` | `(bytes, opts?: { keepPosition?: boolean; name?: string }) => Promise<void>` | |
| `isDirty` | `() => boolean` | False before load or in read-only mode; pair with `onDirtyChange` |
| `startSlideShow` | `(opts?: { from?: number }) => Promise<void>` | pptx only; other formats reject with `code: "unsupported_format"` |
| `endSlideShow` | `() => Promise<void>` | pptx only; other formats reject with `code: "unsupported_format"` |
| `setHighlights` | `(list: NitroHighlight[]) => Promise<NitroHighlightsResult>` | xlsx: replace active highlights; never dirties the document |
| `addHighlights` | `(list: NitroHighlight[]) => Promise<NitroHighlightsResult>` | Add or update by `id` |
| `removeHighlight` | `(id: string) => Promise<boolean>` | |
| `clearHighlights` | `() => Promise<void>` | |
| `getHighlights` | `() => NitroHighlight[]` | `[]` before load |
| `revealHighlight` | `(id: string) => Promise<boolean>` | Switch sheet and scroll the highlight into view |

