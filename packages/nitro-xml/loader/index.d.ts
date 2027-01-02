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

/** An explicit font entry: a font file/source URL with family metadata, a stylesheet URL string, or a name mapping. */
export type FontEntry =
  | { family: string; url: string; weight?: string; style?: string }
  | FontMapping
  | string;

/**
 * Draw the font a document names (`family`, e.g. "Calibri") with another font (`use`). `use` is a family or a list
 * tried in order: another entry of the same `fonts` list with that family (all its weights), a web font from
 * `fontSource` when it is set to a CSS2 URL (Google's `https://fonts.googleapis.com/css2` or a mirror), else a font
 * installed on the device. Applies to drawing and measuring in Word, Excel and PowerPoint, from the next load.
 */
export interface FontMapping {
  family: string;
  use: string | string[];
}

/** The names the font pickers list: an array replaces the list; a function gets the default list and returns one. */
export type FontNames = string[] | ((defaults: string[]) => string[]);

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

/** Opcodes of the render command buffer (one byte each). */
export const Op: Readonly<{
  FillRect: 1; StrokeRect: 2; DrawImage: 3; DrawText: 4; CreateElement: 5; SetAttr: 6;
  AppendChild: 7; SetText: 8; SetStyle: 9; SetInnerMarkup: 10; PlaceBox: 11; ReplaceChild: 13;
}>;
/** Where `applyCommandBuffer` draws. `nodes` and `images` are created on first use and reused across frames. */
export interface CommandBufferTarget {
  canvas?: CanvasRenderingContext2D | null;
  root?: Element | null;
  /** Keep the existing children of `root` instead of replacing them. */
  append?: boolean;
  nodes?: Map<number, Element>;
  images?: Map<number, unknown>;
}
/** `ops` counts applied commands; `part` is true for a partial frame; `error` names the first bad opcode. */
export interface CommandBufferResult { ops: number; part?: boolean; error?: string }
export function applyCommandBuffer(bytes: Uint8Array, target: CommandBufferTarget): CommandBufferResult;
/** ARGB (`0xAARRGGBB`) to a CSS `rgb()` / `rgba()` string. */
export function cssColor(argb: number): string;

export const EventKind: Readonly<{ Input: 1; Pointer: 2; Wheel: 3; Keyboard: 4; Composition: 5; Resize: 6 }>;
export const EVENT_VERSION: number;
interface NitroEventBase { time_ms: number }
interface NitroEventMods { mods?: number; shiftKey?: boolean; ctrlKey?: boolean; altKey?: boolean; metaKey?: boolean }
export type NitroInputEvent =
  | (NitroEventBase & { kind: 1; text_id: number })
  | (NitroEventBase & NitroEventMods & { kind: 2; x: number; y: number; type: number; button: number; buttons: number })
  | (NitroEventBase & { kind: 3; x: number; y: number; dx: number; dy: number })
  | (NitroEventBase & NitroEventMods & { kind: 4; key_id: number; code_id: number; type: number })
  | (NitroEventBase & { kind: 5; type: number; text_id: number })
  | (NitroEventBase & { kind: 6; width: number; height: number; dpr: number });
/** Encodes events into the versioned little-endian batch the core reads. Throws on an unknown `kind`. */
export function encodeEventBatch(events: readonly NitroInputEvent[]): Uint8Array;
export interface NitroEventCoalescer {
  /** Queue an event; resizes and pointer moves replace the pending one of their kind. */
  push(ev: NitroInputEvent): void;
  /** Send what is queued now; returns the encoded batch, or `null` when nothing was queued. */
  flushNow(): Uint8Array | null;
  /** Events still queued. */
  readonly length: number;
  /** Batches sent so far. */
  readonly f: number;
}
export function createEventCoalescer(flush: (batch: Uint8Array) => void): NitroEventCoalescer;

/** The measure / layout-read half of a core handle that the flush helpers call. */
export interface MeasureHandle {
  measureCount: number;
  takeMeasureReqs?(): unknown;
  resolve(id: number): string | undefined;
  setMeasureResults(widths: Float64Array, gen?: unknown): void;
}
export interface LayoutReq { nodeId: number; kind: number; propId: number }
export type LayoutReqs = LayoutReq[] & { gen?: number };
export interface LayoutReadHandle {
  layoutCount: number;
  takeLayoutReqs?(): LayoutReqs;
  setLayoutResults(results: Float64Array, gen?: number): void;
}
/** Measures queued text with `ctx` and hands the widths back to the core. Returns the request count. */
export function flushMeasureBatch(handle: MeasureHandle, ctx: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null): number;
export const LayoutReadKind: Readonly<{ SpanRect: 1; ScrollHeight: 2; ComputedStyle: 3; NaturalWidth: 4; ContentRect: 5 }>;
export const LAYOUT_RESULT_LANES: number;
/** Reads queued layout requests from the DOM (`nodes` from the command-buffer target). Returns the request count. */
export function flushLayoutReadBatch(handle: LayoutReadHandle, nodes: Map<number, Element> | null | undefined): number;
export function readLayoutReqsFromMemory(
  handle: { layoutCount: number; layoutNodePtr: number | (() => number); layoutKindPtr: number | (() => number); layoutPropPtr: number | (() => number) },
  memory: WebAssembly.Memory,
): LayoutReqs;
export function packLayoutReqs(
  nodes: ArrayLike<number>,
  kinds: ArrayLike<number>,
  props: ArrayLike<number>,
  gen?: number,
): LayoutReqs;

/**
 * Typed `applyEdit` commands. The `command` names are the op ids of `edits/schema.json`
 * (the same vocabulary the edit corpus replays). Indexes are 0-based. Pass an object (or its
 * `JSON.stringify`) to `applyEdit`; an unknown `command` rejects with a message listing the
 * valid ids for the open document's format.
 */
export interface XlsxCellInputEdit { command: "setCellInput"; sheet: number; row: number; col: number; /** Typed as in the formula bar: `=SUM(A1:A3)`, `42`, `hello`. */ text: string }
export interface XlsxCellValueEdit { command: "setCellValue"; sheet: number; row: number; col: number; value: string | number | boolean | null }
export interface XlsxApplyStyleEdit { command: "applyStyle"; sheet: number; /** A1 range, e.g. `A1:C3`. */ range: string; /** Style patch, e.g. `{ font: { bold: true }, fill: … }`. Font and alignment keys may also sit at the top (`{ bold: true, horizontal: "center" }`); a key under `font`/`alignment` wins. */ patch: Record<string, unknown> }
export interface XlsxApplyCellStyleEdit { command: "applyCellStyle"; sheet: number; range: string; /** Named cell style. */ name: string }
export interface XlsxAddSheetEdit { command: "addSheet"; name?: string; at?: number }
export interface XlsxRenameSheetEdit { command: "renameSheet"; index: number; name: string }
export interface XlsxDeleteSheetEdit { command: "deleteSheet"; index: number }
/** Insert or delete rows or columns. Charts follow (their series ranges and boxes move as in Excel); a chart that cannot is refused with `shift_chart_ref_unsupported` and nothing changes. */
export interface XlsxRowColEdit { command: "insertRows" | "deleteRows" | "insertColumns" | "deleteColumns"; sheet: number; at: number; count: number }
/** Every chart type the engine writes: Office's clustered, stacked and 100% forms, and columns with a line. */
export type NitroChartType =
  | "column" | "column-stacked" | "column-percent" | "bar" | "bar-stacked" | "bar-percent"
  | "line" | "line-markers" | "line-stacked" | "area" | "area-stacked" | "area-percent"
  | "pie" | "doughnut" | "scatter" | "scatter-lines" | "combo" | "combo-secondary";
/** Charts (#606), made here or in the file: `getContent()` lists them with their `id`. A bad or missing argument rejects with `chart_bad_argument`, an unknown id with `chart_not_found`. */
export interface XlsxInsertChartEdit { command: "insertChart"; sheet: number; /** A1 range; one cell charts its current region. */ range: string; kind: NitroChartType }
export interface XlsxSetChartTypeEdit { command: "setChartType"; id: number; kind: NitroChartType }
/** Chart Design: what a field leaves out stays as it is; empty title text takes that title off. */
export interface XlsxSetChartLookEdit { command: "setChartLook"; id: number; kind?: NitroChartType; title?: string; legend?: "none" | "right" | "top" | "left" | "bottom"; labels?: "none" | "value" | "percent"; gridlines?: boolean; categoryTitle?: string; valueTitle?: string }
/** Point a chart at a new source range of its own sheet, or, for a chart that came with the file, of any (`Data!A1:C9`; rejects with `chart_bad_range`, `chart_empty_selection`, `chart_no_numeric_series`, `chart_too_large`). */
/** Which cells a chart reads. `seriesIn` alone keeps the cells and turns the series the other way (Switch Row/Column). */
export interface XlsxSetChartRangeEdit { command: "setChartRange"; id: number; range?: string; seriesIn?: "rows" | "columns" }
/** Set the title text; empty text removes the title (at most 255 characters, no control characters). */
export interface XlsxSetChartTitleEdit { command: "setChartTitle"; id: number; title: string }
export interface XlsxSetChartBoxEdit { command: "setChartBox"; id: number; x: number; y: number; w: number; h: number }
/** Move a chart by `dx`, `dy` pixels (at 100% zoom); a nudge that would move nothing is refused as `chart_no_change`. */
export interface XlsxNudgeChartEdit { command: "nudgeChart"; id: number; dx: number; dy: number }
export interface XlsxDeleteChartEdit { command: "deleteChart"; id: number }
/** Excel tables. `row` and `col` name any cell of the table. Refusals: `table_not_found`, `table_overlap`, `table_name`, `table_name_taken`, `table_range`, `table_merged`, `table_filter`, `table_totals_row`. */
export interface XlsxCreateTableEdit { command: "createTable"; sheet: number; /** A1 range; one cell takes its current region. */ range: string; /** Whether the first row names the columns; guessed when left out. */ headers?: boolean; /** A built-in style name; `TableStyleMedium2` when left out. */ style?: string }
export interface XlsxSetTableOptionsEdit { command: "setTableOptions"; sheet: number; row: number; col: number; name?: string; /** The whole table with its header row; the header stays in its row. */ range?: string; /** Off empties the header cells; on puts the column names back, over the table or in a new row. */ headerRow?: boolean; totalsRow?: boolean; filterButton?: boolean; bandedRows?: boolean; bandedColumns?: boolean; firstColumn?: boolean; lastColumn?: boolean }
export interface XlsxSetTableStyleEdit { command: "setTableStyle"; sheet: number; row: number; col: number; style: string }
export interface XlsxTableAtEdit { command: "addTableRow" | "convertTableToRange"; sheet: number; row: number; col: number }
/** Sparklines: `data` has a row or a column for each cell of `location`. Refusals: `sparkline_data_range`, `sparkline_location`, `sparkline_not_found`, `sparkline_invalid`. */
export interface XlsxInsertSparklinesEdit { command: "insertSparklines"; sheet: number; kind: "line" | "column" | "winloss"; /** `B2:M8` or `'Other sheet'!B2:M8`. */ data: string; /** One column or one row of cells on `sheet`. */ location: string }
/** Change the sparkline group that has a sparkline at `row`, `col`; what is left out stays as it is. */
export interface XlsxSetSparklinesEdit { command: "setSparklines"; sheet: number; row: number; col: number; kind?: "line" | "column" | "winloss"; high?: boolean; low?: boolean; negative?: boolean; first?: boolean; last?: boolean; markers?: boolean; axis?: boolean; /** One scale for the whole group. */ sameScale?: boolean; /** `accent1` to `accent6` or `dark1` (they follow the theme), or `#RRGGBB`. */ color?: string; /** Edit Data: what the group reads and the cells it stands in, as for `insertSparklines`. */ data?: string; location?: string; /** With `data` or `location`: only the sparkline of this cell. */ one?: boolean }
/** Take out the sparklines in `range`, or with `group` the whole groups they belong to. */
export interface XlsxClearSparklinesEdit { command: "clearSparklines"; sheet: number; range: string; group?: boolean }
/**
 * Copy the cells of `from` to `sheet`, `row`, `col` (the top left cell), as Excel's Paste Special does, without the clipboard.
 * `mode` is what comes along (`all` when left out; `link` writes formulas that read the copied cells). `operation` puts the copied
 * numbers together with the ones that are there.
 */
