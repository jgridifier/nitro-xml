// SPDX-License-Identifier: MIT
/** Ambient types for the hand-written loader (JSDoc-backed; structural). */

export const ACCEPT: string;
export const SUPPORTED_EXTENSIONS: readonly string[];
export const UNSUPPORTED_BROWSER_MESSAGE: string;
export const UNSUPPORTED_FORMAT_MESSAGE: string;
export const PACKAGE_TOO_LARGE_MESSAGE: string;
export const VIEWER_RECOVERY_FAILED_MESSAGE: string;
export const EDITOR_RECOVERY_FAILED_MESSAGE: string;
export const EDITOR_RECOVERY_LAST_SAVE_MESSAGE: string;

export function checkInputSize(actual: number): void;
export function extensionOf(name: string): string;
export function isSupportedExtension(name: string): boolean;
export function viewerOpenErrorMessage(err: unknown): string;

/** An explicit font entry: a font file/source URL with family metadata, or a stylesheet URL string. */
export type FontEntry =
  | { family: string; url: string; weight?: string; style?: string }
  | string;

/** Initialized WASM core; hosts usually only await readiness. */
export interface NitroCore {
  glue: unknown;
  exports: WebAssembly.Exports;
  memory: WebAssembly.Memory | null;
}
export function initCore(opts?: {
  /** Where to load webfont stylesheets from.
   * - omitted / string: CSS2 mirror base URL (default: fonts.googleapis.com/css2)
   * - `false` / `"off"`: no remote fetch; substitutions recorded as diagnostics
   * - `"page"`: reuse families already in document.fonts; no Google request
   * - function: main-thread resolver `(families) => href | null` (openDocument only)
   * false disables automatic remote font requests; explicit fonts still load.
   * Same-origin CSP: script-src 'self' 'wasm-unsafe-eval'; worker-src 'self';
   * style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:. No inline scripts needed. */
  fontSource?: string | false | "page" | ((families: string[]) => string | null);
  /** Explicit font list loaded via FontFace on the main thread and in the worker.
   * No request to fonts.googleapis.com / fonts.gstatic.com is made when this is set. */
  fonts?: FontEntry[];
  glueUrl?: string | URL;
  wasmUrl?: string | URL;
}): Promise<NitroCore>;
export function compileWasmModule(source: unknown): Promise<WebAssembly.Module>;
export function loadFormatModule(ext: string): Promise<unknown>;
export function loadEditorModule(): Promise<unknown>;
export function prewarmWorker(): void;
export function takePrewarmedWorker(): Worker | null;
export function wasmSupported(): boolean;
export function defaultGlueUrl(): URL;
export function defaultWasmUrl(): URL;
export function unsupportedBrowserError(): Error;
export function unsupportedFormatError(): Error;

export const Op: Record<string, number>;
export function applyCommandBuffer(...args: unknown[]): unknown;
export function cssColor(...args: unknown[]): string;

export const EventKind: Record<string, number>;
export const EVENT_VERSION: number;
export function encodeEventBatch(...args: unknown[]): unknown;
export function createEventCoalescer(...args: unknown[]): unknown;

export function flushMeasureBatch(...args: unknown[]): unknown;
export const LayoutReadKind: Record<string, number>;
export const LAYOUT_RESULT_LANES: number;
export function flushLayoutReadBatch(...args: unknown[]): unknown;
export function readLayoutReqsFromMemory(...args: unknown[]): unknown;
export function packLayoutReqs(...args: unknown[]): unknown;

export function openDocument(
  bytes: ArrayBuffer | Uint8Array,
  opts?: { name?: string; fontSource?: unknown },
): Promise<DocumentSession>;
export class DocumentSession {
  dispose(): void;
  tick(): Promise<unknown>;
  save(): Promise<Uint8Array>;
  applyEdit(spec: string): Promise<string>;
  editorKey(ev: unknown, mac?: boolean): Promise<string>;
}

