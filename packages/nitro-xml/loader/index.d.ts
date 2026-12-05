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

/**
 * Typed `applyEdit` commands. The `command` names are the op ids of `edits/schema.json`
 * (the same vocabulary the edit corpus replays). Indexes are 0-based. Pass an object (or its
 * `JSON.stringify`) to `applyEdit`; an unknown `command` rejects with a message listing the
 * valid ids for the open document's format.
 */
export interface XlsxCellInputEdit { command: "setCellInput"; sheet: number; row: number; col: number; /** Typed as in the formula bar: `=SUM(A1:A3)`, `42`, `hello`. */ text: string }
export interface XlsxCellValueEdit { command: "setCellValue"; sheet: number; row: number; col: number; value: string | number | boolean | null }
export interface XlsxApplyStyleEdit { command: "applyStyle"; sheet: number; /** A1 range, e.g. `A1:C3`. */ range: string; /** Style patch, e.g. `{ bold: true }`. */ patch: Record<string, unknown> }
export interface XlsxApplyCellStyleEdit { command: "applyCellStyle"; sheet: number; range: string; /** Named cell style. */ name: string }
export interface XlsxAddSheetEdit { command: "addSheet"; name?: string; at?: number }
export interface XlsxRenameSheetEdit { command: "renameSheet"; index: number; name: string }
export interface XlsxDeleteSheetEdit { command: "deleteSheet"; index: number }
export interface XlsxRowColEdit { command: "insertRows" | "deleteRows" | "insertColumns" | "deleteColumns"; sheet: number; at: number; count: number }
export type XlsxEditCommand =
  | XlsxCellInputEdit | XlsxCellValueEdit | XlsxApplyStyleEdit | XlsxApplyCellStyleEdit
  | XlsxAddSheetEdit | XlsxRenameSheetEdit | XlsxDeleteSheetEdit | XlsxRowColEdit;

export interface DocxParagraphTextEdit { command: "setParagraphText"; blockIndex: number; text: string; bold?: boolean; italic?: boolean; fontSize?: number; color?: string }
export interface DocxRunFormattingEdit { command: "setRunFormatting"; blockIndex: number; runIndex?: number; bold?: boolean; italic?: boolean; underline?: boolean; fontSize?: number; color?: string }
export interface DocxParagraphAlignEdit { command: "setParagraphAlign"; blockIndex: number; align: "left" | "center" | "right" | "justify" | (string & {}) }
export interface DocxTableCellTextEdit { command: "setTableCellText"; blockIndex: number; row: number; col: number; text: string }
export interface DocxTableStructureEdit { command: "insertTableRow" | "deleteTableRow" | "insertTableColumn" | "deleteTableColumn"; blockIndex: number; at: number }
export interface DocxRevisionEdit { command: "acceptRevision" | "rejectRevision"; id: string }
export interface DocxAllRevisionsEdit { command: "acceptAllRevisions" | "rejectAllRevisions" }
export interface DocxAddCommentEdit { command: "addComment"; blockIndex: number; runIndex?: number; author: string; text: string; id?: string }
export interface DocxReplyCommentEdit { command: "replyToComment"; parentId: string; author: string; text: string; id?: string }
export interface DocxResolveCommentEdit { command: "resolveComment"; id: string; resolved?: boolean }
export interface DocxDeleteCommentEdit { command: "deleteComment"; id: string }
export type DocxEditCommand =
  | DocxParagraphTextEdit | DocxRunFormattingEdit | DocxParagraphAlignEdit | DocxTableCellTextEdit
  | DocxTableStructureEdit | DocxRevisionEdit | DocxAllRevisionsEdit | DocxAddCommentEdit
  | DocxReplyCommentEdit | DocxResolveCommentEdit | DocxDeleteCommentEdit;