export interface XlsxPasteCellsEdit { command: "pasteCells"; from: { sheet: number; range: string }; sheet: number; row: number; col: number; mode?: "all" | "formats" | "noBorders" | "formulas" | "formulasNumberFormats" | "values" | "valuesNumberFormats" | "valuesSourceFormats" | "columnWidths" | "validation" | "comments" | "link"; operation?: "add" | "subtract" | "multiply" | "divide"; /** Blank cells leave what is there. */ skipBlanks?: boolean; /** Rows become columns. */ transpose?: boolean; keepColumnWidths?: boolean }
/** A column of a PivotTable's data: its name, or its position from 0. */
export type XlsxPivotField = string | number;
export type XlsxPivotFunction = "sum" | "count" | "average" | "max" | "min" | "product" | "countNums" | "stdDev" | "stdDevp" | "var" | "varp";
/** A value to work out. Left out, `function` is `sum` for numbers and `count` for anything else, `name` is like "Sum of Sales" and `numberFormat` the format of the data. */
export interface XlsxPivotValue { field: XlsxPivotField; function?: XlsxPivotFunction; /** The number as its share of a total, or beside the other items of a `base` field: added up along them (`runTotal`), or as the difference from (`difference`, `percentDiff`) or share of (`percent`) one of them. */ showAs?: "normal" | "percentOfTotal" | "percentOfCol" | "percentOfRow" | "runTotal" | "difference" | "percent" | "percentDiff"; /** A field in `rows` or `columns`; the innermost row field when left out. */ base?: XlsxPivotField; /** What to compare with: the item before (when left out), the one after, or one as it reads in the report. */ baseItem?: "previous" | "next" | string | number | boolean | null; name?: string; numberFormat?: string }
/** What a PivotTable shows. Each list replaces the one it had; what is left out stays. A field is on one of `rows`, `columns` and `filters`. */
export interface XlsxPivotLayout {
  rows?: XlsxPivotField[]; columns?: XlsxPivotField[]; filters?: XlsxPivotField[]; values?: (XlsxPivotField | XlsxPivotValue)[];
  /** The items not shown, by field name, as they read in the report; `[]` shows all of them again. */
  hide?: Record<string, (string | number | boolean | null)[]>;
  sort?: Record<string, "ascending" | "descending">;
  /**
   * Shows a column of dates by these units; `[]` shows its single dates again. The smallest unit takes the column's place and the
   * others are fields of their own, `Years (Date)`, put before it in `rows` or `columns`. A column of numbers takes steps instead:
   * `{ by: 10 }`, with `start` and `end` where they are not the data's own. Refused with `pivot_cannot_group` for a column that
   * holds anything but dates, or anything but numbers.
   */
  group?: Record<string, ("days" | "months" | "quarters" | "years")[] | { start?: number; end?: number; by?: number }>;
  /**
   * Calculated fields by name: a formula over the other fields (`{ Margin: "Profit/Sales" }`; a name with spaces goes in single
   * quotes), worked out from their sums on every line, totals included. A new one goes to `values` unless the same command lists
   * those. `{ name, formula }` renames one, `null` deletes it. They can only stand in `values`. A formula that can't be read is
   * refused with `pivot_formula`.
   */
  calculated?: Record<string, string | { name?: string; formula?: string } | null>;
  /** Fold one item of a row field, or with no `item` all of them; `collapsed: false` unfolds. */
  collapse?: { field: XlsxPivotField; item?: string | number | boolean | null; collapsed?: boolean };
  layout?: "compact" | "outline" | "tabular"; subtotals?: boolean; /** The row of totals at the end. */ grandTotalRow?: boolean; /** The column of totals at the end. */ grandTotalColumn?: boolean;
  /** `PivotStyleLight16` and the like; `null` for none. */
  style?: string | null; rowHeaders?: boolean; columnHeaders?: boolean; bandedRows?: boolean; bandedColumns?: boolean;
  name?: string;
  /** Take the place of cells that hold something; refused with `pivot_would_overwrite` otherwise. */
  replace?: boolean;
}
/**
 * Make a PivotTable. Its numbers are worked out by these commands alone: editing the data changes nothing until
 * `refreshPivotTables`, as in Excel. Refusals: `pivot_source`, `pivot_field_names`, `pivot_invalid`, `pivot_name_taken`,
 * `pivot_nothing_shown`, `pivot_overlap`, `pivot_no_room`, `pivot_too_big`, `pivot_would_overwrite`, `pivot_not_found`, `pivot_unsupported`.
 */
export interface XlsxCreatePivotTableEdit extends XlsxPivotLayout { command: "createPivotTable"; /** The sheet a `source` or `to` without a sheet name is on. */ sheet: number; /** `Data!A1:F500` with the column names in its first row, or the name of a table or a range. Left out, the data around `row`, `col`. */ source?: string; row?: number; col?: number; /** Its top left cell, like `G3` or `Summary!A3`; a new sheet when left out. */ to?: string }
/** Change the PivotTable named `pivot`, or the one at `row`, `col`. `source` gives it other data. */
export interface XlsxSetPivotTableEdit extends XlsxPivotLayout { command: "setPivotTable"; sheet: number; pivot?: string; row?: number; col?: number; source?: string }
/** The rows of data behind the number at `row`, `col` of a PivotTable, as a table on a new sheet (a double-click in Excel). Refusals: `pivot_not_found`, `pivot_no_rows`. */
export interface XlsxShowPivotDetailsEdit { command: "showPivotDetails"; sheet: number; row: number; col: number }
/** Work PivotTables out again from their data as it is now: one (`pivot`, or `row` and `col`), or with `all` every one in the workbook. */
export interface XlsxRefreshPivotTablesEdit { command: "refreshPivotTables"; sheet: number; all?: boolean; pivot?: string; row?: number; col?: number; replace?: boolean }
/** Take a PivotTable and its cells off the sheet; its data stays, and its slicers go with it. */
export interface XlsxRemovePivotTableEdit { command: "removePivotTable"; sheet: number; pivot?: string; row?: number; col?: number }
/** `SlicerStyleLight1` to `6` and `SlicerStyleDark1` to `6`: the theme's six accent colours. */
export type XlsxSlicerStyle = `SlicerStyle${"Light" | "Dark"}${1 | 2 | 3 | 4 | 5 | 6}`;
/**
 * Add filter buttons on the sheet `sheet`, one slicer for each field: of the table `table` or the PivotTable `pivot`, or of the one
 * at `row`, `col`. A PivotTable's slicer can filter by a field that is not in the report. Refusals: `slicer_no_source`,
 * `slicer_invalid`, and a PivotTable's own.
 */
export interface XlsxInsertSlicerEdit { command: "insertSlicer"; sheet: number; fields: string[]; table?: string; pivot?: string; row?: number; col?: number }
/** Change the slicer `name` (as `getSlicers()` gives it). `crossFilter` is what becomes of buttons whose rows other filters hide; `box` is its place in pixels at 100% zoom. Refusals: `slicer_not_found`, `slicer_invalid`, `slicer_no_change`. */
export interface XlsxSetSlicerEdit { command: "setSlicer"; name: string; caption?: string; showCaption?: boolean; /** Buttons side by side, 1 to 100. */ columns?: number; style?: XlsxSlicerStyle; descending?: boolean; crossFilter?: "showItemsWithDataAtTop" | "showItemsWithNoData" | "none"; /** PivotTables only: leave those buttons out. */ hideNoData?: boolean; box?: { x: number; y: number; w: number; h: number } }
/** Press the buttons named by `items` and no others; `null` clears the filter. `replace` as for `setPivotTable`. */
export interface XlsxSetSlicerItemsEdit { command: "setSlicerItems"; name: string; items: string[] | null; replace?: boolean }
/** Delete a slicer. What it filtered stays filtered, except a PivotTable's field that is not in the report. */
export interface XlsxDeleteSlicerEdit { command: "deleteSlicer"; name: string }
/** What people may still do on a protected sheet; what is left out is not allowed. `objects` covers charts and notes. */
export type XlsxProtectionAllowance = "formatCells" | "formatColumns" | "formatRows" | "insertColumns" | "insertRows" | "insertHyperlinks" | "deleteColumns" | "deleteRows" | "sort" | "autoFilter" | "pivotTables" | "objects" | "scenarios" | "selectLockedCells" | "selectUnlockedCells";
/**
 * Review > Protect Sheet. While a sheet is protected, every edit of its locked cells is refused with `sheet_protected`,
 * for typing, commands and `applyEdit` alike (cells are locked unless their style says `protection: { locked: false }`).
 * `protect: false` takes it off. A sheet with a password needs `hash`: get it with
 * `el.shellAction("host-protection", JSON.stringify({ check: password }))`, or, for a new one,
 * `{ password, salt: [16 random bytes] }`. A plain password is never part of an edit.
 */
export interface XlsxProtectSheetEdit { command: "protectSheet"; sheet: number; protect?: boolean; allow?: Partial<Record<XlsxProtectionAllowance, boolean>>; hash?: string | { algorithmName: string; hashValue: string; saltValue: string; spinCount: number } }
/** New Comment on a cell that has neither a comment nor a note. `created` is ISO 8601 (default: now). */
export interface XlsxAddCommentEdit { command: "addComment"; sheet: number; row: number; col: number; text: string; author?: string; created?: string }
/** `parentId`: the comment (or any reply of it) to answer. A reply reopens a resolved comment. */
export interface XlsxReplyCommentEdit { command: "replyToComment"; parentId: string; text: string; author?: string; created?: string }
export interface XlsxEditCommentEdit { command: "editComment"; id: string; text: string }
export interface XlsxResolveCommentEdit { command: "resolveComment"; id: string; resolved?: boolean }
/** A comment goes with its replies; a reply goes alone. */
export interface XlsxDeleteCommentEdit { command: "deleteComment"; id: string }
export type XlsxEditCommand =
  | XlsxCellInputEdit | XlsxCellValueEdit | XlsxApplyStyleEdit | XlsxApplyCellStyleEdit
  | XlsxAddSheetEdit | XlsxRenameSheetEdit | XlsxDeleteSheetEdit | XlsxRowColEdit
  | XlsxInsertChartEdit | XlsxSetChartTypeEdit | XlsxSetChartLookEdit | XlsxSetChartRangeEdit | XlsxSetChartTitleEdit
  | XlsxSetChartBoxEdit | XlsxNudgeChartEdit | XlsxDeleteChartEdit
  | XlsxCreateTableEdit | XlsxSetTableOptionsEdit | XlsxSetTableStyleEdit | XlsxTableAtEdit
  | XlsxInsertSparklinesEdit | XlsxSetSparklinesEdit | XlsxClearSparklinesEdit | XlsxProtectSheetEdit
  | XlsxPasteCellsEdit
  | XlsxCreatePivotTableEdit | XlsxSetPivotTableEdit | XlsxShowPivotDetailsEdit | XlsxRefreshPivotTablesEdit | XlsxRemovePivotTableEdit
  | XlsxInsertSlicerEdit | XlsxSetSlicerEdit | XlsxSetSlicerItemsEdit | XlsxDeleteSlicerEdit
  | XlsxAddCommentEdit | XlsxReplyCommentEdit | XlsxEditCommentEdit | XlsxResolveCommentEdit | XlsxDeleteCommentEdit;

