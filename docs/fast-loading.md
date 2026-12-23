<!-- SPDX-License-Identifier: MIT -->
# Making documents open instantly in your app

For app developers and for coding agents that wire nitro-xml into an app. The package is fast on its own; most of
the wait people feel in an app comes from *when* the app starts each step. Follow the setup below and the first
slide, page or sheet shows while your app is still drawing its own chrome, and editing is ready before the person
has finished looking at it. Tracking issue: #1399.

## What happens when a file opens

| Step | What the person sees | Event on the element |
|---|---|---|
| 1. Engine compiles (once per visit; cached after the first) | nothing yet | |
| 2. Worker reads the file | your loading state | `nitro-loadstart`, `nitro-progress` |
| 3. First slide / page / sheet is painted | the document | `nitro-ready` |
| 4. Ribbon and menus attach, the rest loads | full UI | `nitro-load` |
| 5. Editing is ready (a long deck or a big sheet finishes reading in the background) | typing, dragging, ribbon edits all work | `nitro-parse-complete` |

Steps 1 and 2 are the only ones the person waits through. Everything in the setup below is about starting them
earlier and running them side by side.

## Copy-paste setup

At app start (your root layout or `main.js`), long before anyone picks a file:

```js
import { defineNitroPptx, defineNitroDocx, defineNitroXlsx, setDefaultFontSource } from "nitro-xml/loader";

setDefaultFontSource(false); // or your own font URL; see the README's fonts section
defineNitroPptx(); // defining a tag also starts the document worker
defineNitroDocx();
defineNitroXlsx();
// Compile the engine now and hand it to the waiting worker. Safe to call more than once.
import("nitro-xml/loader/lazy/preload.js").then((m) => m.preload()).catch(() => {
  // The open reports the same failure with a proper error; nothing to do here.
});
```

When the person picks a file, mount the element and start the load in the same tick:

```js
const el = document.createElement("nitro-pptx");
el.setAttribute("readonly", "false"); // omit to open read-only (previews)
el.addEventListener("nitro-ready", () => hideSpinner(), { once: true });
el.addEventListener("nitro-parse-complete", () => enableEditButtons(), { once: true });
el.addEventListener("nitro-error", (e) => showError(e.detail));
container.append(el);
el.loadUrl(fileUrl); // or el.loadBuffer(bytes, "deck.pptx") if you already have the bytes
```

React (`@nitro-xml/react`): put the first block at module scope in your root layout. `<NitroViewer
mode="embedded">` also starts `preload()` when it mounts, but by then the person has already clicked; at app start
the work is done before the click. Give `<NitroViewer>` its `file` on the first render, and end your loading
state in `onReady`, which fires on first paint.

## The rules, and why

1. **Start the engine at app start, not when a file opens.** `preload()` downloads and compiles the WebAssembly
   engine and hands it to the waiting worker. Done early, step 1 costs nothing when the person clicks a file.
   Without `preload()`, the engine download starts when you register the elements (`define*()`): the page fetches it and
   streams it into the worker while the worker is still loading its own scripts. `preload()` also compiles it
   ahead of time, so it still wins.
2. **Don't call `initCore()` if you only use the elements.** It builds a second copy of the engine on the main
   thread, which the elements never use: double the compile work and memory. Use `setDefaultFontSource()` for the
   font setting instead. Call `initCore()` only when your own code uses the `Handle` API directly.
3. **Mount and load in the same tick.** Don't wait for your own panels, auth refresh or analytics before calling
   `loadUrl` / `loadBuffer`. The element fetches its interface pieces while the worker reads the file, so starting
   late only adds your delay on top.
4. **Serve the engine so the browser can compile it while it downloads.** Send `nitro_xml_wasm_bg.wasm` with
   `Content-Type: application/wasm`, compressed (brotli or gzip), and with a long cache lifetime on a versioned URL
   (`Cache-Control: public, max-age=31536000, immutable`). Serve `loader/` and `loader/lazy/` the same way, from the
   same origin, over HTTP/2 or later. Wrong content type means no streaming compile; no cache headers means the
   engine downloads again on every visit.
5. **Show the document on `nitro-ready`, not `nitro-load`.** `nitro-ready` fires when the first slide, page or
   sheet is on screen. Waiting for `nitro-load` hides a usable document behind your spinner.
6. **Turn on edit controls on `nitro-parse-complete`.** Before it, the element still answers scrolling and slide
   changes, and a click, typing or a ribbon action finishes the editing setup at once. Code that edits through the
   API (agents, scripts) should `await el.document.whenEditReady()` first; `applyEdit` refuses with
   `edit_not_ready` until then.
7. **Open read-only when people are only looking.** Previews, search results and "open from a link" views can
   omit `readonly="false"`; flip `el.readonly = false` when the person clicks Edit. The switch does not re-read
   the file.
8. **Fetch the next file before the click.** When a file row is hovered, focused or scrolled into view, start
   `fetch(url)` and keep the bytes; on click, call `loadBuffer(bytes, name)`. The package can't guess your file
   list, so this one is the app's job, and it removes the whole download from the wait.
9. **Reuse the element for the next file of the same type.** `reload(bytes)` keeps the worker and the attached
   interface; a new element pays for both again.

## Checklist for coding agents

When you add nitro-xml to an app, check each line and say in your summary which ones you did:

- [ ] `preload()` and `define*()` run at app start, outside the component that shows the file.
- [ ] No `initCore()` call unless the app uses the `Handle` API directly.
- [ ] `loadUrl` / `loadBuffer` is called in the same tick the element is mounted.
- [ ] The `.wasm` file is served as `application/wasm`, compressed, with long cache headers (check the dev
      server and the production host config).
- [ ] The loading state ends on `nitro-ready`; edit controls wait for `nitro-parse-complete`.
- [ ] API edits wait for `whenEditReady()`.
- [ ] Read-only by default where people mostly look; editing turned on by a click.
- [ ] Hover or visibility prefetch for file lists.
- [ ] Vite and other bundlers keep the worker and `loader/lazy/*` chunks as ES modules (see the README's Vite
      section).

## Measuring your setup

`perf/stages/run.mjs` opens files in Chromium and times each step (first paint, ribbon, all loaded, editable)
with and without simulated network delay:

```bash
bash scripts/build-wasm.sh
cd perf && npm ci && npx playwright-core install chromium
node stages/run.mjs --latency 0,40 --runs 5 --fixtures pptx-S,docx-S,xlsx-S --md
```

Add `--preload` to see the difference rule 1 makes, and `--ro` for read-only opens. The perf job in CI prints
the same table for `main` and the pull request.
