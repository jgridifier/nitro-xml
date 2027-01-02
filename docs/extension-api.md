<!-- SPDX-License-Identifier: MIT -->
# Extension API (v1)

Build on `<nitro-xlsx>`, `<nitro-docx>` and `<nitro-pptx>` without forking them: add ribbon buttons and menus, right-click rows and side panes, run and query built-in commands, and listen to typed events. The API is versioned (`el.extensionApiVersion === 1`); a breaking change ships as version 2 beside it, never in place. Types ship in `nitro-xml` (`loader/extension.d.ts`, re-exported from `nitro-xml` and `nitro-xml/loader`).

Everything is loaded on demand: the first call fetches one small chunk, so the eager loader budget is unchanged. For that reason **every method returns a Promise**. An invalid registration **rejects with a `NitroError`** whose `code` and message name the problem; nothing is ignored silently. Await the call (or `.catch` it) in your own code.

Runnable examples, each a "Send to review" ribbon button plus a headings pane: [`demo/host-api/extension-api.html`](../demo/host-api/extension-api.html) (vanilla; `?f=docx|xlsx|pptx`), [`examples/vite-react`](../examples/vite-react), [`examples/vite-vue`](../examples/vite-vue), [`examples/sveltekit`](../examples/sveltekit) and [`examples/angular`](../examples/angular).

```js
const el = document.querySelector("nitro-docx");          // readonly="false" for editing commands
await el.registerCommand({ id: "acme.send-review", label: "Send to review", onClick: (ctx) => send(ctx) });
```

## Where things render

With `mode="full"` the element draws the Office frame, and custom commands render on its Home tab, in the group they name or in "Actions". The plain toolbar (no `mode`, or `toolbar="plain"`) and embedded mode draw them too: `<nitro-xlsx>` has a tabbed ribbon with one tab, Home, split into groups; `<nitro-docx>` and `<nitro-pptx>` have a flat toolbar; `mode="embedded"` has its own compact toolbar. `tab` and `group` apply to the Office frame and the xlsx Home tab; elsewhere every custom command joins the "Actions" group. A frame a host mounts itself (`mountOffice` in `loader/lazy/ribbon`, as the demo pages do) is a separate host-side UI that hides the element's ribbon; it does not draw custom commands, but `executeCommand`, shortcuts, menus, panes and events work under it.

## Ribbon commands

```js
const reg = await el.registerCommand({
  id: "acme.send-review",            // namespaced, lowercase; built-in namespaces (home., insert., ...) are refused
  label: "Send to review",
  tooltip: "Send this document to the review queue",
  icon: '<svg viewBox="0 0 24 24"><path d="M4 12l16-8-6 16-3-6z" fill="none" stroke="currentColor" stroke-width="2"/></svg>',
  tab: "home", group: "Review",      // xlsx Home tab; the group is matched by name or created
  shortcut: "Mod+Alt+R",             // Mod = Cmd on Apple, Ctrl elsewhere
  editing: true,                     // default: disabled while read-only
  enabled: (ctx) => !!ctx.selection && !ctx.selection.collapsed,
  pressed: (ctx) => queue.has(ctx.element),
  onClick: async (ctx) => { await send(await ctx.element.getContent()); },
});
reg.dispose();                       // removes the button and the shortcut
```

A button with a dropdown gives `menu` instead of `onClick`:

```js
await el.registerCommand({
  id: "acme.export", label: "Export",
  menu: [
    { id: "pdf", label: "As PDF", onClick: (ctx) => exportAs("pdf", ctx) },
    { id: "csv", label: "As CSV", enabled: (ctx) => ctx.format === "xlsx", onClick: (ctx) => exportAs("csv", ctx) },
  ],
});
```

Rules, each enforced with a rejection:

