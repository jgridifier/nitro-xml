<!-- SPDX-License-Identifier: MIT -->
# @nitro-xml/angular

Standalone Angular (17+) `<nitro-viewer>` for Nitro XML (xlsx, docx, pptx). SSR-safe and zoneless-safe: nothing touches `window`/`document` at import, and the element and WASM load only in the browser.

```ts
import { Component, ViewChild } from "@angular/core";
import { NitroViewerComponent } from "@nitro-xml/angular";

@Component({
  standalone: true,
  imports: [NitroViewerComponent],
  template: `<nitro-viewer #v [file]="url" fileName="report.xlsx" [editable]="true"
    (nitroReady)="ready = true" (nitroError)="onError($event)" style="height: 600px" />`,
})
export class AppComponent {
  @ViewChild("v") viewer!: NitroViewerComponent;
  url = "/report.xlsx";
  async save() { return this.viewer.save(); }
}
```

The component instance is the typed handle (`@ViewChild`). Outputs are the contract event names with an `on` → `nitro` prefix (`onDirtyChange` → `nitroDirtyChange`): bare `error`/`change` would also catch the element's own bubbling DOM events. Outputs emit inside `NgZone`. Not-ready handle calls throw with `code: "NITRO_NOT_READY"`.

Inputs and outputs (from `packages/nitro-xml/wrapper-contract.json`, see `docs/wrapper-contract.md`):

| Contract name | Angular | Notes |
|---|---|---|
| `file` | `[file]` | Bytes, Blob, File or URL |
| `fileName` | `[fileName]` | Required for raw bytes (format from extension); also the `file-name` attribute shown in `mode="view"` |
| `editable` | `[editable]` | Default `false`; toggles live without reopening |
| `mode` | `[mode]` | `"embedded"` (default, one compact toolbar), `"full"` (the whole Office frame: title bar, File, tabbed ribbon, status bar) or `"view"` (calm read-first viewer, docs/view-mode.md) |
| `viewActions` | `[viewActions]` | `mode="view"` overflow menu: comma list of `download`, `print`, `edit` (`edit` adds "Open in editor"). An array is joined with `,`; element default `download,print` |
| `gridlines` | `[gridlines]` | Excel: `"show"` or `"hide"`; unset follows each sheet's View setting. View-only, never saved; the ribbon checkbox supersedes it. Toggles live |
| `headings` | `[headings]` | Excel: `"show"` or `"hide"` row/column headings; same rules as `gridlines` |
| `contextMenu` | `[contextMenu]` | `"browser"` keeps the browser's own right-click menu: none of Nitro's right-click or Shift+F10 menus open. Default `"app"` |
| `toolbar` | `[toolbar]` | `mode="full"` only: `"plain"` keeps the element's small built-in toolbar in place of the Office ribbon, for a host that draws its own. Default `"office"`. Toggles live |
| `theme` | `[theme]` | Preset name or `--nx-*` token map |
| `spellcheck` | `[spellcheck]` | Default `true`; `false` disables Word editor squiggles and never loads the dictionary |
| `spellchecker` | `[spellchecker]` | Host `check(words, lang)` replaces the built-in en-US dictionary |
| `commands` | `[commands]` | Extension API: custom ribbon buttons and dropdowns (docs/extension-api.md). Diffed by `id`; closures may change without re-registering; registration errors go to `nitroError` |
| `contextItems` | `[contextItems]` | Extension API: right-click rows shown while `when(ctx)` holds |
| `panes` | `[panes]` | Extension API: side panes with the Comments pane chrome |
| `activePane` | `[activePane]` | Id of the extension pane to show; `null` closes it |
| `hideCommands` | `[hideCommands]` | Built-in commands removed from the ribbon; they still run through `executeCommand` |
| `disableCommands` | `[disableCommands]` | Built-in commands disabled in the ribbon, shortcuts and `executeCommand` |
| `onReady` | `nitroReady` — `(nitroReady)` | After open + first tick |
| `onProgress` | `nitroProgress` — `(nitroProgress)` | `{ phase, loaded, total }`, at most once per animation frame |
| `onLoad` | `nitroLoad` — `(nitroLoad)` | Everything loaded (`nitroReady` fires earlier, on first paint) |
| `onError` | `nitroError` — `(nitroError)` | `NitroError` with `code` |
| `onChange` | `nitroChange` — `(nitroChange)` | Saved bytes |
| `onEdit` | `nitroEdit` — `(nitroEdit)` | Debounced `nitro-edit`: which range/paragraph/shape changed |
| `onDirtyChange` | `nitroDirtyChange` — `(nitroDirtyChange)` | Fires only when dirty flips |
| `onHyperlink` | `nitroHyperlink` — `(nitroHyperlink)` | `{ href, text }` |
| `onSpellAdd` | `nitroSpellAdd` — `(nitroSpellAdd)` | `{ word, words }`; Add to Dictionary chosen, persist host-side |
| `onSlideShow` | `nitroSlideShow` — `(nitroSlideShow)` | pptx only: a slide show started or ended |
| `onCommentChange` | `nitroCommentChange` — `(nitroCommentChange)` | docx only: a comment was added, replied to, edited, resolved, reopened or deleted |
| `onCommand` | `nitroCommand` — `(nitroCommand)` | Every command dispatch (ribbon, shortcut, `execCommand`); receives the `CustomEvent<{ id, format }>` itself, cancelable with `preventDefault()` |
| `onHighlightClick` | `nitroHighlightClick` — `(nitroHighlightClick)` | A painted host highlight was clicked: `{ id, range }` |
| `onModeChange` | `nitroModeChange` — `(nitroModeChange)` | `{ readonly }` |
| `onSelectionChange` | `nitroSelectionChange` — `(nitroSelectionChange)` | The selection settled on something new; coarse (`getSelection()` has the full snapshot) |
| `onCommandExecuted` | `nitroCommandExecuted` — `(nitroCommandExecuted)` | A built-in or custom command finished: `{ id, format, custom, ok }` |
| `onPaneChange` | `nitroPaneChange` — `(nitroPaneChange)` | An extension pane opened or closed: `{ id, open }` |
| `onRequestEdit` | `nitroRequestEdit` — `(nitroRequestEdit)` | `mode="view"` only: "Open in editor" was chosen; emits the element (`HTMLElement`). The viewer does nothing else |

Handle methods: `element`, `save`, `applyEdit`, `getSelection`, `getContent`, `getRange`, `getNames`, `goTo`, `recentGoTo` and `goToSpecial` (xlsx only; they reject with the element's error code, e.g. `reference_invalid`, `no_cells`, `no_document`), `getComments`, `addComment`, `replyComment`, `resolveComment`, `deleteComment`, `getRevisions`, `acceptRevision`, `rejectRevision`, `acceptAll`, `rejectAll` (docx tracked changes), `getPosition`, `setPosition`, `reload`, `isDirty` (false before load or read-only), `setHighlights`, `addHighlights`, `removeHighlight`, `clearHighlights`, `getHighlights`, `executeCommand` (built-ins take no `args`), `queryCommandState`, `openPane` and `closePane` (Extension API, [docs/extension-api.md](https://github.com/jgridifier/nitro-xml/blob/main/docs/extension-api.md)), `revealHighlight` (host highlights; reject with `NITRO_NOT_READY` before load), `startSlideShow` (`{ from? }`) and `endSlideShow` (pptx only; other formats reject with `code: "unsupported_format"`).