/**
 * Which paragraph an edit acts on: `blockIndex` (position, as `getContent()` lists it at that
 * moment) or `paraId` (the paragraph's stable id from `getContent()`, which survives saves,
 * reloads and edits before it; #698). A `paraId` no paragraph has is refused as `unknown_para_id`.
 */
export type DocxParagraphTarget = { blockIndex: number; paraId?: never } | { paraId: string; blockIndex?: never };
export type DocxParagraphTextEdit = { command: "setParagraphText"; text: string; bold?: boolean; italic?: boolean; fontSize?: number; color?: string } & DocxParagraphTarget;
export type DocxRunFormattingEdit = { command: "setRunFormatting"; runIndex?: number; bold?: boolean; italic?: boolean; underline?: boolean; fontSize?: number; color?: string } & DocxParagraphTarget;
export type DocxParagraphAlignEdit = { command: "setParagraphAlign"; align: "left" | "center" | "right" | "justify" | (string & {}) } & DocxParagraphTarget;
export interface DocxTableCellTextEdit { command: "setTableCellText"; blockIndex: number; row: number; col: number; text: string }
export interface DocxTableStructureEdit { command: "insertTableRow" | "deleteTableRow" | "insertTableColumn" | "deleteTableColumn"; blockIndex: number; at: number }
export interface DocxRevisionEdit { command: "acceptRevision" | "rejectRevision"; id: string }
export interface DocxAllRevisionsEdit { command: "acceptAllRevisions" | "rejectAllRevisions" }
export type DocxAddCommentEdit = { command: "addComment"; runIndex?: number; author: string; text: string; id?: string } & DocxParagraphTarget;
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
/** An equation in Office's linear format (`x=(-b±√(b^2-4ac))/2a`), or a gallery equation by `builtin` name; saved as Office Math. Centred at `x`, `y` px. */
export interface PptxAddEquationEdit { command: "addEquation"; slideIndex: number; linear?: string; builtin?: string; x?: number; y?: number; id?: string }
export interface PptxSetEquationEdit extends PptxShapeTarget { command: "setEquation"; linear?: string; builtin?: string }
export type PptxSmartArtLayout = "blockList" | "verticalBlockList" | "process" | "cycle" | "orgChart" | "venn";
/** One Text Pane line: a string, or `{ text, level }` (level 0 to 4, at most one deeper than the line above). */
export type PptxSmartArtItem = string | { text: string; level?: number };
export interface PptxAddSmartArtEdit { command: "addSmartArt"; slideIndex: number; layout?: PptxSmartArtLayout; items?: PptxSmartArtItem[]; text?: string; x?: number; y?: number; width?: number; height?: number; id?: string }
export interface PptxSetSmartArtEdit extends PptxShapeTarget { command: "setSmartArt"; layout?: PptxSmartArtLayout; items?: PptxSmartArtItem[]; text?: string }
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
  | PptxSlideTableColumnEdit | PptxAddEquationEdit | PptxSetEquationEdit | PptxAddSmartArtEdit
  | PptxSetSmartArtEdit;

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

type JournalBytes = Uint8Array | ArrayBuffer | number[];
/** An `edits/*.json` op entry. */
export type JournalOp = Record<string, unknown>;
export interface JournalSnapshot { originalBytes: Uint8Array; ops: JournalOp[]; lastGoodSave: Uint8Array | null }
export type JournalRecovery<S> =
  | { ok: true; session: S; lastGoodSave: Uint8Array | null }
  | { ok: false; lastGoodSave: Uint8Array | null; error: unknown };
/** Append-only edit journal for crash recovery (ADR 0003). Every getter returns a copy. */
export interface EditJournal {
  originalBytes(): Uint8Array;
  append(op: JournalOp): void;
  ops(): JournalOp[];
  snapshot(): JournalSnapshot;
  markSave(blob: JournalBytes): void;
  lastGoodSave(): Uint8Array | null;
  /** Opens the original in a fresh session and replays the ops; checks the fingerprint when both are given. */
  recover<S>(ctx: {
    openFresh: (original: Uint8Array) => Promise<S> | S;
    applyOps: (session: S, op: JournalOp) => Promise<void> | void;
    fingerprint?: (session: S) => Promise<string> | string;
    expectedFingerprint?: string;
  }): Promise<JournalRecovery<S>>;
}
export function createJournal(originalBytes: JournalBytes, opts?: { ops?: JournalOp[]; lastGoodSave?: JournalBytes | null }): EditJournal;

/** One entry in {@link NitroMergeReport.conflicts}. `cell` is an A1 address in the merged file. */
export interface NitroMergeConflict {
  kind:
    | "cell"
    | "format"
    | "changedHereDeletedThere"
    | "rowDeletedHereChangedThere"
    | "columnDeletedHereChangedThere"
    | "sheetDeletedHereChangedThere"
    | "sheetDeletedThereChangedHere"
    | "sheetName"
    | "rowFormat"
    | "columnFormat"
    | "mergedCells"
    | "dataValidation"
    | "definedName"
    | "sheetAddedBothSides";
  /** Absent for a workbook-level defined name. */
  sheet?: string;
  /** `definedName`: the name. */
  name?: string;
  /** `sheetAddedBothSides`: the name this side's sheet was given. */
  renamedTo?: string;
  cell?: string;
  index?: number;
  base?: unknown;
  mine?: unknown;
  theirs?: unknown;
  /** Which side's value the merged file holds: the `prefer` side. */
  kept?: "mine" | "theirs" | "both";
}
export interface NitroMergeReport {
  /** `"theirs"` or `"mine"` when one side had no changes and is returned as is; else `"merged"`. */
  result: "merged" | "theirs" | "mine";
  prefer: "theirs" | "mine";
  applied: {
    cells: number;
    formats: number;
    rowsInserted: number;
    rowsDeleted: number;
    columnsInserted: number;
    columnsDeleted: number;
    /** Rows and columns whose height or width, hidden flag or format was carried over. */
    lineFormats: number;
    /** Merged ranges added or removed. */
    mergedCells: number;
    /** Data-validation rules added or removed. */
    dataValidations: number;
    /** Defined names added, changed or removed. */
    definedNames: number;
    /** Sheets added on this side and carried over. */
    sheetsAdded: number;
  };
  conflictCount: number;
  /** Capped at 500; `conflictCount` is the full count. */
  conflicts: NitroMergeConflict[];
  /** Changes made on this side that the merge does not carry over yet (e.g. `notes`, `conditionalFormats`). */
  unmerged: { sheet: string | null; what: string }[];
  warnings: string[];
}
/**
 * Three-way merge of two edited copies of one .xlsx. `base` is the revision both started from,
 * `mine` this side's copy, `theirs` the newer revision found in storage (a colleague in Excel,
 * an agent, another tab). Returns `theirs` with this side's changes applied, so parts only they
 * touched stay byte for byte, plus a report. In a conflict the `prefer` side wins (default
 * `"theirs"`). Rejects with a `NitroError` (`bad_argument`, `merge_failed`).
 */
export function mergeXlsx(
  base: ArrayBuffer | Uint8Array,
  mine: ArrayBuffer | Uint8Array,
  theirs: ArrayBuffer | Uint8Array,
  opts?: { prefer?: "theirs" | "mine"; glueUrl?: string | URL; wasmUrl?: string | URL },
): Promise<{ bytes: Uint8Array; report: NitroMergeReport }>;
/** One entry in {@link NitroDocxMergeReport.conflicts}: a paragraph or table both sides touched. */
export interface NitroDocxMergeConflict {
  kind:
    | "changedBothSides"
    | "deletedThereChangedHere"
    | "deletedHereChangedThere"
    | "movedBothSides"
    | "deletedThereMovedHere"
    | "deletedHereMovedThere";
  /** Element name of the block: `p`, `tbl`, `sdt`, ... */
  block: string;
  /** Word paragraph id (`w14:paraId`) of the block's first paragraph, when it has one. */
  paraId: string | null;
  /** Short text of the block on each side (`null` where it was deleted). */
  base: string | null;
  mine: string | null;
  theirs: string | null;
  /** Which side's version the merged file holds: the `prefer` side. */
  kept: "mine" | "theirs";
}
/** A comment both sides changed: its text, deleted here and changed there, or its resolved state. */
export interface NitroDocxCommentConflict {
  kind: "commentChangedBothSides" | "commentDeletedHereChangedThere" | "commentState";
  /** Comment id (`w:id`) in the stored copy. */
  comment: string;
  /** For `commentState`: the comment paragraph's id and whether each side marks it resolved. */
  paraId?: string;
  mine?: boolean | null;
  theirs?: boolean | null;
  kept: "mine" | "theirs";
}
/** A footnote or endnote both sides touched. */
export interface NitroDocxNoteConflict {
  kind: "noteChangedBothSides" | "noteDeletedHereChangedThere" | "noteDeletedThereChangedHere";
  note: "footnote" | "endnote";
  /** Note id (`w:id`) in the stored copy. */
  id: string;
  /** Not set: a note conflict is keyed by `note` and `id`. */
  paraId?: undefined;
  kept: "mine" | "theirs";
}
/** A header or footer part both sides changed. */
export interface NitroDocxPartConflict {
  kind: "headerChangedBothSides" | "footerChangedBothSides";
  /** Part name, for example `word/footer2.xml`. */
  part: string;
  /** Not set: a header or footer conflict is keyed by `part`. */
  paraId?: undefined;
  /** Short text of the part on each side. */
  base: string | null;
  mine: string | null;
  theirs: string | null;
  kept: "mine" | "theirs";
}
/** A list, style, document setting or theme setting both sides changed. */
export interface NitroDocxSettingConflict {
  kind:
    | "listChangedBothSides"
    | "styleChangedBothSides"
    | "settingsChangedBothSides"
    | "themeChangedBothSides";
  /** For a list: its number (`w:numId`) in the stored copy, when a paragraph can use it. */
  numId?: string | null;
  /** For a style: its id and the name Word shows. */
  style?: string;
  name?: string | null;
  /** What clashed, for example `lvl:0/number` for the first level's numbering. */
  settings?: string[];
  /** Not set: a setting belongs to no paragraph. */
  paraId?: undefined;
  /** For the page background: the color on each side. */
  base?: string | null;
  mine?: string | null;
  theirs?: string | null;
  kept: "mine" | "theirs";
}
/** Report of {@link mergeDocx}, and of `mergeRemote` on a Word document. */
export interface NitroDocxMergeReport {
  /** `"theirs"` or `"mine"` when one side had no changes and is returned as is; else `"merged"`. */
  result: "merged" | "theirs" | "mine";
  prefer: "theirs" | "mine";
  applied: {
    /** Paragraphs and tables changed on this side and carried over. */
    blocksChanged: number;
    blocksInserted: number;
    blocksDeleted: number;
    /** Paragraphs and tables moved on this side. */
    blocksMoved: number;
    /** Tables both sides changed, merged cell by cell. */
    tablesMergedByCell: number;
    /** Links and pictures added on this side, with their relationships. */
    relationships: number;
    media: number;
    /** Paragraph and character styles added on this side. */
    styles: number;
    /** Existing styles changed on this side. */
    stylesChanged: number;
    /** Comments (and replies) added here, and existing ones edited, resolved or deleted here. */
    comments: number;
    commentsChanged: number;
    commentsDeleted: number;
    /** Numbered and bulleted list definitions added here, with fresh ids where taken. */
    lists: number;
    /** Existing lists changed on this side. */
    listsChanged: number;
    /** Footnotes and endnotes added or edited here. */
    notes: number;
    /** Header and footer parts edited or added here. */
    headers: number;
    /** Document settings, theme and font table changed here. */
    parts: number;
  };
  conflictCount: number;
  /** Capped at 500; `conflictCount` is the full count. */
  conflicts: (
    | NitroDocxMergeConflict
    | NitroDocxCommentConflict
    | NitroDocxNoteConflict
    | NitroDocxPartConflict
    | NitroDocxSettingConflict
  )[];
  /**
   * Changes made on this side that the merge does not carry over yet, so the host can tell the
   * person: a block whose `footnote`, `endnote` or `comment` could not be carried, a note or
   * comment (by `id` or `comment`, with `change`) or list (`numbering`, by `numId`) that could not
   * be placed, a `style` or list deleted here, a list, style or setting (by `settings`) that
   * depends on something the stored copy lacks, or another part (`header`, `footer`, ...) named by
   * `part`, with a `reason` where there is one.
   */
  unmerged: {
    what: string;
    block?: string;
    paraId?: string | null;
    text?: string;
    part?: string;
    style?: string;
    comment?: string;
    change?: "added" | "edited" | "deleted";
    numId?: string | null;
    name?: string | null;
    settings?: string[];
    id?: string;
    reason?: string;
  }[];
  warnings: string[];
}
/**
 * Three-way merge of two edited copies of one .docx. Paragraphs are matched by their Word
 * paragraph id (`w14:paraId`), so edits to different paragraphs both survive; a paragraph both
 * sides changed is a conflict that the `prefer` side wins (default `"theirs"`), and tables both
 * sides changed merge cell by cell. Moved paragraphs keep what the other side typed in them, and
 * lists, styles and settings merge setting by setting. Returns `theirs` with this side's changes applied, plus a
 * report. Rejects with a `NitroError` (`bad_argument`, `merge_failed`).
 */
