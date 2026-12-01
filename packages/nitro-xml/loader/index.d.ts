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
 * Edit commands accepted by `applyEdit`. Pass an object (or its `JSON.stringify`) with a
 * `command` field naming the op; the remaining fields are its arguments. Indices are 0-based.
 * Unknown commands are rejected with an error that lists the valid ones for the open format.
 */
export type NitroXlsxEditCommand =
  | { command: "setCellInput"; sheet: number; row: number; col: number; text: string }
  | { command: "setCellValue"; sheet: number; row: number; col: number; value: string | number | boolean | null }
  | { command: "setCellBlock"; sheet: number; row: number; col: number; rows: string[][] }
  | { command: "applyStyle" | "applyCellStyle"; sheet: number; range: string; patch: Record<string, unknown> }
  | { command: "addSheet"; name: string }
  | { command: "renameSheet"; index: number; name: string }
  | { command: "deleteSheet"; index: number }
  | { command: "insertRows" | "deleteRows" | "insertColumns" | "deleteColumns"; sheet: number; at: number; count: number };

export type NitroDocxEditCommand =
  | { command: "setParagraphText"; blockIndex: number; text: string; bold?: boolean; italic?: boolean }
  | { command: "setRunFormatting"; blockIndex: number; runIndex: number; bold?: boolean; italic?: boolean; underline?: boolean; size?: number; color?: string }
  | { command: "setParagraphAlign"; blockIndex: number; align: string }
  | { command: "setTableCellText"; blockIndex: number; row: number; col: number; text: string }
  | { command: "insertTableRow" | "deleteTableRow" | "insertTableColumn" | "deleteTableColumn"; blockIndex: number; at: number };

export type NitroPptxEditCommand =
  | { command: "setShapeText"; slideIndex: number; elementIndex: number; text: string }
  | { command: "setShapeTextStyle"; slideIndex: number; elementIndex: number; bold?: boolean; italic?: boolean }
  | { command: "patchShapeGeometry"; slideIndex: number; elementIndex: number; x?: number; y?: number; width?: number; height?: number }
  | { command: "addShape"; slideIndex: number; shapeType: string; x: number; y: number; width: number; height: number; id?: string }
  | { command: "deleteShape" | "duplicateShape"; slideIndex: number; elementIndex: number; newId?: string }
  | { command: "bringForward" | "sendBackward" | "bringToFront" | "sendToBack"; slideIndex: number; elementId: string }
  | { command: "addSlide"; at: number }
  | { command: "deleteSlide" | "duplicateSlide"; index: number }
  | { command: "reorderSlide"; from: number; to: number };

/** Ribbon / chrome commands shared by all formats, e.g. `{ command: "home.bold" }`. */
export type NitroChromeEditCommand = { command: `${"home" | "edit" | "file" | "sheet" | "cells" | "format" | "insert"}.${string}` };

export type NitroEditCommand =
  | NitroXlsxEditCommand
  | NitroDocxEditCommand
  | NitroPptxEditCommand
  | NitroChromeEditCommand;

/** `applyEdit` resolves to a JSON string of this shape (parse with `JSON.parse`). */
export interface NitroEditResult {
  /** True when the command asked the host to save. */
  save?: boolean;
  ribbonAction?: string | null;
  [key: string]: unknown;
}

export function openDocument(
  bytes: ArrayBuffer | Uint8Array,
  opts?: { name?: string; fontSource?: unknown },
): Promise<DocumentSession>;
export class DocumentSession {
  dispose(): void;
  tick(): Promise<unknown>;
  save(): Promise<Uint8Array>;
  applyEdit(spec: NitroEditCommand | string): Promise<string>;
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
  applyEdit(spec: NitroEditCommand | string): Promise<string>;
  editorKey(ev: unknown, mac?: boolean): Promise<string>;
  /** Resolves after first editable paint + soft-share unlock (no-op when read-only). */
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
