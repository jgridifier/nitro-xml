// SPDX-License-Identifier: MIT
import type { NitroEditEvent } from "nitro-xml/loader";
import {
  useEffect,
  useRef,
  forwardRef,
  useImperativeHandle,
  type ReactElement,
} from "react";

type NitroViewerError = Error & { code?: string; limit?: number; actual?: number; part?: string };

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
  /** When true, sets `readonly="false"` on the custom element. Toggles live. */
  editable?: boolean;
  /** Preset name or `--nx-*` token map; forwarded to the element's `theme`. */
  theme?: NitroTheme;
  mode?: NitroViewerMode;
  /** Fired after open + first paint attempt with the host element. */
  onReady?: (el: NitroViewerElement) => void;
  /** Fired with the bytes whenever a save completes: `ref.save()`, Ctrl+S, or the ribbon's Save. */
  onChange?: (bytes: Uint8Array) => void;
  /** Debounced `nitro-edit`: what changed (sheet+range, paragraph range or slide+shape). */
  onEdit?: (edit: NitroEditEvent) => void;
  /** Open, paint, and save failures, including typed security limits. */
  onError?: (error: Error & { code?: string; limit?: number; actual?: number; part?: string }) => void;
  /** Fires only when the document's dirty state flips (`nitro-change`). */
  onDirtyChange?: (dirty: boolean) => void;
  /** Host-controlled link click (`nitro-hyperlink`). */
  onHyperlink?: (link: { href: string; text: string }) => void;
  /** After a live readonly transition finishes (`nitro-mode`). */
  onModeChange?: (mode: { readonly: boolean }) => void;
  className?: string;
  style?: React.CSSProperties;
};

export type NitroViewerHandle = {
  /** Underlying `<nitro-xlsx|docx|pptx>` element, or null before it is ready. */
  element: NitroViewerElement | null;
  save: () => Promise<Uint8Array>;
  applyEdit: (spec: string | object) => Promise<string>;
  getSelection: () => Promise<NitroSelection | null>;
  getPosition: () => NitroPosition;
  setPosition: (pos: NitroPositionInput) => Promise<void>;
  reload: (
    bytes: ArrayBuffer | Uint8Array,
    opts?: { keepPosition?: boolean; name?: string },
  ) => Promise<void>;
};

import type { NitroXlsxElement, NitroDocxElement, NitroPptxElement } from "nitro-xml/loader";

type NitroEl = HTMLElement & {
  save?: () => Promise<Uint8Array>;
  getSelection?: () => Promise<NitroSelection | null>;
  getPosition?: () => NitroPosition;
  setPosition?: (pos: NitroPositionInput) => Promise<void>;
  reload?: (bytes: ArrayBuffer | Uint8Array, opts?: { keepPosition?: boolean; name?: string }) => Promise<void>;
  theme?: NitroTheme | null;
  readonly?: boolean;
};

function notReady(): NitroViewerError {
  return Object.assign(new Error("NitroViewer: not ready"), { code: "NITRO_NOT_READY" });
}