export function mergeDocx(
  base: ArrayBuffer | Uint8Array,
  mine: ArrayBuffer | Uint8Array,
  theirs: ArrayBuffer | Uint8Array,
  opts?: { prefer?: "theirs" | "mine"; glueUrl?: string | URL; wasmUrl?: string | URL },
): Promise<{ bytes: Uint8Array; report: NitroDocxMergeReport }>;
/** One entry in {@link NitroPptxMergeReport.conflicts}: something in the deck both sides touched. */
export interface NitroPptxMergeConflict {
  kind:
    | "shapeChangedBothSides"
    | "shapeDeletedHereChangedThere"
    | "shapeDeletedThereChangedHere"
    | "slideDeletedHereChangedThere"
    | "slideDeletedThereChangedHere"
    | "slideOrderChangedBothSides"
    | "slideChangedBothSides"
    | "slideLayoutChangedBothSides"
    | "layoutChangedBothSides"
    | "layoutDeletedThereChangedHere"
    | "masterChangedBothSides"
    | "notesChangedBothSides"
    | "shapeOrderChangedBothSides"
    | "commentsChangedBothSides"
    | "themeChangedBothSides"
    | "presentationChangedBothSides"
    | "authorsChangedBothSides"
    | "tableStylesChangedBothSides";
  /** Slide id (`p:sldId/@id`) in the stored copy, for a conflict on a slide or its notes. */
  slide?: string;
  /** Name of the layout or master, for a conflict there. */
  layout?: string;
  master?: string;
  /** The conflict is in the slide's speaker notes. */
  notes?: true;
  /** Part name, for a conflict in the theme or the presentation's own settings. */
  part?: string;
  /** What clashed, for example `cSld/bg` for the background. */
  settings?: string[];
  /** Shape id (`p:cNvPr/@id`) for shape conflicts, when the shape has one. */
  shapeId?: number | null;
  /** Short text of the shape (or the slide's first text) on each side, `null` where deleted. */
  base?: string | null;
  mine?: string | null;
  theirs?: string | null;
  /** Which side's version the merged deck holds: the `prefer` side. */
  kept: "mine" | "theirs";
}
/** Report of {@link mergePptx}, and of `mergeRemote` on a PowerPoint deck. */
export interface NitroPptxMergeReport {
  /** `"theirs"` or `"mine"` when one side had no changes and is returned as is; else `"merged"`. */
  result: "merged" | "theirs" | "mine";
  prefer: "theirs" | "mine";
  applied: {
    /** Slides this side changed whose changes were carried over. */
    slidesChanged: number;
    /** Slides added, deleted or moved on this side. */
    slidesInserted: number;
    slidesDeleted: number;
    slidesMoved: number;
    /** Shapes changed, added or deleted on this side. */
    shapesChanged: number;
    shapesInserted: number;
    shapesDeleted: number;
    /** Shapes brought forward or sent back on this side. */
    shapesMoved: number;
    /** Layouts and masters changed, added or deleted on this side. */
    layoutsChanged: number;
    layoutsInserted: number;
    layoutsDeleted: number;
    mastersChanged: number;
    mastersInserted: number;
    /** Backgrounds, transitions, animations, slide size, sections and the like changed here. */
    settings: number;
    /** Speaker notes added or changed here. */
    notes: number;
    /** Slides whose comments changed here. */
    comments: number;
    /** Links and pictures added on this side, with their relationships. */
    relationships: number;
    media: number;
    /** Other parts (charts, ...) changed only on this side and taken whole. */
    parts: number;
  };
  conflictCount: number;
  /** Capped at 500; `conflictCount` is the full count. */
  conflicts: NitroPptxMergeConflict[];
  /**
   * Changes made on this side that the merge does not carry over yet, so the host can tell the
   * person: a `slide`, `layout`, `master` or `notes` (with `change`, `settings` and `reason`), a
   * `shape` (with `shapeId`, `change`, `text` and `reason`), `comments`, or another part
   * (`chart`, ...) named by `part`.
   */
  unmerged: {
    what: string;
    slide?: string;
    layout?: string;
    master?: string;
    notes?: true;
    settings?: string[];
    shapeId?: number | null;
    change?: string;
    text?: string;
    reason?: string;
    part?: string;
  }[];
  warnings: string[];
}
/**
 * Three-way merge of two edited copies of one .pptx. Slides are matched by slide id and shapes by
 * shape id, so edits to different shapes, or a move here and new text there, both survive; the
 * same setting changed on both sides is a conflict that the `prefer` side wins (default
 * `"theirs"`). Slides, shapes, layouts, masters, notes and comments added, changed, deleted or
 * moved on either side are carried, with their pictures and charts. Returns `theirs` with this side's changes
 * applied, plus a report. Rejects with a `NitroError` (`bad_argument`, `merge_failed`).
 */
export function mergePptx(
  base: ArrayBuffer | Uint8Array,
  mine: ArrayBuffer | Uint8Array,
  theirs: ArrayBuffer | Uint8Array,
  opts?: { prefer?: "theirs" | "mine"; glueUrl?: string | URL; wasmUrl?: string | URL },
): Promise<{ bytes: Uint8Array; report: NitroPptxMergeReport }>;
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

/** `getDocumentTheme()`: the file's Office theme colours (`#RRGGBB`) and Latin fonts. */
export interface NitroDocumentTheme {
  name: string | null;
  colors: Partial<Record<"dk1" | "lt1" | "dk2" | "lt2" | "accent1" | "accent2" | "accent3" | "accent4" | "accent5" | "accent6" | "hlink" | "folHlink", string>>;
  fonts: { heading: string | null; body: string | null };
}
/** `getContent()` options: page the docx blocks / pptx slides; `formatting` adds runs with their formatting (docx, pptx). */
export type NitroContentOptions = { offset?: number; limit?: number; formatting?: boolean };
/** A text run as `getContent({ formatting: true })` reports it. docx gives the run's own (direct) formatting;
 *  pptx gives it as painted, with inherited values resolved and `fontSize` in points. */
export type NitroTextRun = {
  text: string;
  bold?: boolean;
  italic?: boolean;
  underline?: boolean | string;
  strike?: boolean;
  fontSize?: number;
  color?: string;
  highlight?: string;
  fontFamily?: string;
  verticalAlign?: string;
};
/** docx block; `id` is the viewer id `getSelection()` positions and `setHighlights()` use. */
export type NitroDocxBlock =
  | {
      type: "paragraph"; id: string; /** The `blockIndex` applyEdit takes for this paragraph. */ index: number; text: string; style?: string; listLevel?: number;
      /** Stable id (Word's `w14:paraId`, 8 hex digits): the same paragraph keeps it across saves, reloads and other people's edits, and `applyEdit` takes it in place of `blockIndex` (#698). */
      paraId?: string;
      /** With `{ formatting: true }`. */ align?: string; /** With `{ formatting: true }`. */ runs?: NitroTextRun[];
    }
  | { type: "table"; id: string; /** The `blockIndex` applyEdit takes for this table. */ index: number; rows: string[][] }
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
/**
 * One Word edit since the document was opened (#698), naming its paragraph by stable `paraId`
 * (never by position). `after` is the paraId of the paragraph before it (`null` at the start).
 */
export type NitroDocxEdit =
  | { op: "insert"; paraId: string; after: string | null; text: string; inTable: boolean }
  | { op: "setText"; paraId: string; text: string; was: string; formatChanged: boolean }
  | { op: "format"; paraId: string }
  | { op: "move"; paraId: string; after: string | null }
  | { op: "delete"; paraId: string; text: string; after: string | null };