export function createJournal(...args: unknown[]): unknown;
/** Size errors retain existing codes; limits are bytes, entry counts, or compression ratios.
 * NITRO_TIMEOUT uses milliseconds. */
export interface NitroError extends Error {
  code?: string;
  limit?: number;
  actual?: number;
  part?: string;
}
export class WorkerDocument {
  constructor(opts: {
    canvas?: HTMLCanvasElement | null;
    root?: Element | null;
    name?: string;
    /** Per-document font list; overrides the process default from initCore. */
    fonts?: FontEntry[];
    /** Per-document font source; overrides the process default from initCore. */
    fontSource?: string | false | "page";
  });
  onChrome: ((html: string) => void) | null;
  onError?: (error: NitroError) => void;
  open(
    bytes: ArrayBuffer | Uint8Array,
    name?: string,
    opts?: { readonly?: boolean },
  ): Promise<void>;
  dispose(): void;
  tick(): Promise<unknown>;
  save(): Promise<Uint8Array>;
  applyEdit(spec: string): Promise<string>;
  editorKey(ev: unknown, mac?: boolean): Promise<string>;
  /**
   * Resolves only after the full parse completes (no-op when read-only). Until then
   * `applyEdit` rejects with `NitroError` code `edit_not_ready` and the viewer shows a
   * `data-testid="readonly-hint"` notice. Hosts can observe the open phases through the
   * bubbling, composed `nitro-first-paint` (grid content painted) and `nitro-parse-complete`
   * (edit-ready) events, dispatched in that order.
   */
  whenEditReady(): Promise<void>;
}

/** `getContent()` options: page the docx blocks / pptx slides. */
export type NitroContentOptions = { offset?: number; limit?: number };
/** docx block; `id` is the viewer id `getSelection()` positions and `setHighlights()` use. */
export type NitroDocxBlock =
  | { type: "paragraph"; id: string; text: string; style?: string; listLevel?: number }
  | { type: "table"; id: string; rows: string[][] }
  | { type: "image"; id: string; paragraphId: string; alt: string };
export type NitroDocxContent = {
  schema: 1;
  format: "docx";
  title: string | null;
  /** Headings in document order; `block` indexes the full block list. */
  outline: { id: string; level: number; text: string; block: number }[];
  blocks: NitroDocxBlock[];
  blockCount: number;
  truncated: boolean;
  nextOffset?: number;
};
export type NitroPptxContent = {
  schema: 1;
  format: "pptx";
  title: string | null;
  slideCount: number;
  slides: {
    index: number;
    title: string | null;
    /** Shapes with text, in reading order; `id` matches `getSelection().shapeId`. */
    shapes: { id: string; name: string | null; type: string; title: boolean; text: string }[];
    notes: string | null;
  }[];
  truncated: boolean;
  nextOffset?: number;
};
export type NitroXlsxContent = {
  schema: 1;
  format: "xlsx";
  activeSheet: string | null;
  sheets: { name: string; index: number; hidden: boolean; usedRange: string | null }[];
};
export type NitroContent = NitroDocxContent | NitroPptxContent | NitroXlsxContent;
export type NitroRangeOptions = { formulas?: boolean; formats?: boolean };
export type NitroRange = {
  sheet: string;
  sheetIndex: number;
  /** The range actually read (clipped when `truncated`). */
  range: string;
  rows: number;
  cols: number;
  values: (number | string | boolean | null)[][];
  /** With `{ formulas: true }`: `"=SUM(A1:A3)"` or `null` for constants. */
  formulas?: (string | null)[][];
  /** With `{ formats: true }`: number-format code per cell. */
  formats?: string[][];
  truncated: boolean;
  /** Unread remainder when `truncated`; pass it to `getRange` for the next chunk. */
  nextRange?: string;
};

