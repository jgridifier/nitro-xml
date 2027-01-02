<!-- SPDX-License-Identifier: MIT -->
# Lazy loader chunks

Modules here are **not** part of the first-load JS budget (`perf/budgets.json`
`loader_js_brotli_kb`). `scripts/ci/bundle_budget.sh` skips this directory the
same way it skips `loader/test/`.

| Module | Loaded when |
| --- | --- |
| `worker-host-tick.js` | First `WorkerDocument.tick()` (cached). Outline-aware take-frame loop; does not pull glyph tracing until needed. |
| `outline-worker.js` | Worker `take-frame` / `outline-results` when `handle.outlineCount > 0`. |
| `glyph-outline.js` | A paint frame queues `OutlineBatch` probes (WordArt envelope warp). Host dynamic-`import()`s this only if `outlineCount > 0`. |
| `journal.js` | Editable `WorkerDocument.open` (`readonly: false`) and package `createJournal` import — crash-recovery op journal (#62 / #30), not on the readonly viewer path. |
| `merge.js` | Package `mergeXlsx` / `mergeDocx` / `mergePptx` imports: three-way merge of two edited copies of a workbook, Word document or deck (#698). Runs where it is called; nothing loads it on open. |
| `cosave.js` | First `saveVersion` / `mergeRemote` on an element: save to shared storage with a version tag, `nitro-conflict`, `nitro-locked`, merge the newer copy (#698, `docs/co-editing.md`). |
| `office-frame.js` | Every connect of a shell element, from `shell-bind.js`. With `mode="full"` (and not `toolbar="plain"`, nor inside a host's own `mountOffice` frame) it imports `ribbon/index.js` and draws the Office frame in the element's shadow root: the document's nodes stay in that root and show in the frame's stage through a slot. The document opens once the frame is up; a frame that cannot load is reported and the plain toolbar stays. Remounts the frame on a read-only change, takes it down on another `mode`, `toolbar` or removal. |
| `frame-scope.js` | Imported by the above and by every module that listens on the element or puts a popup in its shadow root. Such a frame sends its clicks and keys through the element: `el.shadowRoot` skips them for every listener, a listener on `el` itself uses `offFrame` / `fromFrame`. Popups appended to the shadow root land in the stage, except `position:fixed` ones, which stay in the shadow root because the frame is a size container; `appendWhole` is for a layer over the whole element (slide show, print). `frameOf(el)` is the frame, however it was mounted. |
| `ribbon/host-buttons.js` | Imported by `ribbon/index.js`: `el.ribbon.add` and `registerCommand` buttons on the Home tab of an element's own frame. |
| `ribbon/*.js` | `office-frame.js`, or a host's dynamic-`import()` of `mountOffice` as the demo does (title bar, ribbon tabs, slide pane, status bar, drop zone) around an element; uses only `shellAction`. See `docs/ux-revision.md`. |
| `ribbon/commands.js`, `dirty.js`, `thumbs.js` | Same host import: per-format ribbon manifest (only engine-mapped command ids), unsaved-changes tracking for writable xlsx, lazy slide thumbnails for pptx. |
| `ribbon/keytips.js`, `ribbon/keytip-data.js` | Imported by `ribbon/index.js` with the frame: Alt KeyTips (a lone Alt or F10 badges the tabs, a tab letter badges its controls, a control's letters click it, Esc steps back a level; a menu opened by a tip badges its entries, submenus included, and any open ribbon menu takes their letters). The fixed tips are data in `keytip-data.js` keyed by test id; every other control gets one from its label. Keeps no property on the element: state is closed over, and `data-keytips` on the frame root reads the mode. |
| `menu-letters.js` | Imported by `ctxmenu.js` and the ribbon: a letter in a right-click menu runs its one row (Office's access letters by label, else the first letter) or moves between the rows that share it. |
| `ribbon/undo-list.js` | First press of the arrow beside Undo or Redo in the Quick Access Toolbar (xlsx and pptx; Alt+Down on the button works too). Reads `host-undo-history` (a read op: `{undo:[{label}], redo:[{label}]}`, newest first, named by the engine) and draws the list; a choice sends `edit.undo-n:N` / `edit.redo-n:N` as one command. Keeps no property on the element: state is closed over. |
| `embedded/*.js` | Shell element has `mode="embedded"` (dynamic `import()` from `ShellViewerElement._em`). Single-row simplified-ribbon toolbar; see `docs/embedded-mode.md`. |
| `xlsx-grid-style.js`, `xlsx-grid-css.js` | `<nitro-xlsx>` after open: adopts the `.xg-*` grid stylesheet into its own shadow root (#635, #763). `nitro-xml/xlsx-grid-css.js` re-exports it. |
| `pptx-live.js` | Imported by `pptx-caret.js` for editable `<nitro-pptx>`: move / handle cursors, no browser text selection while dragging, Escape sends a pointer-cancel (type 3) so the engine drops a drag in progress; Ctrl (Option on a Mac) during a move shows the copy cursor, and a modifier pressed or released with the mouse still is sent as a pointer move so the drag in progress sees it (`input-bind.js` sets `_nxMacModifier`, the platform bit on pointer events). The live move / resize / rotate preview and the marquee are painted by the engine (`pptx_drag.rs`, `render/stage.rs`), not here. |
| `pptx-slideshow.js` | `<nitro-pptx>` after open (F5 / Shift+F5 listener) and on `startSlideShow()` / `endSlideShow()` / the Slide Show ribbon tab: full-viewport overlay, keys, aria-live counter (#921). Document logic (current slide, presenting mode) stays in Rust (`present` shell action). |
| `pptx-show-transition.js`, `pptx-show-builds.js` | Imported by `pptx-slideshow.js`: the file's `p:transition` (two stacked DOM-snapshot layers, WAAPI on opacity / transform / clip-path) and `p:timing` build steps (entrance, emphasis and exit effects, click order, Back). Data comes from the `host-slideshow` shell action (Rust `slide_show.rs`). Morph and the p14/p15 types without a player fall back to a cross-fade with a debug note; `prefers-reduced-motion` gives a 150 ms fade and instant builds. |
| `pptx-presenter.js`, `pptx-presenter-view.js` | `startSlideShow({ presenter: true })`, the ribbon's Presenter View, Alt+F5 (in-page): a same-origin popup whose page script is `pptx-presenter-view.js` (current slide, next slide, speaker notes with a font-size control, timer with pause / reset, counter, prev / next, B / W, number + Enter, Esc). State goes out and commands come in over `postMessage`; the next-slide preview reuses `ribbon/thumbs.js`. A blocked popup falls back to the same view in-page (`presenter` event reports `mode` and `reason`). |
| `pptx-zoom.js` | pptx ribbon status bar (full mode): true-percent readout, Fit to Window, button zoom around the viewport centre (150 ms compositor tween), Ctrl+wheel and pinch around the pointer; repaints crisply through one `zoom-set` and swaps the preview in the same task. |
| `sr-live.js`, `sr-xlsx.js`, `sr-docx.js` | Screen-reader layer, loaded by `input-bind.js` (`sr-live.js`) and by the xlsx selection, xlsx validation and docx caret chunks. One polite `role=status` live region per element (`[data-nx-sr-live]`, in the shadow root, outside the painted frame) carries every spoken update, debounced so a held key speaks where it stops: the active cell ("B3, 42, formula, merged, comment"), a range ("A1 to C5 selected"), a data-validation input message, the Word caret (line, character, word or selection text) and a PowerPoint slide change. Also names the Word document region after the file. ARIA that the Rust painters can emit (grid, heading, list, table, picture, slide roles and labels) stays in Rust. |
| `key-turns.js` | Imported by `docx-caret.js`: keys keep the order they were pressed in while one of them waits for the engine or the page. |
| `theme.js` | Element `theme` attribute/property or `mountOffice({ theme })`: applies `data-theme` + `--nx-*` tokens to the host (`docs/theme.md`). |
| `preload.js` | Host `preload()` — compile+cache wasm, hand Module to worker, prewarm (no host `initCore`; React embed). |
| `wp.js` | Microtask `applyEdit` coalesce + **mut-frame** edit+paint for docx/pptx (one worker RT); xlsx keeps coalesce + separate tick. |
| `frame-build.js` | Worker frame export shared by `take-frame` and `mut-frame` (moved off eager budget). |
| `paint-frame.js` | Host paint for a frame already returned by mut-frame (avoids a second take-frame). |
| `session-tick.js` | First `DocumentSession.tick()` (main-thread path): apply, measure and layout read-back work, plus its helpers. |
| `wd-layout.js` | `WorkerDocument` layout read-back and measure-canvas methods; installed on the prototype by `wp.js` `patch()` at first tick, before any caller (`tickBody`, `paint-frame.js`) runs. |
| `print.js` | `el.print()`, `el.exportPdf()`, `el.whenPrintReady()`, File → Print / Export → Save as PDF and Ctrl/Cmd+P (read-only viewers). Builds print-only page surfaces (docx pages at section sizes, pptx visible slides, xlsx planned pages from the `host-print-*` ops), isolates them with `@media print`, fires `nitro-print-ready`, and releases on `afterprint`. Also what `@nitro-xml/node/convert` waits on. |
| `shell-result.js` | A shell action reply that carries a save, a copy or a hyperlink (`ShellViewerElement.shellAction`). Ordinary replies never load it. |
| `session-open.js` | First `openDocument()` (main-thread `DocumentSession` path); `session.js` keeps the class. |
| `metafile-resolve.js` | An `<img src>` set to `nitro-metafile:` by the command buffer (EMF/WMF to PNG, #27); `apply.js` loads it on the first such attribute. |
| `worker-chrome.js` | Worker `editor-chrome` and `host-mode` messages (editable open, read-only flip). |
| `worker-results.js` | Worker `measure-results`, `outline-results` and `layout-results` replies; runs on the worker's serial message chain. |
| `modules.js` | `loadFormatModule()` / `loadEditorModule()` (public hooks re-exposed by `bootstrap.js`). |

Keep this directory for on-demand host work that must not grow the initial loader.

## Private properties on the element

Modules keep state on the viewer element as `_name` properties (`el._nxPrint`, ...). All of them share one namespace, and a collision breaks things silently (#1016 `_ra` clobbered the docx comment-author getter; #1035 `_nxp` clobbered the input proxy so `el.print()` threw in every editor). `loader/test/private-props.test.mjs` scans every loader file for such writes and fails on a collision, with both file and line.

- Use a descriptive name with the feature in it (`_nxPrint`, `_rbAdds`). New names of 3 characters or fewer, `_` included, fail; the existing short ones are frozen in `SHORT_FROZEN`.
- One module owns a name. If another module must write it (reset, wrap, hand-off), register it in `SHARED` in that test with the owner and the other writers, each with a reason. Reads are not checked.
- `this` means a different object per file (element, `WorkerDocument`, `DocumentSession`); the test groups names per object kind. A file that patches a class prototype or uses `this` for a new object kind needs an entry in `KIND_BY_FILE`.