export type NitroDocxEditList = { schema: 1; format: "docx"; edits: NitroDocxEdit[] };
/** One tracked change, as `getRevisions()` lists it. */
export type NitroRevisionKind = "insert" | "delete" | "moveFrom" | "moveTo" | "formatChange" | "paragraphChange";
export type NitroRevision = {
  /** The `w:id` of the change; pass it to `acceptRevision` / `rejectRevision`. Stable across save and reopen. */
  id: string;
  kind: NitroRevisionKind;
  author: string;
  /** ISO 8601 `w:date`, or `null` when the file has none. */
  date: string | null;
  /** The affected text (at most 200 characters, then `…`); `¶` for a paragraph-mark change. */
  text: string;
  /** The author's markup colour (`#rrggbb`); one author keeps one colour. */
  color: string;
  /** True for an inserted or deleted paragraph mark (the break itself, not text). */
  paragraphMark: boolean;
  /** Viewer id of the block holding the change (the id `getContent()` and `getSelection()` use). */
  block: string;
};
export type NitroRevisions = {
  schema: 1;
  format: "docx";
  count: number;
  /** In document order. */
  revisions: NitroRevision[];
};
export type NitroPptxContent = {
  schema: 1;
  format: "pptx";
  title: string | null;
  slideCount: number;
  slides: {
    index: number;
    title: string | null;
    /**
     * Every top-level shape in z-order (back to front), including pictures, tables and lines; `id`
     * matches `getSelection().shapeId`. `frame` is the box in slide pixels; `text` is empty for a shape without text.
     */
    shapes: {
      id: string;
      name: string | null;
      type: string;
      frame: { x: number; y: number; width: number; height: number };
      title: boolean;
      text: string;
      /** With `{ formatting: true }`: the shape's own fill as `#RRGGBB`, `null` for no fill; absent when inherited. */
      fill?: string | null;
      /** With `{ formatting: true }`: the outline colour and width in px. */
      line?: { color: string; width: number | null };
      /** With `{ formatting: true }`: text by paragraph, as painted. */
      paragraphs?: { align?: string; runs: NitroTextRun[] }[];
    }[];
    notes: string | null;
  }[];
  truncated: boolean;
  nextOffset?: number;
};
export type NitroXlsxContent = {
  schema: 1;
  format: "xlsx";
  activeSheet: string | null;
  sheets: {
    name: string; index: number; hidden: boolean; usedRange: string | null;
    /** Its charts, bottom to top, with the `id` the chart edits take. Listed once the document can be edited. */
    charts?: NitroXlsxChart[];
    /** Its PivotTables, by the name the PivotTable edits take. Listed once the document can be edited. */
    pivotTables?: { name: string; range: string }[];
  }[];
};
/** A chart of a sheet, made here or in the file. `range` is `null` when it reads more than one block of plain cells. */
export type NitroXlsxChart = {
  id: number; sheet: number; kind: NitroChartType | null; title: string | null; range: string | null;
  legend?: "none" | "right" | "top" | "left" | "bottom"; labels?: "none" | "value" | "percent"; gridlines?: boolean;
  axes?: boolean; categoryTitle?: string | null; valueTitle?: string | null;
};
export type NitroContent = NitroDocxContent | NitroPptxContent | NitroXlsxContent;
export type NitroRangeOptions = { formulas?: boolean; formats?: boolean; styles?: boolean };
/** A cell style as `getRange({ styles: true })` reports it; the same shape `applyStyle` takes as its `patch`. */
export type NitroCellStyle = {
  font?: { bold?: boolean; italic?: boolean; underline?: string; strike?: boolean; size?: number; name?: string; color?: { rgb?: string; theme?: number; tint?: number } };
  fill?: { type?: string; pattern?: string; fgColor?: { rgb?: string; theme?: number; tint?: number }; [k: string]: unknown };
  border?: Record<string, unknown>;
  numFmt?: string;
  alignment?: Record<string, unknown>;
  protection?: Record<string, unknown>;
  [k: string]: unknown;
};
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
  /** With `{ styles: true }`: per cell, an index into `styleTable`. */
  styles?: number[][];
  /** With `{ styles: true }`: each distinct style in the range once; entry 0 is the workbook's default style. */
  styleTable?: NitroCellStyle[];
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
  /** Set when text is selected inside a table cell (`shapeId` is the table); `textRange` is null for cells. */
  cell?: { row: number; col: number; text: string };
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
export * from "./extension.js";
import type { NitroCommandDef, NitroContextItemDef, NitroPaneDef, NitroPaneRegistration, NitroRegistration, NitroCommandConfig, NitroCommandResult, NitroCommandState, NitroSelectionChangeEvent, NitroCommandExecutedEvent, NitroPaneEvent, NitroCommandEvent } from "./extension.js";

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
/** The `mode` attribute of the viewer elements. */
export type NitroViewMode = "full" | "embedded" | "view";
/** Chrome theme: a built-in name, `"auto"`, or `--nx-*` tokens (`"--nx-accent"`, `accent` or `fontSans`). See docs/theme.md. */
export type NitroTheme = import("../theme/index.js").NitroTheme;

/**
 * All built-in command ids registered in CHROME_COMMANDS (commands.rs) and the office editors.
 * Guard-tested against the Rust registry in chrome/commands.rs#guard_js_command_ids.
 * Pass any `string` to `execCommand` / `ribbon.hide` for forward-compat with ids added in later releases.
 */
export type NitroCommandId =
  | "home.paste" | "home.paste-values" | "home.paste-formulas" | "home.paste-formatting"
  | "home.paste-values-number" | "home.paste-values-source" | "home.paste-formulas-number"
  | "home.paste-no-borders" | "home.paste-column-widths" | "home.paste-link"
  | "home.paste-transpose" | "home.paste-special" | "home.cut" | "home.copy"
  | "home.format-painter" | "home.format-copy" | "home.format-paste" | "home.font-name" | "home.font-size" | "home.grow-font"
  | "home.shrink-font" | "home.bold" | "home.italic" | "home.underline"
  | "home.underline-double" | "home.strikethrough" | "home.borders" | "home.borders-more"
  | "home.fill-color" | "home.font-color" | "home.font-settings"
  | "home.align-top" | "home.align-middle" | "home.align-bottom" | "home.orientation"
  | "home.alignment-settings" | "home.wrap-text" | "home.align-left" | "home.align-center"
  | "home.align-right" | "home.indent-decrease" | "home.indent-increase"
  | "home.merge-center" | "home.merge-across" | "home.merge-cells" | "home.unmerge"
  | "home.number-format" | "home.number-settings" | "home.accounting" | "home.accounting-more"
  | "home.percent" | "home.comma" | "home.decimal-increase" | "home.decimal-decrease"
  | "home.cf-quick" | "home.cf-data-bar" | "home.cf-color-scale" | "home.cf-icon-set"
  | "home.cf-new-rule" | "home.cf-clear-selection" | "home.cf-clear-sheet" | "home.cf-manage"
  | "home.format-as-table" | "home.cell-styles"
  | "cells.insert-split" | "cells.delete-split" | "cells.insert" | "cells.delete"
  | "cells.insert-rows" | "cells.delete-rows" | "cells.insert-columns" | "cells.delete-columns"
  | "sheet.insert" | "sheet.delete"
  | "format.row-height" | "format.autofit-rows" | "format.column-width"
  | "format.autofit-columns" | "format.default-width" | "format.hide-rows"
  | "format.hide-columns" | "sheet.hide" | "format.unhide-rows" | "format.unhide-columns"
  | "sheet.unhide" | "sheet.rename" | "sheet.move-copy" | "sheet.tab-color"
  | "review.protect-sheet" | "format.lock-cell" | "format.cells"
  | "home.autosum" | "home.autosum-average" | "home.autosum-count" | "home.autosum-max"
  | "home.autosum-min" | "home.autosum-more" | "home.fill-down" | "home.fill-right"
  | "home.fill-up" | "home.fill-left" | "home.fill-series" | "home.clear-all"
  | "home.clear-formats" | "home.clear-contents" | "home.clear-comments" | "home.clear-hyperlinks"
  | "data.sort-asc" | "data.sort-desc" | "data.sort-custom" | "data.filter"
  | "data.filter-cell-value" | "data.filter-clear" | "data.filter-reapply" | "data.validation"
  | "data.text-to-columns" | "data.remove-duplicates" | "data.flash-fill" | "data.subtotal" | "data.goal-seek" | "data.data-table"
  | "data.group" | "data.ungroup" | "data.clear-outline" | "data.show-detail" | "data.hide-detail"
  | "home.find" | "home.replace" | "home.go-to" | "home.go-to-special"
  | "home.select-formulas" | "home.select-comments" | "home.select-conditional"
  | "home.select-constants" | "home.select-validation"
  | "file.save" | "file.open" | "file.new" | "file.print" | "file.export-pdf" | "edit.undo" | "edit.redo"
  | "home.format-general" | "home.format-currency" | "home.format-percent"
  | "home.format-scientific" | "home.format-date" | "home.format-time" | "home.format-number"
  | "home.format-long-date" | "home.format-fraction" | "home.format-text" | "format.cells-font"
  | "edit.insert-date" | "edit.insert-time" | "formulas.show-formulas"
  | "edit.select-column" | "edit.select-row" | "sheet.previous" | "sheet.next"
  /** Table Design (Excel): `table.name=<name>`, `table.resize=<range>`; the options toggle, or take `=on` / `=off`. */
  /**
   * PivotTables (Excel). `pivot.layout=compact|outline|tabular`, `pivot.subtotals=on|off`,
   * `pivot.grand-totals=both|rows|columns|off`, `pivot.style=PivotStyleLight16` (`pivot.style=none`); the options toggle.
   */
  | "insert.pivot-table" | "data.refresh-all" | "pivot.refresh" | "pivot.change-source" | "pivot.field-list"
  | "pivot.expand" | "pivot.collapse" | "pivot.group" | "pivot.ungroup" | "pivot.calculated-field" | "pivot.clear" | "pivot.remove" | "pivot.layout" | "pivot.subtotals" | "pivot.grand-totals"
  | "pivot.style" | "pivot.row-headers" | "pivot.column-headers" | "pivot.banded-rows" | "pivot.banded-columns"
  | "insert.sparkline-line" | "insert.sparkline-column" | "insert.sparkline-winloss"
  | "sparkline.kind" | "sparkline.high" | "sparkline.low" | "sparkline.negative" | "sparkline.first" | "sparkline.last"
  | "sparkline.markers" | "sparkline.axis" | "sparkline.same-scale" | "sparkline.color" | "sparkline.clear" | "sparkline.clear-group"
  | "table.name" | "table.resize" | "table.header-row" | "table.total-row" | "table.filter-button" | "table.banded-rows" | "table.banded-columns" | "table.first-column" | "table.last-column"
  | "insert.chart" | "chart.type" | "chart.legend" | "chart.labels" | "chart.gridlines" | "chart.titles" | "chart.range"
  | "insert.table" | "insert.link" | "review.new-comment" | "formulas.calculate-now"
  | "review.new-note" | "review.edit-note" | "review.delete-note" | "review.toggle-note" | "review.show-all-notes"
  | "home.shape-fill" | "home.shape-outline" | "home.shape-dash"
  | "home.duplicate" | "home.delete" | "home.group" | "home.ungroup"
  | "home.bring-forward" | "home.send-backward" | "home.bring-to-front" | "home.send-to-back"
  | "home.subscript" | "home.superscript" | "home.highlight"
  | "home.double-underline" | "home.double-strike" | "home.caps" | "home.small-caps"
  | "home.hidden" | "home.expand-spacing" | "home.condense-spacing"
  | "home.scale-up" | "home.scale-down"
  | "home.bullets" | "home.numbering" | "home.outdent" | "home.indent" | "home.align-justify"
  | "home.line-spacing" | "home.space-before" | "home.space-after"
  | "home.highlight" | "home.char-spacing" | "home.change-case" | "home.clear-format"
  | "home.hanging-indent" | "home.first-line" | "home.indent-right" | "home.outdent-right"
  | "home.shading" | "home.border-bottom" | "home.border-top" | "home.border-left"
  | "home.border-right" | "home.border-double" | "home.border-dash" | "home.border-dot"
  | "home.style-normal" | "home.style-title" | "home.style-heading-1"
  | "home.style-heading-2" | "home.style-heading-3"
  | "insert.slide" | "insert.duplicate-slide" | "home.layout" | "home.delete-slide"
  | "insert.move-slide-up" | "insert.move-slide-down"
  | "table.insert-row" | "table.delete-row" | "table.insert-column" | "table.delete-column"
  | "table.cell-text" | "table.delete"
  | "insert.picture" | "insert.shape" | "insert.text-box" | "insert.page-break"
  | "home.landscape" | "home.narrow-margins" | "home.moderate-margins" | "home.wide-margins"
  | "home.page-a4" | "home.page-legal" | "home.page-break-before";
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
/** Host-configurable open limits. Defaults: maxInputBytes 50 MiB, maxParts 10000, maxPartBytes 200 MiB,
 * maxTotalBytes 300 MiB, maxCompressionRatio 1000, maxCfBlocks 50000, maxShapesPerTree 50000,
 * maxImagePixels 67108864, maxCalcWork 20000000 (dependency edges, not evaluation reads). */
