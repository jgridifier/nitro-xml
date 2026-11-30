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

| Prop | Type | Notes |
|------|------|--------|
| `file` | `ArrayBuffer \| Uint8Array \| Blob \| File \| string` | Bytes or URL |
| `fileName` | `string` | Required for raw bytes (format from extension) |
| `editable` | `boolean` | Default `false` (`readonly` on the custom element) |
| `mode` | `"embedded" \| "full"` | Maps to the web component `mode` attribute |
| `onReady` | `(el) => void` | After open + first tick |
| `onError` | `(error) => void` | Open, paint, and save failures; `code`, `limit`, `actual`, and `part` when available |
| `onChange` | `(bytes) => void` | `nitro-save` / save path |
| `onDirtyChange` | `(dirty: boolean) => void` | Fires when `dirty` flips — true on first edit, false after save() or undo to saved state |

WASM and custom elements load only inside `useEffect` — safe to import from
RSC / SSR bundles (no `window` at module top level).

The ref handle exposes `save()`, `applyEdit()`, and `isDirty()`. `isDirty()` returns
the current value of the element's `dirty` getter synchronously (false before load,
in read-only mode, or after save()).

#### Autosave + leave warning

```tsx
import { useEffect, useRef } from "react";
import { NitroViewer, type NitroViewerHandle } from "@nitro-xml/react";

function Editor({ file, fileName, persist }: {
  file: File; fileName: string; persist: (b: Uint8Array) => Promise<void>;
}) {
  const ref = useRef<NitroViewerHandle>(null);
  useEffect(() => {
    const warn = (e: BeforeUnloadEvent) => { if (ref.current?.isDirty()) e.preventDefault(); };
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, []);
  return (
    <NitroViewer ref={ref} file={file} fileName={fileName} editable
      onDirtyChange={async (dirty) => { if (dirty) await persist(await ref.current!.save()); }}
      style={{ height: 600 }} />
  );
}
```

## Peer deps

`react`, `react-dom` (≥18). Runtime dependency: `nitro-xml ^0.2.0`.

## Example

See [`examples/vite-react`](https://github.com/jgridifier/nitro-xml/blob/main/examples/vite-react) (Vite + Playwright open /
edit / save for xlsx, docx, pptx).

Failed imperative saves reject as well as notifying `onError`. Element `loadBuffer`, `loadFile`, and `loadUrl` reject on open failure and emit an `error` CustomEvent (`detail` is the error). Size limits use the existing `input_too_large`, `part_too_large`, `total_too_large`, `too_many_parts`, and `compression_ratio` codes. Worker requests exceeding the existing 120-second harness ceiling terminate the worker and reject with `NITRO_TIMEOUT` (milliseconds). VBA parts are preserved as opaque package data and are never executed.

## Host API

See the [Nitro XML Host API](https://github.com/jgridifier/nitro-xml/blob/main/packages/nitro-xml/README.md#host-api) for element
signatures, event details, examples, and current selection limitations,
including position, reload and live readonly APIs.

See the shared [Host API contract](https://github.com/jgridifier/nitro-xml/blob/main/packages/nitro-xml/README.md#host-api) for CSP, `nitro-hyperlink` event details, font options, examples and stable `data-testid` selectors.
