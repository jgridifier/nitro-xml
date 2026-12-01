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


The host persists returned bytes. `onChange` reports saves, not every keystroke. Mount a new editor for a new document and disable save while it loads.

## Props

Generated from [`wrapper-contract.json`](https://github.com/jgridifier/nitro-xml/blob/main/packages/nitro-xml/wrapper-contract.json) (`node scripts/gen-readme-props.mjs`).

<!-- contract:begin -->
| Prop | Type | Notes |
|------|------|--------|
| `file` | `ArrayBuffer \| Uint8Array \| Blob \| File \| string` | Bytes or URL |
| `fileName` | `string` | Required for raw bytes (format from extension) |
| `editable` | `boolean` | Default `false`; toggles live without reopening |
| `mode` | `"embedded" \| "full"` | Maps to the web component `mode` attribute |
| `theme` | `NitroTheme` | Preset name or `--nx-*` token map; kept in sync on change |
| `onReady` | `(el: HTMLElement) => void` | After open + first tick |
| `onError` | `(error: NitroError) => void` | Open, paint, and save failures; `code`, `limit`, `actual`, `part` when available |
| `onChange` | `(bytes: Uint8Array) => void` | Save path; not every keystroke |
| `onDirtyChange` | `(dirty: boolean) => void` | Fires only when dirty flips |
| `onHyperlink` | `(link: { href: string; text: string }) => void` | Host-controlled link clicks |
| `onModeChange` | `(mode: { readonly: boolean }) => void` | After a live readonly transition finishes |

Ref handle (`NitroViewerHandle`):

| Member | Type | Notes |
|--------|------|--------|
| `element` | `HTMLElement \| null` | Underlying custom element (getter) |
| `save` | `() => Promise<Uint8Array>` | Rejects when not ready or readonly |
| `applyEdit` | `(spec: string \| object) => Promise<string>` |  |
| `getSelection` | `() => Promise<NitroSelection \| null>` |  |
| `getPosition` | `() => NitroPosition` |  |
| `setPosition` | `(pos: NitroPositionInput) => Promise<void>` |  |
| `reload` | `(bytes: ArrayBuffer \| Uint8Array, opts?: { keepPosition?: boolean; name?: string }) => Promise<void>` |  |

Not yet exposed: `onCommand` (element event `nitro-command`, blocked by #590).
<!-- contract:end -->

WASM and custom elements load only inside `useEffect` — safe to import from
RSC / SSR bundles (no `window` at module top level).

## Peer deps

`react`, `react-dom` (≥18). Runtime dependency: `nitro-xml ^0.2.0`.

## Example

See [`examples/vite-react`](https://github.com/jgridifier/nitro-xml/blob/main/examples/vite-react) (Vite + Playwright open /
edit / save for xlsx, docx, pptx).

Failed imperative saves reject as well as notifying `onError`. Element `loadBuffer`, `loadFile`, and `loadUrl` reject on open failure and emit an `error` CustomEvent (`detail` is the error). Size limits use the existing `input_too_large`, `part_too_large`, `total_too_large`, `too_many_parts`, and `compression_ratio` codes. Worker requests exceeding the existing 120-second harness ceiling terminate the worker and reject with `NITRO_TIMEOUT` (milliseconds). VBA parts are preserved as opaque package data and are never executed.

## Editing

`ref.current.applyEdit(command)` takes a typed `NitroEditCommand` (exported from this package) and
resolves to a JSON string. One example per format; the full command list and notes are in the
[`nitro-xml` README](../nitro-xml/README.md#editing-applyedit).

```tsx
await ref.current?.applyEdit({ command: "setCellInput", sheet: 0, row: 0, col: 0, text: "42" }); // xlsx
await ref.current?.applyEdit({ command: "setParagraphText", blockIndex: 0, text: "Hello" }); // docx
await ref.current?.applyEdit({ command: "setShapeText", slideIndex: 0, elementIndex: 0, text: "Title" }); // pptx
```

An unknown command is rejected with an error listing the valid commands for the open format.

## Host API

See the [Nitro XML Host API](https://github.com/jgridifier/nitro-xml/blob/main/packages/nitro-xml/README.md#host-api) for element
signatures, event details, examples, and current selection limitations,
including position, reload and live readonly APIs.

See the shared [Host API contract](https://github.com/jgridifier/nitro-xml/blob/main/packages/nitro-xml/README.md#host-api) for CSP, `nitro-hyperlink` event details, font options, examples and stable `data-testid` selectors.