export interface NitroLimits {
  maxInputBytes?: number;
  maxParts?: number;
  maxPartBytes?: number;
  maxTotalBytes?: number;
  maxCompressionRatio?: number;
  maxCfBlocks?: number;
  maxShapesPerTree?: number;
  maxImagePixels?: number;
  maxCalcWork?: number;
}
/** A structural limit that made the viewer load or calculate less than the file asks for. Appears in the
 * shell diagnostics `warnings` (code `limit_truncated`) and as a visible notice in the toolbar. `part` is the
 * package part (or `"recalculation"`, or `"picture"`), `limit` the configured value, `actual` what the file needs.
 * After a stopped recalculation the stored values stay on screen; nothing is overwritten. */
export interface NitroLimitWarning {
  code: "limit_truncated";
  message: string;
  part: string;
  limit: number;
  actual: number;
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
  /** The print pages exist (`whenPrintReady()`, `print()`). */
  "nitro-print-ready": CustomEvent<NitroPrintReady>;
  "nitro-error": CustomEvent<NitroErrorDetail>;
}
/** One repair made while opening a damaged file (Office's "We found a problem with some content" recovery).
 * `part` is the package part (or `"package"`); `what` is `"dropped"` (content removed), `"defaulted"` (an
 * invalid value replaced by its default) or `"truncated"` (only the readable beginning of a part was kept);
 * `detail` says what was wrong. Also appears in the shell diagnostics `warnings` (code `repaired`) and `repairs`. */
export interface NitroRepairNote {
  part: string;
  what: "dropped" | "defaulted" | "truncated";
  detail: string;
}
/** Detail of `nitro-repaired`. */
export interface NitroRepairedDetail {
  notes: NitroRepairNote[];
}
/** Fired once after open when the file had to be repaired, with every note found by then. A part that is only
 * read later (a sheet scrolled into view) can add notes: the event then fires again with just the new ones.
 * Unlike the load events above it marks the document dirty (`nitro-change`) when saving would write different
 * bytes, as in Office, where a repaired file prompts to save. The viewer also shows a dismissible notice. */
export interface NitroRepairEventMap {
  "nitro-repaired": CustomEvent<NitroRepairedDetail>;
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
  /** The storage version (ETag) these bytes came from, sent back by `saveVersion` (#698).
   *  `loadUrl` reads the response's `ETag` header when this is not given. */
  versionTag?: string | null;
}
/** One entry in the `el.commands` snapshot. */
export interface NitroCommandEntry {
  id: NitroCommandId | string;
  label: string;
  shortcut: string | null;
  enabled: boolean;
}

/** Descriptor for a host-added ribbon command. */
export interface NitroRibbonAddEntry {
  /** Unique command id for this host button; fires as `nitro-command` detail.id. */
  id: string;
  /** Button label (text only; no HTML). */
  label: string;
  /** SVG path data for the button icon (the `d` attribute only; no HTML injection). */
  icon?: string;
  /** Tab name to place the button in (not yet routed; reserved for future use). */
  tab?: string;
  /** Group label (not yet routed; reserved for future use). */
  group?: string;
  /** When true the button is disabled in read-only mode. Default: true. */
  editing?: boolean;
}