| Problem | Code |
| --- | --- |
| id not namespaced like `acme.send-review`, label empty, `onClick` missing (or both `onClick` and `menu`) | `bad_extension` |
| id already registered (commands, context items and panes share one id space), or uses a built-in namespace | `duplicate_id` |
| shortcut not `Mod+Alt+K`-shaped, or a bare key without Mod/Alt (F-keys are allowed) | `bad_extension` |
| shortcut already a built-in (see [SHORTCUTS.md](SHORTCUTS.md)) or another custom command | `shortcut_conflict` |
| `tab` other than `"home"` | `bad_tab` |
| `icon` not an `<svg>` string (scripts, event handlers and external references are stripped from a valid one) | `bad_icon` |

`enabled` and `pressed` run whenever the selection, the dirty state, the mode or a command changes, and read `ctx = { element, format, readonly, selection }`. A callback that throws makes the control inert and fires an `error` event (`code: "extension_callback"`); it never breaks the ribbon. A click, a shortcut and `executeCommand` all go through `nitro-command` (cancelable) and end in `nitro-commandexecuted`.

### Hide or disable built-in commands

```js
await el.configureCommands({ hide: ["insert.picture", "home.paste-special"], disable: ["file.save"] });
```

`hide` removes the control; the command still runs through `executeCommand`. `disable` greys it out and blocks the ribbon, the shortcut and `executeCommand` (rejects `disabled`). Each call replaces the previous sets; an unknown id rejects and changes nothing. Valid ids are in [COMMANDS.md](COMMANDS.md), generated from the engine's command tables.

## Context-menu items

```js
await el.registerContextItem({
  id: "acme.copy-as-quote",
  label: "Copy as quote",
  area: ["cell", "shape", "text"],                              // optional; omit for every menu
  when: (ctx) => !!ctx.selection && !ctx.selection.collapsed,   // evaluated each time the menu opens
  onClick: (ctx) => navigator.clipboard.writeText(`> ${ctx.selection.text || ctx.selection.range}`),
});
```

| Format | Menus (`area`) | Notes |
| --- | --- | --- |
| xlsx | `cell`, `row`, `col` | rows join the built-in menu after a separator |
| pptx | `shape`, `slide` | not shown while a text box is being edited (the browser menu stays there) |
| docx | `text` | rows come after the built-in ones in the full ribbon. In the other toolbars docx has no menu of its own: yours opens only when a row applies, otherwise the browser menu (with spelling suggestions) is left alone |

`ctx.area` names the menu. A throwing `when` hides the row and fires an `error` event.

## Side panes

```js
const headings = await el.registerPane({
  id: "acme.headings", title: "Headings", width: 300,
  render: async (box, ctx) => {
    const c = await ctx.element.getContent();
    box.replaceChildren(...c.outline.map((h) => Object.assign(document.createElement("div"), { textContent: h.text })));
    return () => { /* cleanup when the pane closes */ };
  },
});
await headings.open();    // or el.openPane("acme.headings"); headings.toggle(); headings.close()
```

The pane sits at the right edge with the Comments pane's chrome: title bar, a close button (Esc closes it too), the document narrowed to make room. One extension pane is open at a time; opening another closes the first. `render` runs on every open, may be async, and a throw rejects `openPane` with the error. `nitro-pane` fires `{ id, open }`.

## Running and querying commands

```js
await el.executeCommand("home.bold");                    // { id: "home.bold", ok: true }
const s = await el.queryCommandState("home.bold");       // { id, available, enabled, pressed, value }
await el.executeCommand("acme.send-review", { urgent: true });   // custom: args reach onClick as ctx.args
```

`executeCommand` accepts every id in [COMMANDS.md](COMMANDS.md) for the element's format plus your own. Unknown ids reject (`unknown_command`, with near matches), as do editing commands on a read-only element (`readonly`), a disabled command (`disabled`) and a call before a document is open (`no_document`). Built-in commands take no arguments: the engine's command tables declare none, so `args` for one rejects with `bad_argument` rather than being dropped. An editing command run this way flips `dirty` and fires `nitro-edit` like a typed edit. `queryCommandState` reads the live ribbon: `enabled` is false for a disabled, hidden-by-format or read-only-blocked command, `pressed` is `aria-pressed`, `value` the text of a value control (font name, size, number format) and `null` for buttons. `ok` is false when a `nitro-command` listener cancelled the command.

