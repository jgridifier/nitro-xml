// SPDX-License-Identifier: MIT
import {
  useEffect,
  useRef,
  forwardRef,
  useImperativeHandle,
  type ReactElement,
} from "react";

/**
 * `embedded` (default): the element's compact built-in toolbar.
 * `full`: the Office-style frame (title bar, File menu, tabbed ribbon, status bar), mounted
 * from a lazy chunk, so it costs nothing until used. Pair it with `editable` for the editing
 * controls and give the wrapper a height (`style={{ height: 600 }}`).
 */
export type NitroViewerMode = "embedded" | "full";

/** The `<nitro-xlsx|docx|pptx>` element behind a viewer, with its typed properties and methods. */
export type NitroViewerElement = NitroXlsxElement | NitroDocxElement | NitroPptxElement;

export type NitroViewerProps = {
  /** File bytes, Blob, File, or URL string. */
  file: ArrayBuffer | Uint8Array | Blob | File | string | null | undefined;
  /** Hint name when `file` is bytes (used for format detection). */
  fileName?: string;
  /** When true, sets `readonly="false"` on the custom element. */
  editable?: boolean;
  mode?: NitroViewerMode;
  /**
   * Chrome theme: `"office" | "quiet" | "dark"` or `--nx-*` tokens (see docs/theme.md). Applied to the
   * element (and the Office frame in `mode="full"`) and kept in sync when it changes, without reloading the document.
   * Pass a stable value or compare by content: an inline object is re-applied on every change of identity.
   */
  theme?: NitroTheme;
  /** Fired after open + first paint attempt with the host element. */
  onReady?: (el: NitroViewerElement) => void;
  /** Fired with the bytes whenever a save completes: `ref.save()`, Ctrl+S, or the ribbon's Save. */
  onChange?: (bytes: Uint8Array) => void;
  /** Open, paint, and save failures, including typed security limits. */
  onError?: (error: Error & { code?: string; limit?: number; actual?: number; part?: string }) => void;
  className?: string;
  style?: React.CSSProperties;
};

export type NitroViewerHandle = {
  /** Underlying `<nitro-xlsx|docx|pptx>` element, or null before it is ready. */
  element: NitroViewerElement | null;
  save: () => Promise<Uint8Array>;
  applyEdit: (spec: string | object) => Promise<string>;
};

import type { NitroXlsxElement, NitroDocxElement, NitroPptxElement, NitroTheme } from "nitro-xml/loader";

type LoaderMod = typeof import("nitro-xml/loader");

function extOf(name: string): string {
  const i = name.lastIndexOf(".");
  return i >= 0 ? name.slice(i + 1).toLowerCase() : "";
}

function tagForName(name: string): "nitro-xlsx" | "nitro-docx" | "nitro-pptx" | null {
  const e = extOf(name);
  if (["xlsx", "xlsm", "xltx", "xltm"].includes(e)) return "nitro-xlsx";
  if (["docx", "docm", "dotx", "dotm"].includes(e)) return "nitro-docx";
  if (["pptx", "pptm", "potx", "potm"].includes(e)) return "nitro-pptx";
  return null;
}

async function bytesFromFile(
  file: NonNullable<NitroViewerProps["file"]>,
  fileName: string | undefined,
  checkSize: (size: number) => void,
): Promise<{ bytes: ArrayBuffer; name: string }> {
  if (typeof file === "string") {
    const res = await fetch(file);
    if (!res.ok) throw new Error(`fetch failed: ${res.status}`);
    checkSize(Number(res.headers.get("content-length")));
    const name =
      fileName ||
      file.split("?")[0]?.split("#")[0]?.split("/").pop() ||
      "document.xlsx";
    return { bytes: await res.arrayBuffer(), name };
  }
  if (file instanceof Blob) {
    checkSize(file.size);
    const name =
      fileName || (file instanceof File ? file.name : "document.xlsx");
    return { bytes: await file.arrayBuffer(), name };
  }
  checkSize(file.byteLength);
  const name = fileName || "document.xlsx";
  if (file instanceof ArrayBuffer) return { bytes: file, name };
  const copy = new Uint8Array(file.byteLength);
  copy.set(file);
  return { bytes: copy.buffer, name };
}

/** Mounts the lazy Office-style frame (title bar, ribbon, status bar) around `el` inside `wrap`. */
async function mountFull(
  wrap: HTMLElement,
  el: NitroViewerElement,
  tag: "nitro-xlsx" | "nitro-docx" | "nitro-pptx",
  edit: boolean,
  theme: NitroTheme | undefined,
  onFile: (f: File) => void,
) {
  const { mountOffice } = await import("nitro-xml/loader/lazy/ribbon/index.js");
  return mountOffice({
    container: wrap,
    el,
    format: tag.slice("nitro-".length) as "xlsx" | "docx" | "pptx",
    mode: "full",
    chrome: true,
    edit,
    theme,
    onFile,
  });
}

/**
 * SSR-safe React host for Nitro XML custom elements.
 * Module evaluate does not touch `window` / `document`; custom elements and
 * WASM load only inside `useEffect` on the client.
 */