/** Selection snapshot returned by `getSelection()` on each element type. */
export type NitroDocxSelection = {
  format: "docx";
  /** Selected text; empty string when collapsed. */
  text: string;
  page: number;
  start: { paragraph: number; run: number; offset: number } | null;
  end: { paragraph: number; run: number; offset: number } | null;
  /** `true` when no text is selected (caret only). */
  collapsed: boolean;
};
export type NitroXlsxSelection = {
  format: "xlsx";
  sheet: string;
  sheetIndex: number;
  range: string | null;
  anchor: string | null;
  values: (string | number | boolean | null)[][];
  truncated: boolean;
};
export type NitroPptxSelection = {
  format: "pptx";
  slide: number;
  shapeId: string | null;
  shapeName: string | null;
  /** Whole shape text; null when nothing is selected. */
  text: string | null;
  /** Text-range selection within a text box; null when only the shape is selected (collapsed). */
  textRange: {
    text: string;
    start: { paragraph: number; run: number; offset: number };
    end: { paragraph: number; run: number; offset: number };
  } | null;
  /** `true` when no text range is selected (shape selected / caret only). */
  collapsed: boolean;
};
export type NitroSelection = NitroDocxSelection | NitroXlsxSelection | NitroPptxSelection;

/** Payload of the debounced, bubbling, composed `nitro-edit` CustomEvent (detail). Carries where the
 * edit landed, never cell values or text. One event per edit burst (trailing 350 ms after the last
 * key/clipboard/pointer activity); none on load, selection, navigation or `reload()`. */
export type NitroEditEvent =
  | { format: "xlsx"; kind: "cell-range"; target: { sheet: string; sheetIndex: number; range: string } }
  | { format: "docx"; kind: "paragraph-range"; target: { startParagraph: number; endParagraph: number } }
  | { format: "pptx"; kind: "shape"; target: { slide: number; shapeId: string } };
export type NitroEditKind = NitroEditEvent["kind"];

export function defineNitroXml(): void;
export function defineTag(tag: string, ctor: CustomElementConstructor): void;
/** Emits bubbling, composed `error` CustomEvents with NitroError in detail.
 * Failed load/save calls also reject with that error. */
export class ViewerElement extends HTMLElement {
  /** Open a file, optionally at position. Does not steal focus unless `{ focus: true }` or `autofocus`. */
  loadFile(file: Blob, name?: string, opts?: NitroOpenOptions): Promise<void>;
  /** Fetch and open a URL, optionally at position. Does not steal focus unless `{ focus: true }` or `autofocus`. */
  loadUrl(url: string, opts?: NitroOpenOptions): Promise<void>;
  /** Open bytes, optionally at position before the requested frame.
   *  Pass `{ focus: true }` to focus the editor after load, or set the `autofocus` attribute. */
  loadBuffer(bytes: ArrayBuffer | Uint8Array, name?: string, opts?: NitroOpenOptions): Promise<void>;
  save(): Promise<Uint8Array>;
  readonly document: WorkerDocument | null;
  mode: string;
  readonly: boolean;
}
/** Chrome theme: a built-in name, or `--nx-*` tokens (`"--nx-accent"` or short `accent`). See docs/theme.md. */
export type NitroTheme = "office" | "quiet" | "dark" | Record<string, string>;
/** Position indices are zero-based; zoom is percent and scroll offsets are CSS pixels. */
export interface NitroPosition {
  page?: number;
  sheet?: number;
  sheetName?: string;
  slide?: number;
  scrollTop: number;
  scrollLeft: number;
  zoom?: number;
}
export type NitroPositionInput = Omit<Partial<NitroPosition>, "sheet"> & { sheet?: number | string };
export interface NitroOpenOptions {
  /** Applied before the requested frame; does not focus or emit nitro-change. */
  position?: NitroPositionInput;
  /** Opt-in: focus the editor after load. Same as the `autofocus` attribute. */
  focus?: boolean;
  /**
   * Cancel the open. `loadUrl` aborts the fetch and body read; every loader aborts the worker
   * parse by terminating the worker (replaced for the next open). The promise rejects with
   * `name === "AbortError"` (`code: "aborted"`), the element stays empty and reusable, and no
   * `error` event fires: a user abort is not an error.
   */
  signal?: AbortSignal;
}
/** Host-controlled link activation. Clicks include rendered text; shell-only actions may use "". */
export interface NitroHyperlinkDetail { href: string; text: string; }
/** Bubbles and is composed. Fires on hyperlink activation, never on load or ordinary selection.
 * Nitro does not navigate/open windows; hosts decide what to do with href. */
