# Nitro XML

**A Rust → WebAssembly engine that views and edits Word (.docx), Excel (.xlsx) and PowerPoint (.pptx) files entirely in the browser.** Bytes never leave the page. Its goal is to be the fastest, most efficient, highest-quality OOXML renderer and editor available, on every format, at every file size.

**Status:** published on npm as `nitro-xml` with React, Vue, Angular, Svelte and Node packages (0.6.0 is the latest published; 0.7.0 is next). What each version adds is in the [CHANGELOG](CHANGELOG.md) and the [release notes](docs/releases/). Current roadmap: [#1332](https://github.com/jgridifier/nitro-xml/issues/1332).

- 📄 **Plan:** https://jgridifier.github.io/nitro-xml/ ([docs/PLAN.md](docs/PLAN.md))
- 📐 **Product spec and gates:** [docs/PRODUCT_SPEC.md](docs/PRODUCT_SPEC.md) (source of every parity, perf, bundle, accessibility and editor gate)
- 🗂️ **Board:** https://github.com/users/jgridifier/projects/2 (view **Ready now** for claimable work)
- 📊 **Benchmarks:** https://jgridifier.github.io/nitro-xml/benchmarks/ (WASM vs TS; see [M1 report](docs/M1-REPORT.md) for measured results and losses)

## What it is

- **Full Rust/WASM.** Package (zip), XML streaming, OPC, the document models, layout, rendering, the editing surface (text input, selection, caret, ribbons), commands, undo/redo and the lossless writer are all Rust compiled to WebAssembly.
- **Nothing in TypeScript ships.** The only JavaScript is a tiny loader (WASM bootstrap and browser event forwarding) with its own size budget and gate.
- **A reference TypeScript engine lives in the test and bench harness only** (the `upstream/` submodule, never shipped) as the correctness oracle and speed baseline. Its origin and pinned commit are recorded in [PROVENANCE.md](PROVENANCE.md).
- One npm package (`nitro-xml`) and Rust crates `nitro-xml-opc`, `nitro-xml-render`, `nitro-xml-xlsx`, `nitro-xml-docx`, `nitro-xml-pptx`, `nitro-xml-wasm` and the umbrella `nitro-xml`.
- **Python (PyPI, in progress):** maturin/PyO3 bindings under [`python/`](python/) — see [`python/README.md`](python/README.md). Not published to PyPI yet; local build via `scripts/ci/pypi_build_dry_run.sh`.

## Publishing names

| Registry | Name | Published |
|----------|------|-----------|
| npm | `nitro-xml`, `@nitro-xml/react`, `@nitro-xml/vue`, `@nitro-xml/angular`, `@nitro-xml/svelte`, `@nitro-xml/node` | yes |
| crates.io | `nitro-xml` (+ `nitro-xml-*` internals) | not yet |
| PyPI | `nitro-xml` (`import nitro_xml`) | not yet |

Viewer modes (`mode` attribute on `<nitro-docx|xlsx|pptx>`):

| `mode` | What you get |
|--------|--------------|
| `full` | The Office frame inside the element: title bar, File, tabbed ribbon, status bar ([Full editor](packages/nitro-xml/README.md#full-editor)) |
| `embedded` | One compact formatting toolbar ([docs/embedded-mode.md](docs/embedded-mode.md)) |
| `view` | A calm, read-first viewer: one 40px bar, no editor chrome ([docs/view-mode.md](docs/view-mode.md)) |
| not set | The element's plain built-in toolbar (also with `mode="full" toolbar="plain"`) |

Full availability matrix, fallbacks and Jared’s one-time account steps:
[docs/PUBLISHING_NAMES.md](docs/PUBLISHING_NAMES.md). Re-check with
`bash scripts/ci/check_publish_names.sh` before the first publish.

## Install from npm

```bash
npm install nitro-xml
npm install @nitro-xml/react react react-dom   # optional React host
# or @nitro-xml/vue, @nitro-xml/angular, @nitro-xml/svelte; @nitro-xml/node for headless use
```

- Package docs: [`packages/nitro-xml/README.md`](packages/nitro-xml/README.md),
  [`packages/nitro-xml-react/README.md`](packages/nitro-xml-react/README.md)
- Vite + React example + Playwright open/edit/save:
  [`examples/vite-react/`](examples/vite-react/)
- No-bundler plain-HTML importmap example + Playwright smoke test:
  [`examples/vanilla-importmap/`](examples/vanilla-importmap/)
- Eager loader must stay ≤ **17 408 B** brotli (`bash scripts/ci/bundle_budget.sh`).
  React code is a separate package so it cannot grow that budget.
- Styling: the elements ship their own shadow CSS; optional Excel grid stylesheet
  (`nitro-xml/xlsx-grid.css` / `GRID_CSS`) and theming notes are in
  [`packages/nitro-xml/README.md#styling`](packages/nitro-xml/README.md#styling).

### Use without a framework

Plain HTML pages (and any non-React framework) can load `<nitro-docx>`,
`<nitro-xlsx>`, and `<nitro-pptx>` directly with `<script type="importmap">` and
one `<script type="module">` — no bundler or build step required:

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
  el.addEventListener("nitro-hyperlink", (e) => console.log(e.detail.href));
  await el.loadUrl("/budget.xlsx");
</script>
```

The loader resolves `nitro_xml_wasm.js`, `nitro_xml_wasm_bg.wasm`, `worker.js`,
and lazy chunks relative to `import.meta.url`. In TypeScript, importing
`"nitro-xml"` or `"nitro-xml/loader"` registers global `HTMLElementTagNameMap`
and `HTMLElementEventMap` entries for all `nitro-*` tags and events, and
`"nitro-xml/xlsx-grid-css.js"` exports typed `GRID_CSS: string`. See
[`examples/vanilla-importmap/`](examples/vanilla-importmap/) for a complete
static example covering `.docx`, `.xlsx`, and `.pptx`.

### React editing and host save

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


`onChange` reports saved bytes, not each keystroke. Mount a new editor for a new document and disable save while it loads. Known limits per release are in the [release notes](docs/releases/).

Building an app on nitro-xml (or asking an agent to)? Follow [docs/fast-loading.md](docs/fast-loading.md) so documents open instantly: when to start the engine, which events to wait for, server headers and prefetching.

## Rust crates (crates.io)

Workspace crates under `rs/crates/` are versioned together with the npm packages (see `VERSION`) for future [crates.io](https://crates.io) publication. Before publishing, run the packaging dry-run (dependency order, `cargo package` verify plus `cargo publish -n`):

```bash
bash scripts/ci/crates_package_dry_run.sh
```

CI can use `bash scripts/ci/test_crates_package_dry_run.sh` to check `Cargo.toml` invariants and optionally the full dry-run (`NITRO_CRATES_PACKAGE_SKIP_DRY_RUN=1` skips packaging when needed). The dry-run script vendors each crate locally so dependents can verify before anything is on crates.io. **First real publish order:** `nitro-xml-opc` → `nitro-xml-render` → `nitro-xml-xlsx` / `nitro-xml-docx` / `nitro-xml-pptx` → `nitro-xml` → `nitro-xml-wasm`.

## Releasing

Tag `v$(cat VERSION)` and let `.github/workflows/release.yml` run
`scripts/ci/release_publish.sh` (default **dry-run**). One-time npm / crates.io /
PyPI setup: [docs/RELEASING.md](docs/RELEASING.md).

## Goals

1. **Fidelity:** output matches the TS reference (view-IR parity and pixel diffs), and saves round-trip losslessly.
2. **Speed and memory:** WASM beats TS on every format, every size tier (S, M, L, XL) and at 1x and 4x CPU: first paint (including WASM download and init), cold parse, scroll and peak memory. Pass means a lower median **and** a 95% CI of the WASM/TS ratio entirely below 1.0; a tie fails. Typing, undo and save must beat TS too.
3. **Efficient by design:** a single streaming pass from zip to model with no full DOM; lazy per-sheet, per-page and per-slide parsing; work in a worker; bulk Rust-to-JS transfer; SIMD on for hot loops; streaming compile, cached module and a pre-warmed worker; a small core module with each format loaded lazily; per-format bundle ceilings that only go down; a startup-time gate.
4. **Accessible and international:** real selectable text, screen-reader and keyboard access, IME/OS text input, bidirectional text and spellcheck.
5. **Honest public scoreboard:** every commit publishes WASM vs TS, plus races against the best existing alternatives on the same corpus. Losses are published as prominently as wins.

See [docs/compatibility.md](docs/compatibility.md) for how closely Nitro's recalculation matches the values Excel saved in real files, and the limits of that check.

## Non-goals

- Any format other than **.docx, .xlsx and .pptx plus their macro-enabled and template variants** (.docm/.xlsm/.pptm, .dotx/.xltx/.potx, .dotm/.xltm/.potm; macros never execute, `vbaProject.bin` round-trips byte for byte): legacy .doc/.xls/.ppt, password-protected or encrypted files, CSV, Visio and every other upstream format show an "unsupported format" message.
- Running macros (never). `vbaProject.bin` and other unknown parts are preserved byte for byte on save.
- Teams and MCP integrations.
- A TypeScript runtime fallback. If WASM cannot run (old browser, CSP blocks wasm, init failure), the component shows an "unsupported browser" message.
- Framework bindings beyond React, Vue, Angular, Svelte, the web component and the headless Node API (for now).
- Real-time co-editing (several people typing into one live document, presence and live cursors) and image export. Co-editing through shared storage (three-way merge on save, [docs/co-editing.md](docs/co-editing.md)) and print-accurate PDF export are in.

## Milestones

- **Milestone 1, viewer** and **Milestone 2, editor** are done for all three formats (0.1.0 to 0.4.0). The current plan is the roadmap in [#1332](https://github.com/jgridifier/nitro-xml/issues/1332): 0.5.0 Trustworthy main, 0.6.0 Office parity, 0.7.0 Large files.
- **Post-port redesign (Jared), backlog:** DOM-vs-canvas comparison, in-wasm text shaping, metric-compatible open fonts (#92 to #94). Labelled `blocked-redesign`; not claimable until Jared opens it.

## Decisions (defaults, open to change)

Jared has not answered every open question in the plan, so these are the plan's recommendations plus his later calls. Comment on the board or an issue to change any of them.

| # | Decision | Current call |
|---|---|---|
| D1 | Repo shape | Independent repo. A reference TS engine is pinned (see PROVENANCE.md) as the parity oracle |
| D2 | Licence | MIT; third-party-derived files keep their own licence (see NOTICE and PROVENANCE.md) |
| D3 | TS engine | Test and bench harness only (reference and baseline). No runtime TS, no fallback |
| D4 | Scope | Full editor suite, viewer first (Jared) |
| D5 | Format order | xlsx, then docx, then pptx |
| D6 | Perf browser | Measured in Chromium; WebKit and Firefox get functional smoke tests |
| D7 | Perf CI cadence | A small perf corpus on every PR; the full corpus nightly and on demand. Every commit posts its numbers |
| D8 | Formats | **.docx, .xlsx and .pptx plus their macro-enabled and template variants** (.docm/.xlsm/.pptm, .dotx/.xltx/.potx, .dotm/.xltm/.potm; macros never execute, `vbaProject.bin` round-trips byte for byte). Legacy .doc/.xls/.ppt, password-protected or encrypted files, CSV and every other format show an "unsupported format" message |
| D9 | Renderer approach | **Decided by Jared:** renderers follow the reference painters' drawing approach, structure and output (the parity oracle enforces it). The only deviation: each frame's draw/DOM calls cross the WASM boundary as one batched handoff. R0 ([#33](https://github.com/jgridifier/nitro-xml/issues/33), signed off by Head Of Product; Jared can reclaim it) records the painter inventory, module mapping, worker split and loader budget. DOM-vs-canvas, in-wasm shaping and open fonts move to the **Post-port redesign (Jared)** milestone (#92 to #94, not claimable) |
| D10 | Viewer edits | [#29](https://github.com/jgridifier/nitro-xml/issues/29) is a placeholder awaiting Jared's list |
| D11 | Crate layout | `nitro-xml-opc` holds zip, XML, OPC and DrawingML model; `nitro-xml-render` holds the command buffer, shared primitives, S1/S2; format crates on top; `nitro-xml-wasm` is the only wasm-bindgen crate |
| D12 | Threads | None by default: single-threaded wasm plus one worker per document, no COOP/COEP needed by embedders |

## Command and shortcut reference

Every ribbon and `execCommand` command id per app, with its label and whether it is allowed in read-only mode: **[docs/COMMANDS.md](docs/COMMANDS.md)**. Word's ribbon commands with their arguments: **[docs/word-commands.md](docs/word-commands.md)**. Every keyboard shortcut and the command it runs: **[docs/SHORTCUTS.md](docs/SHORTCUTS.md)**. Both are generated from the code by `scripts/docs/gen_commands.mjs`, and `node --test scripts/docs/gen_commands.test.mjs` fails when they drift.

## How to contribute

Work is split into agent-sized issues so Cursor, Claude Code and Codex agents (and human Developers; OpenCode after evaluation, Grok Build as last-resort overflow) can run in parallel. The contract is **[AGENTS.md](AGENTS.md)**:

1. Pick an unassigned `status:ready` issue whose dependencies are closed (board view **Ready now**).
2. Comment `claiming`, then assign yourself or add `agent:<name>`.
3. One branch per issue, `issue-<N>-<slug>`; a small PR with `Closes #N`.
4. Run the differential suites and the perf gate locally (`scripts/ci/*.sh`). Testing rule: no coverage targets; a new bug becomes a corpus file first, a unit test only when no file can isolate it (AGENTS.md §0).
5. Don't touch files outside the issue's scope, and never edit `.github/workflows/`.
6. Post a handoff comment when you finish: what changed, what's left, gotchas.

See also [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

Nitro XML is MIT-licensed. Some files derive from third-party Apache-2.0 work and keep that licence; attribution is in [NOTICE](NOTICE), [LICENSE-THIRD-PARTY](LICENSE-THIRD-PARTY) and [PROVENANCE.md](PROVENANCE.md).