/** Shape target on a slide: `elementIndex` or `elementId` (id wins when both are given). */
export interface PptxShapeTarget { slideIndex: number; elementIndex?: number; elementId?: string }
export interface PptxSetShapeTextEdit extends PptxShapeTarget { command: "setShapeText"; text: string }
export interface PptxPatchGeometryEdit extends PptxShapeTarget { command: "patchShapeGeometry"; x?: number; y?: number; width?: number; height?: number; rotation?: number }
export interface PptxShapeTextStyleEdit extends PptxShapeTarget { command: "setShapeTextStyle"; bold?: boolean; italic?: boolean; fontSize?: number; color?: string }
export interface PptxAddShapeEdit { command: "addShape"; slideIndex: number; shapeType: string; x: number; y: number; width: number; height: number; id?: string }
export interface PptxShapeSimpleEdit extends PptxShapeTarget { command: "deleteShape" | "bringForward" | "sendBackward" | "bringToFront" | "sendToBack" }
export interface PptxDuplicateShapeEdit extends PptxShapeTarget { command: "duplicateShape"; newId?: string }
export interface PptxGroupShapesEdit { command: "groupShapes"; slideIndex: number; elementIds: string[]; groupId: string }
export interface PptxUngroupShapesEdit { command: "ungroupShapes"; slideIndex: number; groupId?: string; elementId?: string; childIds?: string[] }
export interface PptxShapeFillEdit extends PptxShapeTarget { command: "setShapeFill"; fillColor?: string | null; fillMode?: string }
export interface PptxShapeLineEdit extends PptxShapeTarget { command: "setShapeLine"; strokeColor?: string | null; strokeWidth?: number }
export interface PptxAddSlideEdit { command: "addSlide"; at?: number }
export interface PptxSlideIndexEdit { command: "deleteSlide" | "duplicateSlide"; index: number }
export interface PptxReorderSlideEdit { command: "reorderSlide"; from: number; to: number }
export interface PptxNotesTextEdit { command: "setNotesText"; slideIndex: number; text: string }
export interface PptxShapeRunStyleEdit extends PptxShapeTarget { command: "setShapeRunStyle"; paragraphIndex: number; runIndex: number; bold?: boolean; italic?: boolean; underline?: boolean; fontSize?: number; color?: string }
export interface PptxShapeParagraphAlignEdit extends PptxShapeTarget { command: "setShapeParagraphAlign"; paragraphIndex: number; align: string }
export interface PptxShapeBulletsEdit extends PptxShapeTarget { command: "setShapeBullets"; kind: string; startParagraph?: number; endParagraph?: number }
export interface PptxShapeAutofitEdit extends PptxShapeTarget { command: "setShapeAutofit"; mode: string }
export interface PptxSlideCellTextEdit extends PptxShapeTarget { command: "setSlideCellText"; row: number; col: number; text: string }
export interface PptxSlideTableRowEdit extends PptxShapeTarget { command: "insertSlideTableRow" | "deleteSlideTableRow"; row: number; position?: "above" | "below" | (string & {}) }
export interface PptxSlideTableColumnEdit extends PptxShapeTarget { command: "insertSlideTableColumn" | "deleteSlideTableColumn"; col: number; position?: "left" | "right" | (string & {}) }
export type PptxEditCommand =
  | PptxSetShapeTextEdit | PptxPatchGeometryEdit | PptxShapeTextStyleEdit | PptxAddShapeEdit
  | PptxShapeSimpleEdit | PptxDuplicateShapeEdit | PptxGroupShapesEdit | PptxUngroupShapesEdit
  | PptxShapeFillEdit | PptxShapeLineEdit | PptxAddSlideEdit | PptxSlideIndexEdit
  | PptxReorderSlideEdit | PptxNotesTextEdit | PptxShapeRunStyleEdit | PptxShapeParagraphAlignEdit
  | PptxShapeBulletsEdit | PptxShapeAutofitEdit | PptxSlideCellTextEdit | PptxSlideTableRowEdit
  | PptxSlideTableColumnEdit;

/** Editor-chrome command ids (ribbon/shortcut ids such as `home.bold`, `edit.undo`, `file.save`); extra keys are command arguments. */
export interface NitroChromeEditCommand { command: `${"home" | "insert" | "edit" | "file" | "view" | "review" | "layout"}.${string}`; [arg: string]: unknown }

/** Every typed `applyEdit` object. Which family applies depends on the open document's format. */
export type NitroEditCommand = XlsxEditCommand | DocxEditCommand | PptxEditCommand | NitroChromeEditCommand;