type LoaderMod = typeof import("nitro-xml/loader");
export type NitroTheme = import("nitro-xml/loader").NitroTheme;
export type NitroSelection = import("nitro-xml/loader").NitroSelection;
export type NitroPosition = import("nitro-xml/loader").NitroPosition;
export type NitroPositionInput = import("nitro-xml/loader").NitroPositionInput;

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
      theme,
      mode = "embedded",
      onReady,
      onChange,
      onEdit,
      onError,
      onDirtyChange,
      onHyperlink,
      onModeChange,
      className,
      style,
    },
    ref,
  ): ReactElement {
    const wrapRef = useRef<HTMLDivElement | null>(null);
    const elRef = useRef<NitroViewerElement | null>(null);
    const frameRef = useRef<HTMLElement | null>(null);
    const onReadyRef = useRef(onReady);
    const onChangeRef = useRef(onChange);
    const onEditRef = useRef(onEdit);
    const onErrorRef = useRef(onError);
    onEditRef.current = onEdit;
    const onDirtyChangeRef = useRef(onDirtyChange);
    const onHyperlinkRef = useRef(onHyperlink);
    const onModeChangeRef = useRef(onModeChange);
    const editableRef = useRef(editable);
    const themeRef = useRef(theme);
    onDirtyChangeRef.current = onDirtyChange;
    onHyperlinkRef.current = onHyperlink;
    onModeChangeRef.current = onModeChange;
    editableRef.current = editable;
    themeRef.current = theme;
    onReadyRef.current = onReady;
    onChangeRef.current = onChange;
    onErrorRef.current = onError;

    useImperativeHandle(ref, () => {
      const live = <K extends keyof NitroEl>(name: K): NonNullable<NitroEl[K]> => {
        const fn = (elRef.current as NitroEl | null)?.[name];
        if (!fn) {
          const error = notReady();
          onErrorRef.current?.(error);
          throw error;
        }
        return fn as NonNullable<NitroEl[K]>;
      };
      const call = <K extends "save" | "getSelection" | "getPosition" | "setPosition" | "reload">(
        name: K,
        ...args: Parameters<NonNullable<NitroEl[K]>>
      ) =>
        (live(name) as (...a: unknown[]) => ReturnType<NonNullable<NitroEl[K]>>).apply(elRef.current, args);
      return {
        get element() {
          return elRef.current;
        },
        async save() {
          const bytes = await call("save");
          onChangeRef.current?.(bytes);
          return bytes;
        },
        getSelection: () => call("getSelection"),
        getPosition: () => call("getPosition"),
        setPosition: (pos) => call("setPosition", pos),
        reload: (bytes, opts) => call("reload", bytes, opts),
        async applyEdit(spec) {
          const el = elRef.current as HTMLElement & {
            document?: { applyEdit?: (s: string) => Promise<string> };
          };
          const d = el?.document;
          if (!d?.applyEdit) throw notReady();
          const s = typeof spec === "string" ? spec : JSON.stringify(spec);
          return d.applyEdit(s);
        },
      };
    });

    // Live toggles: change the existing element in place, never reopen.
    useEffect(() => {
      const el = elRef.current as NitroEl | null;
      if (el && el.readonly === editable) el.readonly = !editable;
    }, [editable]);
    useEffect(() => {
      const el = elRef.current as NitroEl | null;
      if (!el || theme === undefined) return;
      el.theme = theme;
      const frame = frameRef.current;
      if (frame) {
        import("nitro-xml/loader/lazy/theme.js")
          .then(({ applyTheme }) => applyTheme(frame, theme))
          .catch((err) => onErrorRef.current?.(err instanceof Error ? err : new Error(String(err))));
      }
    }, [theme]);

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
      const onEditEv = (ev: Event) => onEditRef.current?.((ev as CustomEvent<NitroEditEvent>).detail);
      const onDirty = (ev: Event) =>
        onDirtyChangeRef.current?.((ev as CustomEvent<{ dirty: boolean }>).detail.dirty);
      const onLink = (ev: Event) =>
        onHyperlinkRef.current?.((ev as CustomEvent<{ href: string; text: string }>).detail);
      const onMode = (ev: Event) =>
        onModeChangeRef.current?.((ev as CustomEvent<{ readonly: boolean }>).detail);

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
        node.setAttribute("readonly", editableRef.current ? "false" : "true");
        if (themeRef.current !== undefined) node.theme = themeRef.current;
        // Keep the element's own :host display (flex column for the editors);
        // forcing block collapses the .v viewport to height 0 (#598).
        node.style.height = "100%";
        node.style.minHeight = "320px";
        elRef.current = node;
        let ui: Awaited<ReturnType<typeof mountFull>> | null = null;
        const open = async (buf: ArrayBuffer, n: string) => {
          await node.loadBuffer(buf.slice(0), n); // loadBuffer transfers its argument; the thumbnail pane needs the original
          await node.document?.tick();
          ui?.ready();
          ui?.doc(n, editableRef.current ? "" : "Read-only");
          ui?.opened(buf, n);
        };
        if (mode === "full") {
          ui = await mountFull(wrap, node, tag, editableRef.current, themeRef.current, async (f) => {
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
        el.addEventListener("nitro-edit", onEditEv);
        el.addEventListener("error", onFailure);
        el.addEventListener("nitro-change", onDirty);
        el.addEventListener("nitro-hyperlink", onLink);
        el.addEventListener("nitro-mode", onMode);

        await open(bytes, name);
        if (!cancelled) onReadyRef.current?.(node);
      })().catch((err) => {
        report(err instanceof Error ? err : Object.assign(new Error(String(err?.message || err)), { cause: err }, err));
        if (!cancelled) console.error("NitroViewer:", err);
      });

      return () => {
        cancelled = true;
        if (el) el.removeEventListener("error", onFailure);
        if (el) el.removeEventListener("nitro-edit", onEditEv);
        if (el) {
          el.removeEventListener("error", onFailure);
          el.removeEventListener("nitro-change", onDirty);
          el.removeEventListener("nitro-hyperlink", onLink);
          el.removeEventListener("nitro-mode", onMode);
        }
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
    // `editable` toggles live on the bare element; the Office frame is built around it, so it remounts.
    }, [file, fileName, mode, mode === "full" ? editable : null]);

    return <div className={className} style={style} ref={wrapRef} />;
  },
);

NitroViewer.displayName = "NitroViewer";
