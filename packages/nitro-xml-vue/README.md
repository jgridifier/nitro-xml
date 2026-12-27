<!-- SPDX-License-Identifier: MIT -->
# @nitro-xml/vue

Thin Vue 3 adapter for Nitro XML. It maps props and events onto `<nitro-xlsx|docx|pptx>` and holds no document logic. SSR-safe: nothing touches `window` at import or during server render, and the loader and WASM load in `onMounted`.

```vue
<script setup>
import { ref } from "vue";
import { NitroViewer } from "@nitro-xml/vue";
const viewer = ref(null); // template ref exposes the handle: viewer.value.save()
</script>

<template>
  <NitroViewer ref="viewer" src="/q3.xlsx" editable mode="embedded"
    @ready="..." @dirty-change="..." @hyperlink="..." @change="..." @error="..." />
</template>
```

| Prop | Notes |
|------|-------|
| `src` | URL string, `ArrayBuffer`, `Uint8Array`, `Blob` or `File` (the contract's `file`) |
| `file-name` | Required for raw bytes (format comes from the extension); also the name shown in `mode="view"` |
| `editable` | Default `false`; toggles live without reopening |
| `mode` | `"embedded"` (default, one compact toolbar), `"full"` (the whole Office frame: title bar, File, tabbed ribbon, status bar) or `"view"` (calm read-first viewer, docs/view-mode.md) |
| `view-actions` | `mode="view"` overflow menu: comma list of `download`, `print`, `edit` (`edit` adds "Open in editor"). An array is joined with `,`; element default `download,print` |
| `theme` | Preset name or `--nx-*` token map; kept in sync on change |
| `spellcheck` | Default `true`; `false` disables Word editor squiggles and never loads the dictionary |
| `gridlines` | `"show"` or `"hide"`: Excel sheets only; `hide` paints no gridlines (default follows each sheet's own View setting); view-only, never saved; the ribbon's Gridlines checkbox supersedes it. Toggles live |
| `headings` | `"show"` or `"hide"`: Excel sheets only; `hide` paints no row/column headings (default follows each sheet's own View setting); view-only, never saved; the ribbon's Headings checkbox supersedes it. Toggles live |
| `contextMenu` | `"app"` or `"browser"`: `"browser"` keeps the browser's own right-click menu, so none of Nitro's right-click or Shift+F10 menus open. Default `"app"`. Toggles live |
| `toolbar` | `mode="full"` only, `"office"` or `"plain"`: `"plain"` keeps the element's small built-in toolbar in place of the Office ribbon, for a host that draws its own. Default `"office"`. Toggles live |
| `spellchecker` | Host `check(words, lang)` replacing the built-in en-US dictionary |
| `commands`, `context-items`, `panes` | Extension API lists (custom ribbon buttons, right-click rows, side panes), diffed by `id`; a re-render that changes only a closure re-registers nothing. Registration errors surface as `error` |
| `active-pane` | Id of the extension pane to show; `null` closes it |
| `hide-commands`, `disable-commands` | Built-in command ids to hide from or disable in the ribbon |

Events: `ready(el)` (first paint), `progress({phase,loaded,total})` (at most once per animation frame), `load(el)` (everything loaded, after `ready`), `comment-change(NitroCommentChangeDetail)` (docx: a comment was added, replied to, edited, resolved, reopened or deleted), `slide-show(NitroSlideShowDetail)` (pptx: a show starts and ends), `error(NitroError)`, `change(bytes)` (save), `edit(NitroEditEvent)` (debounced `nitro-edit`), `dirty-change(dirty)`, `hyperlink({href,text})`, `spell-add({word,words})` (Add to Dictionary; persist host-side), `mode-change({readonly})`, `highlight-click({id,range})` (a painted host highlight was clicked), `selection-change`, `command-executed({id,format,custom,ok})`, `pane-change({id,open})` (Extension API), `request-edit(el)` (`mode="view"`: "Open in editor" was chosen; the component does nothing else), `command` (dormant until the element ships `nitro-command`, #590).

Handle (template ref): `element`, `save`, `applyEdit`, `getSelection`, `getContent`, `getRange`, `getNames`, `goTo`, `recentGoTo` and `goToSpecial` (xlsx only; they reject with the element's error code, e.g. `reference_invalid`, `no_cells`, `no_document`), `getComments`, `addComment`, `replyComment`, `resolveComment`, `deleteComment`, `getRevisions`, `acceptRevision`, `rejectRevision`, `acceptAll`, `rejectAll` (docx tracked changes), `getPosition`, `setPosition`, `reload`, `isDirty`, `startSlideShow({from?})` and `endSlideShow()` (pptx only; other formats reject with `code: "unsupported_format"`). Host highlights (xlsx): `setHighlights(list)`, `addHighlights(list)`, `removeHighlight(id)`, `clearHighlights()`, `getHighlights()` and `revealHighlight(id)`. Extension API: `executeCommand(id, args?)`, `queryCommandState(id)`, `openPane(id)` and `closePane()`; see [docs/extension-api.md](https://github.com/jgridifier/nitro-xml/blob/main/docs/extension-api.md). Calls before the document is open reject with `code: "NITRO_NOT_READY"`.

The names follow `packages/nitro-xml/wrapper-contract.json` (see `docs/wrapper-contract.md`); `test/parity.test.mjs` fails for any contract entry the component lacks. Vue 2 and a Nuxt module are out of scope.