/**
 * Parsed result of `applyEdit` (it resolves to this object serialised as a JSON string, so use
 * `JSON.parse(result) as NitroEditResult`). Every field is optional beyond `save`/`ribbonAction`
 * because the chrome delta keys (`c`, `p`, `h`, `hf`, ...) are only present when the toolbar or
 * formula bar changed.
 */
export interface NitroEditResult {
  /** `true` when the command was `file.save` (call `save()` to get the bytes). */
  save: boolean;
  /** Last ribbon command id that ran, or `null`. */
  ribbonAction: string | null;
  /** Chrome state for the host UI; shape is internal and may grow. */
  ui?: unknown;
  [chromeKey: string]: unknown;
}

export function openDocument(
  bytes: ArrayBuffer | Uint8Array,
  opts?: { name?: string; fontSource?: unknown },
): Promise<DocumentSession>;
export class DocumentSession {
  dispose(): void;
  tick(): Promise<unknown>;
  save(): Promise<Uint8Array>;
  applyEdit(spec: NitroEditCommand | string | object): Promise<string>;
  editorKey(ev: unknown, mac?: boolean): Promise<string>;
}

export function createJournal(...args: unknown[]): unknown;
/** Size errors retain existing codes; limits are bytes, entry counts, or compression ratios.
 * NITRO_TIMEOUT uses milliseconds. */