## Events

All bubble and are composed; `detail` is typed in `NitroElementEventMap` and in the global `HTMLElementEventMap`.

| Short name | DOM event | Detail | When |
| --- | --- | --- | --- |
| ready | `nitro-ready` | `{}` | first page / sheet / slide painted |
| (load) | `nitro-load`, `nitro-loadstart`, `nitro-progress` | see the loader README | load lifecycle |
| selectionchange | `nitro-selectionchange` | `NitroSelectionChangeDetail` | the selection settled on something new (120 ms after the last pointer or key event). Coarse: xlsx `range`/`ranges`, docx `caret`/`text`, pptx `shapeCount`/`text`. Call `getSelection()` for the full snapshot |
| contentchange | `nitro-edit` | `NitroEditEvent`: `{ format, kind, target, cause, seq }` | an edit burst finished; says where it landed (sheet and range, paragraph range, slide and shape), never the content. `nitro-change` `{ dirty }` says whether the document is unsaved |
| save | `nitro-save` | `Uint8Array` | Save, Ctrl+S, `download()` or `saveVersion()` produced bytes; a plain `save()` returns them to its caller and fires nothing |
| error | `nitro-error` (load) and `error` (everything) | `{ code, message }` / `NitroError` | open, paint, save and extension-callback failures |
| commandexecuted | `nitro-commandexecuted` | `{ id, format, custom, ok }` | after any command ran, from the ribbon, a shortcut, a menu or `executeCommand` |
| (before) | `nitro-command` | `{ id, format }`, cancelable | before any command; `preventDefault()` stops it |
| pane | `nitro-pane` | `{ id, open }` | an extension pane opened or closed |

## Wrappers

The React, Vue, Svelte and Angular wrappers expose the same API declaratively. Pass lists; the wrapper registers new entries, disposes removed ones, and diffs by `id`, so a re-render that only changes a closure registers nothing again and the ribbon does not flicker. Handlers always run the latest closure. Registration errors reach the wrapper's error callback. The shared registrar (`nitro-xml/loader/lazy/ext-sync.js`) is a lazy chunk, fetched only once a list is used.

| Contract name | React | Vue | Svelte | Angular |
| --- | --- | --- | --- | --- |
| `commands`, `contextItems`, `panes` | props | props | props | inputs |
| `activePane` (`null` closes) | prop | `active-pane` | prop | input |
| `hideCommands`, `disableCommands` | props | `hide-commands`, `disable-commands` | props | inputs |
| `onSelectionChange` | prop | `@selection-change` | prop | `(nitroSelectionChange)` |
| `onCommandExecuted` | prop | `@command-executed` | prop | `(nitroCommandExecuted)` |
| `onPaneChange` | prop | `@pane-change` | prop | `(nitroPaneChange)` |
| `executeCommand`, `queryCommandState`, `openPane`, `closePane` | ref handle | template ref | `bind:this` | component methods |

`activePane` is controlled by the host; a pane the user closes with its close button stays closed until the value changes, so mirror `onPaneChange` back into your state as the examples do. Types (`NitroCommandDef`, `NitroContextItemDef`, `NitroPaneDef`, `NitroCommandResult`, `NitroCommandState` and the three event details) are re-exported from each wrapper.

## What the engine does not do

* Built-in commands take no arguments, so there is no `executeCommand("home.font-size", 14)`.
* The ribbon has one tab (Home); custom tabs and groups beyond the xlsx Home tab are not possible without a change to the chrome.
* Selection events carry a coarse summary computed from state the viewer already holds; the cell values or text come from `getSelection()`.
* The Office frame in the demo does not draw custom ribbon commands (see above).