export type NitroHyperlinkEvent = CustomEvent<NitroHyperlinkDetail>;
/** Detail of `nitro-change`: `dirty` flips on the first edit and resets after a successful `save()`. */
export interface NitroChangeDetail { dirty: boolean; }
/** Bubbles and is composed. Fires only when `dirty` flips — never on load, scroll, zoom, navigation, or a no-op `save()`. */
export type NitroChangeEvent = CustomEvent<NitroChangeDetail>;
/** Detail of `nitro-mode`: the live readonly state after a mode transition finishes. */
export interface NitroModeDetail { readonly: boolean; }
/** Bubbles and is composed. Fires after a live mode transition finishes, not on initial open or a redundant assignment. */
export type NitroModeEvent = CustomEvent<NitroModeDetail>;
/** `nitro-save` detail: the saved package bytes (same bytes `save()` / `download()` resolve with). */
export type NitroSaveEvent = CustomEvent<Uint8Array>;
/** `nitro-copy` detail: the copied text (also written to the clipboard when available). */
export type NitroCopyEvent = CustomEvent<string>;
/** Detail of `nitro-find`: the find-bar state after a `find-*` shell action. `current` is present only when a match is selected. */
export interface NitroFindDetail {
  open: boolean;
  query: string;
  status: string;
  index: number | null;
  count: number;
  caseSensitive: boolean;
  matchEntire: boolean;
  current?: { sheet: number; row: number; col: number; text: string };
}
/** Fires after a `find-*` shell action updates the find state. */
export type NitroFindEvent = CustomEvent<NitroFindDetail>;
/** Emits nitro-hyperlink with NitroHyperlinkDetail. Stable data-testid selectors are
 * documented in the package README Host API section; renames/removals are breaking. */