export interface NitroSaveResult {
  blob: Blob;
  name: string;
  type: string;
}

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
  /** Open-phase progress from the worker (internal; hosts use `nitro-progress`). */
  onProgress?: ((m: { phase: string; loaded: number; total: number }) => void) | null;
  open(
    bytes: ArrayBuffer | Uint8Array,
    name?: string,
    opts?: { readonly?: boolean },
  ): Promise<void>;
  dispose(): void;
  tick(): Promise<unknown>;
  save(): Promise<Uint8Array>;
  applyEdit(spec: NitroEditCommand | string | object): Promise<string>;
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
export type NitroXlsxSelectionRange = {
  range: string;
  anchor: string | null;
  values: (string | number | boolean | null)[][];
  truncated: boolean;
};
export type NitroXlsxSelection = {
  format: "xlsx";
  sheet: string;
  sheetIndex: number;
  range: string | null;
  anchor: string | null;
  values: (string | number | boolean | null)[][];
  truncated: boolean;
  /** All selected ranges in order (single-range and Ctrl/Cmd+click multi-range). */
  ranges: NitroXlsxSelectionRange[];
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
export type NitroEditEvent = NitroEditTarget & {
  /** What started the burst: typing/clipboard (`edit`) or a keyboard undo/redo (Ctrl/Cmd+Z, Ctrl/Cmd+Y, Ctrl/Cmd+Shift+Z). */
  cause: "edit" | "undo" | "redo";
  /** 1-based, per element, increasing with each emitted `nitro-edit`; lets hosts order and de-duplicate events. */
  seq: number;
};
export type NitroEditTarget =
  | { format: "xlsx"; kind: "cell-range"; target: { sheet: string; sheetIndex: number; range: string } }
  | { format: "docx"; kind: "paragraph-range"; target: { startParagraph: number; endParagraph: number } }
  | { format: "pptx"; kind: "shape"; target: { slide: number; shapeId: string } };
export type NitroEditKind = NitroEditEvent["kind"];

export function defineNitroXml(): void;
export function defineTag(tag: string, ctor: CustomElementConstructor): void;
/** Emits bubbling, composed `error` CustomEvents with NitroError in detail.
 * Failed load/save calls also reject with that error. */
export class ViewerElement extends HTMLElement {
  addEventListener<K extends keyof NitroLoadEventMap>(type: K, listener: (this: ViewerElement, ev: NitroLoadEventMap[K]) => unknown, options?: boolean | AddEventListenerOptions): void;
  addEventListener<K extends keyof HTMLElementEventMap>(type: K, listener: (this: ViewerElement, ev: HTMLElementEventMap[K]) => unknown, options?: boolean | AddEventListenerOptions): void;
  addEventListener(type: string, listener: EventListenerOrEventListenerObject, options?: boolean | AddEventListenerOptions): void;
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
/** Host spelling service for the Word editor (#685). Replaces the built-in en-US dictionary. */
export interface NitroSpellchecker {
  /** Candidate words (skip rules applied: no ALL-CAPS, digits or URLs) and the proofing language; return the misspelled ones. */
  check(words: string[], lang: string): string[] | Promise<string[]>;
  /** Optional suggestions for the right-click menu (at most five are shown). */
  suggest?(word: string, lang: string): string[] | Promise<string[]>;
  /** Set to `false` to hide Add to Dictionary. */
  addWord?: boolean;
}
/** `nitro-spell-add`: the user chose Add to Dictionary. The core keeps it for the session only; persist it host-side. */
export interface NitroSpellAddDetail { word: string; words: string[]; }
export type NitroSpellAddEvent = CustomEvent<NitroSpellAddDetail>;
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
/** Host highlight item (phase 1: xlsx cell/range addresses; docx/pptx return dropped in phase 1). */
export interface NitroHighlight {
  id: string;
  /** Cell or range address such as `"B11:B20"` or `"Sheet2!E14:G14"`. */
  range: string;
  /** Optional CSS colour (defaults to `--nx-highlight` token). */
  color?: string;
  /** Optional badge label rendered at the top-left corner of the highlight. */
  label?: string;
}
export interface NitroHighlightDrop {
  id: string;
  reason: string;
}
export interface NitroHighlightsResult {
  applied: string[];
  dropped: NitroHighlightDrop[];
}
export interface NitroHighlightClickDetail {
  id: string;
  range: string;
}
/** Detail of `nitro-loadstart`. `bytes` is the package size (0 when a URL response has no content-length). */
export interface NitroLoadStartDetail {
  name: string;
  bytes: number;
}
/** Detail of `nitro-progress`, at most once per animation frame.
 * `phase` "download" (loadUrl only) counts bytes; "init", "parse", "fonts" and "layout" count open steps (`total` is 4). */
export interface NitroProgressDetail {
  phase: "download" | "init" | "parse" | "fonts" | "layout";
  loaded: number;
  total: number;
}
/** Stable host-facing failure codes. Other loader codes (e.g. `unsupported_format`, `worker_crashed`) pass through unchanged. */
export type NitroLoadErrorCode = "password_protected" | "corrupt" | "over_limit" | (string & {});
/** Detail of `nitro-error`. */
export interface NitroErrorDetail {
  code: NitroLoadErrorCode;
  message: string;
}
/** Bubbling, composed events fired by every viewer element for loadUrl / loadFile / loadBuffer.
 * Never fired by reload(); never mark the document dirty or move focus. */
export interface NitroLoadEventMap {
  /** A load began. */
  "nitro-loadstart": CustomEvent<NitroLoadStartDetail>;
  "nitro-progress": CustomEvent<NitroProgressDetail>;
  /** The first page/sheet/slide is painted and usable; the rest may still be loading. */
  "nitro-ready": CustomEvent<Record<string, never>>;
  /** Everything is loaded. */
  "nitro-load": CustomEvent<Record<string, never>>;
  "nitro-error": CustomEvent<NitroErrorDetail>;
}
export interface NitroOpenOptions {
  /**
   * Cancel the open. `loadUrl` aborts the fetch and body read; every loader aborts the worker
   * parse by terminating the worker (replaced for the next open). The promise rejects with
   * `name === "AbortError"` (`code: "aborted"`), the previous document and position stay on
   * screen, and no `error` / `nitro-error` event fires: a user abort is not an error.
   */
  signal?: AbortSignal;
  /** Applied before the requested frame; does not focus or emit nitro-change. */
  position?: NitroPositionInput;
  /** Opt-in: focus the editor after load. Same as the `autofocus` attribute. */
  focus?: boolean;
  /** URL sources only: headers added to every request (a function is called per request).
   *  A throwing hook rejects the open with code `request_hook_failed` and the thrown error as `cause`. */
  headers?: HeadersInit | ((url: string) => HeadersInit | Promise<HeadersInit>);
  /** URL sources only: replaces `fetch` for every request. */
  fetch?: (url: string, init: RequestInit) => Promise<Response>;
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
/** Detail of `nitro-slideshow` (pptx): fired when a show starts and when it ends. `slide` is the zero-based slide
 * showing at that moment (the starting slide, or the slide the editor is left on). `mode` and `fullscreenError`
 * are on `start` only: `"overlay"` plus the refusal reason when the Fullscreen API was refused. */
export interface NitroSlideShowDetail {
  state: "start" | "end";
  slide: number;
  mode?: "fullscreen" | "overlay";
  fullscreenError?: { code: string; message: string } | null;
}
/** Bubbles and is composed. */
export type NitroSlideShowEvent = CustomEvent<NitroSlideShowDetail>;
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
  /** Save using the opened filename and OOXML MIME type. Pending-input semantics match save(). */
  saveAs(): Promise<NitroSaveResult>;
  /** Sets `data-theme` and the `--nx-*` variables on the element. A string attribute may also hold JSON tokens. */
  theme: NitroTheme | null;
  /** Word editor spelling: use this checker instead of the built-in dictionary. `spellcheck="false"` (attribute or `spellcheck = false`) disables squiggles and never loads the dictionary. */
  spellchecker?: NitroSpellchecker | null;
  /** Override the location of the lazily fetched en-US word list. */
  spellDictionaryUrl?: string;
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
  /** Replace active highlights (xlsx only in phase 1). Never marks the document dirty or modifies saved bytes. */
  setHighlights(list: NitroHighlight[]): Promise<NitroHighlightsResult>;
  /** Add or update highlights (xlsx only in phase 1). */
  addHighlights(list: NitroHighlight[]): Promise<NitroHighlightsResult>;
  /** Remove a highlight by id. */
  removeHighlight(id: string): Promise<boolean>;
  /** Clear all highlights. */
  clearHighlights(): Promise<void>;
  /** Return currently active highlights synchronously. */
  getHighlights(): NitroHighlight[];
  /** Switch sheet and scroll so the highlight range is visible without changing selection or focus. */
  revealHighlight(id: string): Promise<boolean>;
}
export class NitroXmlElement extends ShellViewerElement {}

export function defineNitroXlsx(): void;
export class NitroXlsxElement extends ShellViewerElement {}
export function defineNitroPptx(): void;
export class NitroPptxElement extends ShellViewerElement {
  /**
   * Present the deck full-screen, rendered by the same painter as the editor. `from` is a zero-based slide index
   * (clamped, like `setPosition({ slide })`); omitted starts at the slide currently shown. Uses the Fullscreen API
   * and falls back to a full-viewport overlay when the browser refuses (`data-slideshow="overlay"`).
   * Keys: Right/Down/Space/PageDown/click next; Left/Up/PageUp back; Home/End; number + Enter; Esc exits on the
   * slide being shown. F5 (from the beginning) and Shift+F5 (from the current slide) start it while the viewer
   * has focus. Emits `nitro-slideshow` on start and end. Rejects with a `NitroError` (`no_document`, `no_slides`).
   */
  startSlideShow(opts?: { from?: number }): Promise<void>;
  /** End the show started by `startSlideShow()` or F5; resolves when the editor is back. No-op when none is running. */
  endSlideShow(): Promise<void>;
}
export function defineNitroDocx(): void;
export class NitroDocxElement extends ShellViewerElement {
  /** Track Changes: while on, typing and deleting write `w:ins` / `w:del` for `reviewAuthor`. Emits `nitro-track-changes`. */
  trackChanges: boolean;
  /** Author name written on tracked changes. Defaults to "Author". */
  reviewAuthor: string;
}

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
    "nitro-spell-add": NitroSpellAddEvent;
    "nitro-change": NitroChangeEvent;
    "nitro-mode": NitroModeEvent;
    "nitro-save": NitroSaveEvent;
    "nitro-copy": NitroCopyEvent;
    "nitro-find": NitroFindEvent;
    "nitro-slideshow": NitroSlideShowEvent;
  }
}