/** Ribbon configuration set on `el.ribbon`. */
export interface NitroRibbonConfig {
  /** Command ids to hide from the ribbon, menus, and shortcut dispatch. */
  hide?: NitroCommandId[];
  /** Host-added buttons appended at the end of the ribbon / embedded toolbar. */
  add?: NitroRibbonAddEntry[];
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
/** What the host's storage call answered: a fetch `Response`, or a plain object. */
export type NitroStorageAnswer =
  | Response
  | { ok?: boolean; status?: number; versionTag?: string | null; conflict?: boolean; locked?: boolean }
  | void;
/** `nitro-conflict` detail: the save found a newer copy in storage. Fetch it, then `mergeRemote`. */
export interface NitroConflictDetail {
  /** The tag this copy was opened or last saved with. */
  versionTag: string | null;
  name: string;
  status: number;
  /** The bytes that were refused, with every unsaved edit. */
  mine: Uint8Array;
}
export type NitroConflictEvent = CustomEvent<NitroConflictDetail>;
/** `nitro-locked` detail: storage does not take a save now because the file is open somewhere else (423), for
 *  example in a colleague's Word, Excel or PowerPoint. The edits stay unsaved; save again later. */
export interface NitroLockedDetail extends NitroConflictDetail {
  /** Seconds storage asked to wait (`Retry-After`), or null when it did not say. */
  retryAfter: number | null;
}
export type NitroLockedEvent = CustomEvent<NitroLockedDetail>;
/** `nitro-merge` detail: the Excel or Word merge report. */
export type NitroMergeEvent = CustomEvent<NitroMergeReport | NitroDocxMergeReport | NitroPptxMergeReport>;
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
/** The rule a `nitro-validation` event is about (xlsx data validation, as read from the file). */
export interface NitroValidationRule {
  /** `list`, `whole`, `decimal`, `date`, `time`, `textLength` (or another OOXML type, which is never enforced). */
  type: string;
  /** `between` when the file omits it. */
  operator: string;
  formula1: string | null;
  formula2: string | null;
  allowBlank: boolean;
  errorStyle: "stop" | "warning" | "information";
}
/** Detail of `nitro-validation` (Excel editor). `cell` is the A1 address on the active sheet and `value` the text that was entered.
 * `blocked`: a Stop rule refused the entry and the alert was shown. `warned`: a Warning or Information rule raised its alert.
 * `accepted`: the person confirmed a Warning or Information alert and the value was kept. */
export interface NitroValidationDetail {
  cell: string;
  value: string;
  rule: NitroValidationRule | null;
  action: "blocked" | "warned" | "accepted";
}
/** Fires on the xlsx element, bubbling and composed, when an entry breaks a data-validation rule. */
export type NitroValidationEvent = CustomEvent<NitroValidationDetail>;
/** Emits nitro-hyperlink with NitroHyperlinkDetail. Stable data-testid selectors are
 * documented in the package README Host API section; renames/removals are breaking. */
export class ShellViewerElement extends ViewerElement {
  /** Save using the opened filename and OOXML MIME type. Pending-input semantics match save(). */
  saveAs(): Promise<NitroSaveResult>;
  /** Storage version (ETag) of the copy on screen: from the open, or from the last `saveVersion`/`mergeRemote` (#698). */
  readonly versionTag: string | null;
  /** Which side wins a cell both sides changed when `mergeRemote` runs (`conflict-prefer` attribute).
   *  Default `"theirs"`: the copy in storage wins. */
  conflictPrefer: "theirs" | "mine";
  /**
   * Save through the host's own storage call (docs/co-editing.md). `put` writes `bytes` with
   * `versionTag` as a precondition (`If-Match`) and answers with the fetch `Response` or
   * `{ ok?, status?, versionTag?, conflict?, locked? }`; a client that throws with a `statusCode` is read the same
   * way. Success keeps the new tag (from `versionTag` or the `ETag` header), clears `dirty` and fires `nitro-save`.
   * A 409/412 or `conflict: true` fires `nitro-conflict` and rejects with code `save_conflict`. A 423 or
   * `locked: true` (a colleague has the file open in Office) fires `nitro-locked` and rejects with `save_locked`.
   * Both leave the edits unsaved; any other failure rejects with `save_failed`. Sign-in, retries and locks stay
   * with the host.
   */
  saveVersion(
    put: (bytes: Uint8Array, info: { versionTag: string | null; name: string }) => Promise<NitroStorageAnswer> | NitroStorageAnswer,
  ): Promise<{ bytes: Uint8Array; versionTag: string | null }>;
  /**
   * Merge the newer copy from storage into the open workbook, Word document or deck, show the
   * result where the reader was, and leave the merged edits unsaved for the next `saveVersion`.
   * `versionTag` is the newer copy's tag. Fires `nitro-merge` with the report:
   * {@link NitroMergeReport} for Excel, {@link NitroDocxMergeReport} for Word,
   * {@link NitroPptxMergeReport} for PowerPoint.
   */
  mergeRemote(
    theirs: ArrayBuffer | Uint8Array,
    opts?: { versionTag?: string | null; prefer?: "theirs" | "mine" },
  ): Promise<NitroMergeReport | NitroDocxMergeReport | NitroPptxMergeReport>;
  /** Sets `data-theme` and the `--nx-*` variables on the element. A string attribute may also hold JSON tokens. */
  theme: NitroTheme | null;
  /**
   * What surrounds the document (`mode` attribute; toggles live). `"full"`: the Office frame (title bar, File menu, tabbed
   * ribbon, panes, status bar), drawn inside the element's box. `"embedded"`: one compact toolbar. `"view"`: a read-first
   * bar. With no attribute the element keeps its plain toolbar and this reads `"full"`. The attribute `toolbar="plain"`
   * keeps the plain toolbar in `mode="full"` too, for a host that draws its own.
   */
  mode: NitroViewMode;
  /** Excel sheets (`gridlines="hide" | "show"` attribute): paint no gridlines, or force them on. View-only, never saved; the ribbon's Gridlines checkbox supersedes it. */
  gridlines?: "show" | "hide";
  /** Excel sheets (`headings="hide" | "show"` attribute): hide or force the row/column headings. View-only, never saved; the ribbon's Headings checkbox supersedes it. */
  headings?: "show" | "hide";
  /** Excel sheets (`scrollbars="hide" | "show"` attribute): the grid's scrollbars. Editable sheets show them by default, read-only ones do not. Toggles live. */
  scrollbars?: "show" | "hide";
  /** Word editor spelling: use this checker instead of the built-in dictionary. `spellcheck="false"` (attribute or `spellcheck = false`) disables squiggles and never loads the dictionary. */
  spellchecker?: NitroSpellchecker | null;
  /** Override the location of the lazily fetched en-US word list. Your own is a text file with one word per line. */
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
   * Call after load completes. Never marks the document dirty. `nitro-selectionchange` signals a change (coarse detail); this is the full snapshot.
   */
  getSelection(): Promise<NitroSelection | null>;
  /**
   * The document as data (#630, `schema: 1`): docx title, outline and typed blocks (paragraphs with
   * style and list level, tables as rows of cell text, images with alt text); pptx slides with title,
   * shape text in reading order and notes; xlsx sheet list with used ranges. Reflects unsaved edits.
   * Read-only: no selection, focus, scroll or dirty-state change. Rejects with a `NitroError`:
   * `no_document` before a document is loaded, `bad_argument` for a negative or fractional
   * `offset` / `limit`, `open_failed` when the document cannot be read.
   */
  getContent(opts?: NitroContentOptions): Promise<NitroContent>;
  /**
   * The file's own Office theme: `#RRGGBB` colour slots (dk1, lt1, dk2, lt2, accent1..6, hlink,
   * folHlink) and the heading/body fonts, or `null` when the file has no theme. Pass it to
   * `themeFromDocument()` from `nitro-xml/theme` for chrome that matches the document. Read-only.
   */
  getDocumentTheme(): Promise<NitroDocumentTheme | null>;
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
  /** The names the font pickers list (Word and Excel's Font box, PowerPoint's All Fonts, Excel's Format Cells);
   * overrides setDefaultFontNames() from "nitro-xml/theme". Unset: the default list plus every family in `fonts`. Read as a list opens. */
  fontNames: FontNames | null;
  /** Safety limits for opening untrusted files; unset keys keep the documented defaults
   * (docs/security/hostile-files.md). Set before loadBuffer / loadFile / loadUrl. An unknown key rejects the load
   * with code `invalid_limits`. Example: `{ maxParts: 5000, maxCfBlocks: 10000 }`. */
  limits: NitroLimits | null;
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
  /**
   * Ribbon configuration (#590). Set before or after `loadBuffer`/`loadFile`/`loadUrl`.
   * `hide` removes commands from the ribbon, menus, and shortcut dispatch.
   * `add` injects host buttons at the end of the ribbon / embedded toolbar; they fire
   * `nitro-command` and do not reach the built-in command registry.
   */
  ribbon: NitroRibbonConfig | null;
  /**
   * Run a registered command by id (#590). Returns `false` and logs valid ids when `id`
   * is unknown. Fires a cancelable `nitro-command` event before dispatch; `preventDefault()`
   * stops execution. Available after the first `loadBuffer`/`loadFile`/`loadUrl`.
   */
  execCommand(id: NitroCommandId | string): boolean;
  /**
   * Snapshot of all known commands with their current enabled state (#590).
   * Includes built-in commands and any `ribbon.add` host commands.
   * Available after the first `loadBuffer`/`loadFile`/`loadUrl`.
   */
  readonly commands: NitroCommandEntry[];
  readonly extensionApiVersion: 1;
  /** Add a ribbon button or dropdown (extension API v1, docs/extension-api.md). Rejects with a `NitroError` when invalid. */
  registerCommand(def: NitroCommandDef): Promise<NitroRegistration>;
  /** Add a right-click row, shown when `when(ctx)` holds. docx has no menu of its own: the browser's stays unless a row applies. */
  registerContextItem(def: NitroContextItemDef): Promise<NitroRegistration>;
  /** Register a side pane (same chrome as Comments). Only one extension pane is open at a time. */
  registerPane(def: NitroPaneDef): Promise<NitroPaneRegistration>;
  openPane(id: string): Promise<void>;
  closePane(id?: string): Promise<void>;
  /** Hide or disable built-in commands by id; replaces the previous sets. */
  configureCommands(config: NitroCommandConfig): Promise<void>;
  /** Run a built-in or registered command; fires `nitro-command` (cancelable) and `nitro-commandexecuted`. */
  executeCommand(id: NitroCommandId | (string & {}), args?: unknown): Promise<NitroCommandResult>;
  /** Enabled, pressed and value of a command, from the live ribbon. */
  queryCommandState(id: NitroCommandId | (string & {})): Promise<NitroCommandState>;
  /**
   * Open the browser's print dialog on a print-accurate layout (also File > Print, Ctrl+P and `file.print`):
   * docx one page per laid-out page at each section's size, pptx one page per visible slide at the deck size,
   * xlsx the active sheet's print area (or used range) paginated down then over. No ribbon, rulers, caret, comment
   * rail, notes or overlays. Resolves when the dialog closes. Rejects with a `NitroError`: `no_document`,
   * `print_timeout`, `print_empty`, `print_too_large`, `print_area_unsupported`, `print_setup_invalid`, `print_layout`.
   */
  print(): Promise<void>;
  /** Same as `print()` with a hint to choose "Save as PDF" (File > Export > Save as PDF…, `file.export-pdf`). */
  exportPdf(): Promise<void>;
  /**
   * Lay the document out for print and resolve once the print pages exist (`nitro-print-ready` also fires). The
   * layout stays in place, so a headless browser's `page.pdf()` prints it; `@nitro-xml/node/convert` does exactly this.
   */
  whenPrintReady(): Promise<NitroPrintReady>;
}
/** Result of `whenPrintReady()`: printed page count and notes about anything the file asked for that is not printed. */
export interface NitroPrintReady {
  pages: number;
  notes: string[];
}
export class NitroXmlElement extends ShellViewerElement {}

export function defineNitroXlsx(): void;
export class NitroXlsxElement extends ShellViewerElement {
  /**
   * The author a new note (Review > New Note, Shift+F2) is written as: the note starts with this name and a colon,
   * as in Excel. Comments and replies are written as this author too. Unset or empty, it is "Author". Read when the
   * note or comment is created; a plain property.
   */
  reviewAuthor?: string;
  /**
   * Every threaded comment of the workbook, in sheet order, then row by row, including unsaved edits. Works read-only,
   * without loading any sheet. Notes (Excel's older, unthreaded kind) are not among them. Rejects with `no_document`,
   * `open_failed`.
   */
  getComments(): Promise<NitroCellComments>;
  /**
   * Add a comment as `reviewAuthor` on `cell` (A1 style) of `sheet` (index); by default the active cell of the active
   * sheet. One undo step. Rejects with a `NitroError`: `comment_exists`, `comment_note_here` (the cell has a note),
   * `bad_argument`, `read_only`. Emits `nitro-comment-change` (`add`).
   */
  addComment(opts: { text: string; sheet?: number; cell?: string }): Promise<NitroCellComment | null>;
  /** Reply to the comment `id` as `reviewAuthor`; reopens a resolved one. Emits `reply`. */
  replyComment(id: string, text: string): Promise<NitroCellCommentReply | null>;
  /** Replace the text of a comment or reply (its @mentions go). Emits `edit`. */
  editComment(id: string, text: string): Promise<NitroCellComment | NitroCellCommentReply | null>;
  /** Resolve the comment `id`, or reopen it with `done: false`. Emits `resolve` or `reopen`. */
  resolveComment(id: string, done?: boolean): Promise<NitroCellComment | null>;
  /** Delete a comment with its replies, or one reply. Emits `delete`. */
  deleteComment(id: string): Promise<void>;
  /**
   * Every PivotTable of the workbook, in sheet order, as it stands now. Works read-only. `nitro-pivot-change` says when
   * to ask again. Rejects with `no_document`, `open_failed`.
   */
  getPivots(): Promise<NitroPivots>;
  /** Every slicer of the workbook with its buttons, in sheet order. Works read-only. Rejects with `no_document`, `open_failed`. */
  getSlicers(): Promise<NitroSlicers>;
  /** Sheet list with used ranges; `offset` / `limit` do not apply to workbooks. */
  getContent(): Promise<NitroXlsxContent>;
  /**
   * Values, and optionally formulas and number formats, of any range, e.g. `"Sheet1!A1:F200"` or
   * `"'My Sheet'!B2"`; a bare range reads the active sheet. Reflects unsaved edits. Reads at most
   * 50,000 cells per call: `truncated` and `nextRange` chunk larger reads, and only the requested
   * window is loaded, not the whole sheet. Read-only: no selection, scroll or dirty-state change.
   * Rejects with a `NitroError`: `bad_range` (empty address, unknown sheet, malformed range),
   * `no_document`.
   */
  getRange(address: string, opts?: NitroRangeOptions): Promise<NitroRange>;
  /**
   * Defined names the Name Box and Go To list (#1060): visible names, workbook- and sheet-scoped, that refer to a
   * range. Hidden names and built-ins (`_xlnm.*`, filter databases) are left out, as in Excel. Resolves after the
   * document is loaded; rejects with `no_document` before.
   */
  getNames(): Promise<NitroDefinedName[]>;
  /**
   * Go to a defined name, A1 reference, range (`B2:D9`) or `Sheet!ref` / `'My Sheet'!B3`: switch sheet, select it
   * (first cell active) and scroll it into view. Fires `nitro-goto`. Rejects with a `NitroError`, leaving the
   * selection where it was: `reference_invalid` (unknown name, sheet or malformed reference), `bad_argument`
   * (not a non-empty string), `no_document`.
   */
  goTo(target: string): Promise<NitroGoTo>;
  /**
   * The references Go To lists above the defined names (#1060): the last four places gone to (the Go To dialog, the Name
   * Box or {@link goTo}), most recent first, no duplicates, absolute with their sheet (`Sheet2!$A$1:$B$4`). Kept for the
   * session only; Excel does not save the list in the file. Rejects with `no_document` before a document is loaded.
   */
  recentGoTo(): Promise<string[]>;
  /**
   * Excel's Go To Special (#1126, #1060): select the cells of one kind on the active sheet as a multi-range selection, adjacent
   * cells joined into rectangles, the first match (row-major) active. A selection of more than one cell is searched
   * within itself; one cell means the sheet's used range (the whole sheet for `notes`, `conditionalFormats` and
   * `dataValidation`; `precedents` and `dependents` start from the selection itself, `currentArray` from the active cell).
   * Excel's Objects is not offered: the selection holds cells, not drawings. Resolves to the selected ranges as A1 strings. Rejects with a
   * `NitroError` and leaves the selection alone: `no_cells` ("No cells were found."), `too_many_areas` (more than 1000
   * rectangles; nothing is truncated), `bad_argument` (unknown type, unknown field, `values` on a type that takes none,
   * a flag that is not a boolean, or every value type off, `which` or `levels` on a type without it or with another
   * spelling), `no_document`.
   */
  goToSpecial(spec: NitroGoToSpecial): Promise<string[]>;
}
/** The argument of {@link NitroXlsxElement.goToSpecial}. `values` (all `true` when left out) narrows constants and formulas by value type; a formula's type is that of its result. */
export type NitroGoToSpecial =
  | { type: "constants" | "formulas"; values?: { numbers?: boolean; text?: boolean; logicals?: boolean; errors?: boolean } }
  | { type: "blanks" | "currentRegion" | "lastCell" | "visibleCells" | "notes" | "rowDifferences" | "columnDifferences" | "currentArray" }
  /** `which` (`"all"` when left out): every cell with one, or those whose rules are the active cell's (`no_cells` if it has none). */
  | { type: "conditionalFormats" | "dataValidation"; which?: "all" | "same" }
  /** `levels` (`"direct"` when left out): the cells one step away, or the whole chain, on the active sheet. */
  | { type: "precedents" | "dependents"; levels?: "direct" | "all" };
/** One entry of {@link NitroXlsxElement.getNames}. `scope` is `"Workbook"` or the name of the sheet the name belongs to. */
export interface NitroDefinedName {
  name: string;
  /** What the name refers to, as the file stores it, e.g. `Model!$B$2:$B$13`. */
  ref: string;
  scope: string;
}
/** Where a {@link NitroXlsxElement.goTo} landed, also the detail of `nitro-goto`. */
export interface NitroGoTo {
  /** What was asked for: the name or reference as given. */
  target: string;
  /** The selected range as A1 (`B2:B13`, whole columns as `B1:B1048576`). */
  ref: string;
  /** Zero-based sheet index and its name. */
  sheet: number;
  sheetName: string;
  /** What asked: the host API, the Name Box typed entry, the Name Box list, or the Go To dialog. */
  source: "api" | "name-box" | "list" | "go-to";
}
/** Fires on the xlsx element, bubbling and composed, after the selection moved to a name or reference (host `goTo`, the Name Box, Go To). */
export type NitroGoToEvent = CustomEvent<NitroGoTo>;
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
  getContent(opts?: NitroContentOptions): Promise<NitroPptxContent>;
  /** End the show started by `startSlideShow()` or F5; resolves when the editor is back. No-op when none is running. */
  endSlideShow(): Promise<void>;
  /**
   * Your own icons for Insert > Icons (#1434), listed before the built-in ones: `[group, [[name, searchWords, svg]]]`
   * with `svg` a whole SVG document. Each goes on the slide as an SVG picture with a PNG copy, as PowerPoint saves
   * one. From code, `applyEdit({command: "insert.picture", data, fallback?, width?, height?})` takes an SVG too.
   */
  iconSet?: Array<[string, Array<[string, string, string]>]>;
  /** Comments are written as this author (name; initials come from it). Default `"Author"`. */
  reviewAuthor?: string;
  /**
   * Every slide's comment threads in slide order (#1432), from the open deck including unsaved edits. Reads
   * PowerPoint's modern comments and the legacy ones (saved back as modern). Works read-only.
   * Rejects with a `NitroError` (`no_document`).
   */
  getComments(): Promise<NitroSlideComments>;
  /**
   * Add a comment as `reviewAuthor` on `slide` (default: the current slide), at `x`/`y` (EMU from the slide's top
   * left) or, without them, pinned to the selected shape's top right or to the whole slide. One undo step. Resolves
   * with the new thread. Rejects with a `NitroError`: `read_only`, `no_document`, `bad_argument` (empty text),
   * `edit_failed`. Emits `nitro-comment-change` (`add`).
   */
  addComment(opts: { text: string; slide?: number; x?: number; y?: number }): Promise<NitroSlideComment | null>;
  /** Reply to the thread `id` as `reviewAuthor`; one undo step. Emits `reply`. */
  replyComment(id: string, text: string): Promise<NitroSlideCommentReply | null>;
  /** Replace the text of a comment or reply (its @mentions go). Emits `edit`. */
  editComment(id: string, text: string): Promise<NitroSlideComment | NitroSlideCommentReply | null>;
  /** Resolve (default) or reopen the thread `id`. Emits `resolve` or `reopen`. */
  resolveComment(id: string, done?: boolean): Promise<NitroSlideComment | null>;
  /** Delete a reply, or a thread with its replies. Emits `delete`. */
  deleteComment(id: string): Promise<void>;
}
/** A reply in an Excel comment. `created` is ISO 8601 (may be empty). */
export type NitroCellCommentReply = { id: string; author: string; created: string; text: string };
/** An Excel comment: `sheet`, `row` and `col` are zero-based, `cell` is the same place as `B7`. */
export type NitroCellComment = NitroCellCommentReply & {
  sheet: number;
  sheetName: string;
  row: number;
  col: number;
  cell: string;
  resolved: boolean;
  replies: NitroCellCommentReply[];
};
/** `<nitro-xlsx>.getComments()` result. */
export type NitroCellComments = { schema: 1; comments: NitroCellComment[] };
/** A PivotTable. Fields are named as in its data. */
export type NitroPivot = {
  /** Index and name of its sheet. */
  sheet: number;
  sheetName: string;
  name: string;
  /** The cells it takes, its report filters included. */
  range: string;
  style: string | null;
  fields: string[];
  /** Why Nitro shows it as saved and can't change it; the keys below are then missing. */
  readOnlyBecause?: string;
  /** `Sheet!A1:D20`, or the name of a table or a range. */
  source?: string;
  rows?: string[];
  columns?: string[];
  filters?: string[];
  values?: { field: string; function: string; name: string; numberFormat: string }[];
  /** The fields with items filtered out, by the report or by a slicer. */
  filtered?: string[];
};
/** `getPivots()` result. */
export type NitroPivots = { schema: 1; pivots: NitroPivot[] };
/** `nitro-pivot-change`: PivotTables were made, changed, filtered, refreshed or removed, undo and redo included. `sheets` are the indexes of their sheets. */
export type NitroPivotChangeEvent = CustomEvent<{ sheets: number[] }>;
/** A slicer. It filters `field` of the table `table` (on sheet `tableSheet`) or of the PivotTables `pivots`. */
export type NitroSlicer = {
  name: string;
  /** Index of the sheet it stands on. */
  sheet: number;
  caption: string;
  showCaption: boolean;
  columns: number;
  style: string;
  descending: boolean;
  crossFilter: "showItemsWithDataAtTop" | "showItemsWithNoData" | "none";
  field: string;
  table?: string;
  tableSheet?: number;
  pivots?: { sheet: number; name: string }[];
  hideNoData?: boolean;
  /** Whether it filters anything out. */
  filtered: boolean;
  /** The buttons in the order shown; `hasData` is false when other filters leave none of its rows. */
  items: { text: string; selected: boolean; hasData: boolean }[];
};
/** `getSlicers()` result. */
export type NitroSlicers = { schema: 1; slicers: NitroSlicer[] };
/** A reply in a PowerPoint comment thread. `created` is ISO 8601 (may be empty in old files). */
export type NitroSlideCommentReply = { id: string; author: string; initials: string; created: string; text: string };
/** A PowerPoint comment thread: `slide` is zero-based; `pos` is its marker in EMU from the slide's top left, `null` for the whole slide. */
export type NitroSlideComment = NitroSlideCommentReply & {
  slide: number;
  resolved: boolean;
  pos: [number, number] | null;
  replies: NitroSlideCommentReply[];
};
/** `<nitro-pptx>.getComments()` result. */
export type NitroSlideComments = { schema: 1; comments: NitroSlideComment[] };
/** A position in a paragraph: its model id (`getComments()` returns ids) or top-level block index, and a character (code point) offset. */
export type NitroCommentPosition = { paragraph: string | number; offset: number };
/** The text a comment is attached to; may span paragraphs. */
export type NitroCommentRange = { start: NitroCommentPosition; end: NitroCommentPosition };
/** A reply in a comment thread. */
export type NitroCommentReply = {
  id: string;
  author: string;
  initials?: string;
  /** ISO 8601 UTC, as Word writes `w:date`. */
  date?: string;
  text: string;
  resolved: boolean;
  /** Author colour (`#RRGGBB`), the same one tracked changes use. */
  color: string;
};
/** A top-level comment with its replies, in document order. */
export type NitroComment = NitroCommentReply & {
  /** Where the comment sits; `null` when the commented text was deleted. */
  anchor: { start: { paragraph: string; offset: number }; end: { paragraph: string; offset: number } } | null;
  /** The commented text, clipped to 160 characters. */
  excerpt: string;
  replies: NitroCommentReply[];
};
/** `getComments()` result. */
export type NitroComments = { schema: 1; comments: NitroComment[] };
/** `addComment()` options: an explicit `range`, or `selection: true` for the editor's current selection (the word at the caret when collapsed). */
export type NitroAddCommentOptions =
  | { text: string; range: NitroCommentRange; selection?: never }
  | { text: string; selection: true; range?: never };