export class ShellViewerElement extends ViewerElement {
  /** Sets `data-theme` and the `--nx-*` variables on the element. A string attribute may also hold JSON tokens. */
  theme: NitroTheme | null;
  /**
   * True when the loaded document has unsaved edits; false in read-only mode.
   * Flips emit a bubbling, composed `nitro-change` CustomEvent `{ detail: { dirty: boolean } }`.
   * Resets to false after `save()` succeeds or a new document is loaded.
   */
  readonly dirty: boolean;
  /** Emits `nitro-edit` (`CustomEvent<NitroEditEvent>`) after each debounced edit burst; see {@link NitroEditEvent}.
   * Complements `nitro-change`: that says whether the document is dirty, this says what changed. */
  /**
   * Selection snapshot (#561). DOCX returns the caret position or a text range
   * (`collapsed: false`, `text` filled, `start`/`end` offsets). PPTX returns the
   * clicked shape and, when text is drag-selected, a `textRange` with text and offsets.
   * XLSX: stored cell values of the range, at most 10,000 cells (`truncated` past it).
   * Call after load completes. Never marks the document dirty; no nitro-selectionchange event.
   */
  getSelection(): Promise<NitroSelection | null>;
  /**
   * The document as data (#630, `schema: 1`): docx title, outline and typed blocks (paragraphs with
   * style and list level, tables as rows of cell text, images with alt text); pptx slides with title,
   * shape text in reading order and notes; xlsx sheet list with used ranges. Resolves `null` before a
   * document is loaded. Read-only: no selection, focus, scroll or dirty-state change.
   */
  getContent(opts?: NitroContentOptions): Promise<NitroContent | null>;
  /** `<nitro-xlsx>` only: values, and optionally formulas and number formats, of any range, e.g.
   * `"Sheet1!A1:F200"` or `"'My Sheet'!B2"`; a bare range reads the active sheet. At most 50,000
   * cells per call: `truncated` and `nextRange` chunk larger reads. Unknown sheets reject. */
  getRange(address: string, opts?: NitroRangeOptions): Promise<NitroRange | null>;
  /** Last painted position, synchronously. Before open: zero scroll offsets. */
  getPosition(): NitroPosition;
  /** Navigate without focus/change events. Bounds clamp; unknown sheet names reject. */
  setPosition(position: NitroPositionInput): Promise<void>;
  /** Replace bytes in the same worker/element/shadowRoot. Keeps position by default;
   * keeps mode, resets dirty silently and the edit journal, and emits no nitro-change or focus change. */
  reload(bytes: ArrayBuffer | Uint8Array, opts?: { keepPosition?: boolean; name?: string }): Promise<void>;
  /** Live mode switch without reparsing. `readonly="false"` enables editing;
   * absent/empty/other attribute values mean readonly. Emits nitro-mode after completion,
   * detail {readonly:boolean}; no nitro-change. save() rejects while readonly. */
  readonly: boolean;
  /** Explicit font list; overrides the process default set via initCore({ fonts }).
   * No request to fonts.googleapis.com / fonts.gstatic.com is made when set.
   * Set before calling loadBuffer / loadFile / loadUrl. */
  fonts: FontEntry[] | null;
}
export class NitroXmlElement extends ShellViewerElement {}

export function defineNitroXlsx(): void;
export class NitroXlsxElement extends ShellViewerElement {}
export function defineNitroPptx(): void;
export class NitroPptxElement extends ShellViewerElement {}
export function defineNitroDocx(): void;
export class NitroDocxElement extends ShellViewerElement {}

export function applyFontSourceToHandle(...args: unknown[]): unknown;
export function setDefaultFontSource(...args: unknown[]): void;
export function getDefaultFontSource(): unknown;

/**
 * Global DOM maps for the nitro elements and their host-visible events (#681).
 * Importing `nitro-xml/loader` (or `nitro-xml`) registers these, so the README
 * host examples type-check under strict TS with no casts: `querySelector`
 * returns the typed element class, and `addEventListener("nitro-*", …)`
 * receives the typed `CustomEvent` detail. Covers every documented `nitro-*`
 * element (`nitro-xml`, `nitro-docx`, `nitro-xlsx`, `nitro-pptx`) and event
 * (`nitro-hyperlink`, `nitro-change`, `nitro-mode`, `nitro-save`,
 * `nitro-copy`, `nitro-find`).
 * Deliberately NOT remapped: `error` — lib.dom already types it as
 * `ErrorEvent` for every element, and narrowing it globally to
 * `CustomEvent<NitroError>` would break standard handlers. Hosts read the
 * loader's error detail via `onError` / an explicit `as CustomEvent<NitroError>` cast.
 * There is no `nitro-dirty` event in the shipped surface (the dirty flip is
 * `nitro-change`); if one is ever added, it belongs in this map too.
 */
declare global {
  interface HTMLElementTagNameMap {
    "nitro-xml": NitroXmlElement;
    "nitro-docx": NitroDocxElement;
    "nitro-xlsx": NitroXlsxElement;
    "nitro-pptx": NitroPptxElement;
  }
  interface HTMLElementEventMap {
    "nitro-hyperlink": NitroHyperlinkEvent;
    "nitro-change": NitroChangeEvent;
    "nitro-mode": NitroModeEvent;
    "nitro-save": NitroSaveEvent;
    "nitro-copy": NitroCopyEvent;
    "nitro-find": NitroFindEvent;
  }
}