export const NitroViewer = forwardRef<NitroViewerHandle, NitroViewerProps>(
  function NitroViewer(
    {
      file,
      fileName,
      editable = false,
      mode = "embedded",
      theme,
      onReady,
      onChange,
      onError,
      className,
      style,
    },
    ref,
  ): ReactElement {
    const wrapRef = useRef<HTMLDivElement | null>(null);
    const elRef = useRef<NitroViewerElement | null>(null);
    const onReadyRef = useRef(onReady);
    const onChangeRef = useRef(onChange);
    const onErrorRef = useRef(onError);
    onReadyRef.current = onReady;
    onChangeRef.current = onChange;
    onErrorRef.current = onError;
    const themeRef = useRef(theme);
    themeRef.current = theme;
    const frameRef = useRef<HTMLElement | null>(null);

    useImperativeHandle(ref, () => ({
      get element() {
        return elRef.current;
      },
      async save() {
        const el = elRef.current;
        if (!el?.save) {
          const error = new Error("NitroViewer: not ready");
          onErrorRef.current?.(error);
          throw error;
        }
        const bytes = await el.save();
        onChangeRef.current?.(bytes);
        return bytes;
      },
      async applyEdit(spec) {
        const el = elRef.current as HTMLElement & {
          document?: { applyEdit?: (s: string) => Promise<string> };
        };
        const d = el?.document;
        if (!d?.applyEdit) throw new Error("NitroViewer: not ready");
        const s = typeof spec === "string" ? spec : JSON.stringify(spec);
        return d.applyEdit(s);
      },
    }));

    useEffect(() => {
      if (file == null) return undefined;
      let cancelled = false;
      let el: NitroViewerElement | null = null;
      let ribbon: { destroy(): void } | null = null;
      const reported = new WeakSet<object>();
      const report = (error: Error) => {
        if (cancelled || reported.has(error)) return;
        reported.add(error);
        onErrorRef.current?.(error);
      };
      const onFailure = (ev: Event) => report((ev as CustomEvent<Error>).detail);
      let onSave: ((ev: Event) => void) | null = null;

      (async () => {
        const wrap = wrapRef.current;
        if (!wrap || typeof document === "undefined") return;

        const loader: LoaderMod = await import("nitro-xml/loader");
        if (cancelled) return;

        loader.defineNitroXlsx();
        loader.defineNitroDocx();
        loader.defineNitroPptx();

        const { bytes, name } = await bytesFromFile(file, fileName, loader.checkInputSize);
        if (cancelled) return;

        const tag = tagForName(name);
        if (!tag) throw new Error(`unsupported format: ${name}`);

        const node = document.createElement(tag) as NitroViewerElement;
        el = node;
        node.setAttribute("mode", mode === "full" ? "full" : "embedded");
        node.setAttribute("readonly", editable ? "false" : "true");
        if (themeRef.current !== undefined) node.theme = themeRef.current;
        // Keep the element's own :host display; forcing block collapses the .v viewport (#598).
        node.style.height = "100%";
        node.style.minHeight = "320px";
        elRef.current = node;
        let ui: Awaited<ReturnType<typeof mountFull>> | null = null;
        const open = async (buf: ArrayBuffer, n: string) => {
          await node.loadBuffer(buf.slice(0), n); // loadBuffer transfers its argument; the thumbnail pane needs the original
          await node.document?.tick();
          ui?.ready();
          ui?.doc(n, editable ? "" : "Read-only");
          ui?.opened(buf, n);
        };
        if (mode === "full") {
          ui = await mountFull(wrap, node, tag, editable, themeRef.current, async (f) => {
            try {
              await open(await f.arrayBuffer(), f.name);
            } catch (err) {
              ui?.error(`Couldn\u2019t open ${f.name}: ${(err as Error).message}`);
              report(err as Error);
            }
          });
          if (cancelled) {
            ui.destroy();
            return;
          }
          ribbon = ui;
          frameRef.current = ui.root;
        } else wrap.replaceChildren(node);

        onSave = (ev: Event) => {
          const detail = (ev as CustomEvent<Uint8Array>).detail;
          if (detail) onChangeRef.current?.(detail);
        };
        el.addEventListener("nitro-save", onSave);
        el.addEventListener("error", onFailure);

        await open(bytes, name);
        if (!cancelled) onReadyRef.current?.(node);
      })().catch((err) => {
        report(err instanceof Error ? err : Object.assign(new Error(String(err?.message || err)), { cause: err }, err));
        if (!cancelled) console.error("NitroViewer:", err);
      });

      return () => {
        cancelled = true;
        if (el) el.removeEventListener("error", onFailure);
        if (el && onSave) el.removeEventListener("nitro-save", onSave);
        ribbon?.destroy();
        try {
          el?.remove();
        } catch {
          /* ignore */
        }
        elRef.current = null;
        frameRef.current = null;
        if (wrapRef.current) wrapRef.current.replaceChildren();
      };
    }, [file, fileName, editable, mode]);

    // Live theme changes: no reload. A string-tokens object compares by content so inline literals don't churn.
    const themeKey = theme === undefined ? undefined : JSON.stringify(theme);
    useEffect(() => {
      const el = elRef.current;
      const frame = frameRef.current;
      if (!el) return; // first open reads themeRef when it creates the element
      el.theme = themeRef.current ?? null;
      if (frame) {
        import("nitro-xml/loader/lazy/theme.js")
          .then(({ applyTheme }) => applyTheme(frame, themeRef.current))
          .catch((err) => onErrorRef.current?.(err instanceof Error ? err : new Error(String(err))));
      }
    }, [themeKey]);

    return <div className={className} style={style} ref={wrapRef} />;
  },
);

NitroViewer.displayName = "NitroViewer";