/** Detail of `nitro-comment-change`. */
export type NitroCommentChangeDetail = {
  action: "add" | "reply" | "edit" | "resolve" | "reopen" | "delete";
  id: string;
  /** For `reply`: the comment replied to. */
  parentId?: string;
};
export type NitroCommentChangeEvent = CustomEvent<NitroCommentChangeDetail>;
export function defineNitroDocx(): void;
export class NitroDocxElement extends ShellViewerElement {
  getContent(opts?: NitroContentOptions): Promise<NitroDocxContent>;
  /**
   * What changed since the document was opened or reloaded, by stable paragraph id (#698): inserts,
   * text and formatting changes, moves and deletes, in document order (deletes last). Includes
   * unsaved edits; read-only. Rejects with a `NitroError` (`no_document`).
   */
  getEditList(): Promise<NitroDocxEditList>;
  /**
   * Comment threads (with replies) in document order, from the open document including unsaved edits.
   * Read-only; works in `readonly` mode. Rejects with a `NitroError` (`no_document`).
   */
  getComments(): Promise<NitroComments>;
  /**
   * Add a comment as `reviewAuthor`; one undo step. Resolves with the new comment. Rejects with a `NitroError`:
   * `read_only`, `no_document`, `bad_argument` (empty text), `comment_bad_range` (unknown paragraph, offset past
   * the text, nothing selected). Emits `nitro-comment-change` (`add`).
   */
  addComment(opts: NitroAddCommentOptions): Promise<NitroComment>;
  /** Reply to the thread holding `id` as `reviewAuthor`. Rejects with `comment_not_found`, `bad_argument`, `read_only`. Emits `reply`. */
  replyComment(id: string, text: string): Promise<NitroCommentReply>;
  /** Resolve (default) or reopen the thread holding `id`. Rejects with `comment_not_found`, `read_only`. Emits `resolve` or `reopen`. */
  resolveComment(id: string, done?: boolean): Promise<NitroComment>;
  /** Delete a comment, its replies and their anchors. Rejects with `comment_not_found`, `read_only`. Emits `delete`. */
  deleteComment(id: string): Promise<void>;
  /**
   * The document's tracked changes (`w:ins`, `w:del`, formatting and paragraph-mark changes) as
   * `schema: 1` JSON, in document order, each with id, kind, author, date, text excerpt and colour.
   * Works read-only and never marks the document dirty. Rejects with a `NitroError`: `no_document`.
   */
  getRevisions(): Promise<NitroRevisions>;
  /**
   * Accept the change `id` from `getRevisions()` (insertions keep their text, deletions go): one undo step.
   * Rejects with a `NitroError`: `no_document`, `bad_argument` (id is not a string), `read_only`,
   * `revision_not_found`, `revision_unresolvable` (a paragraph-mark change the file cannot hold, e.g. at
   * a table boundary; nothing is changed).
   */
  acceptRevision(id: string): Promise<void>;
  /** Reject the change `id` (insertions go, deletions come back as normal text): one undo step. Same rejections as `acceptRevision`. */
  rejectRevision(id: string): Promise<void>;
  /** Accept every change: one undo step. Rejects `no_revisions` when there is nothing to resolve, plus the `acceptRevision` codes. */
  acceptAll(): Promise<void>;
  /** Reject every change: one undo step. Same rejections as `acceptAll`. */
  rejectAll(): Promise<void>;
  /** Track Changes: while on, typing and deleting write `w:ins` / `w:del` for `reviewAuthor`. Emits `nitro-track-changes`. */
  trackChanges: boolean;
  /** Author name written on tracked changes. Defaults to "Author". */
  reviewAuthor: string;
}

/** Same values as `initCore({ fontSource })`. */
export type NitroFontSource = string | false | "page" | ((families: string[]) => string | null);
/** Sets `fontSource` (or the default from `setDefaultFontSource`) on a core handle. */
export function applyFontSourceToHandle(handle: { setFontSource(value: NitroFontSource | undefined): void }, fontSource?: NitroFontSource): void;
export function setDefaultFontSource(fontSource: NitroFontSource | undefined): void;
export function getDefaultFontSource(): NitroFontSource | undefined;

/** The element behind a framework wrapper's `element`: one of the three, by the file's extension. */
export type NitroViewerElement = NitroXlsxElement | NitroDocxElement | NitroPptxElement;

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
    "nitro-conflict": NitroConflictEvent;
    "nitro-locked": NitroLockedEvent;
    "nitro-merge": NitroMergeEvent;
    "nitro-copy": NitroCopyEvent;
    "nitro-find": NitroFindEvent;
    "nitro-validation": NitroValidationEvent;
    "nitro-goto": NitroGoToEvent;
    "nitro-slideshow": NitroSlideShowEvent;
    "nitro-comment-change": NitroCommentChangeEvent;
    "nitro-pivot-change": NitroPivotChangeEvent;
    "nitro-repaired": NitroRepairEventMap["nitro-repaired"];
    "nitro-edit": CustomEvent<NitroEditEvent>;
    "nitro-command": NitroCommandEvent;
    "nitro-commandexecuted": NitroCommandExecutedEvent;
    "nitro-selectionchange": NitroSelectionChangeEvent;
    "nitro-pane": NitroPaneEvent;
  }
  interface HTMLElementEventMap extends NitroLoadEventMap {}
}
