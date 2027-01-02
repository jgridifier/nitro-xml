// SPDX-License-Identifier: MIT
// Generates packages/nitro-xml/agent/tools.json: one MCP-style tool per applyEdit command, from
// edits/schema.json (the op vocabulary the edit corpus replays) plus the chart commands that only the
// typed union in loader/index.d.ts lists. Run `node scripts/gen-agent-tools.mjs`; `--check` fails when the
// committed file is stale (run by packages/nitro-xml/loader/test/agent-kit.test.mjs).
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const root = new URL("..", import.meta.url);
const schema = JSON.parse(readFileSync(new URL("edits/schema.json", root), "utf8"));
const OUT = new URL("packages/nitro-xml/agent/tools.json", root);
const OUT_JS = new URL("packages/nitro-xml/agent/tools.js", root);

const XLSX = ["setCellInput", "setCellValue", "applyStyle", "addSheet", "renameSheet", "deleteSheet", "insertRows", "deleteRows", "insertColumns", "deleteColumns", "insertChart", "setChartType", "setChartLook", "setChartRange", "setChartTitle", "setChartBox", "nudgeChart", "deleteChart", "createTable", "setTableOptions", "setTableStyle", "addTableRow", "convertTableToRange", "insertSparklines", "setSparklines", "clearSparklines", "pasteCells", "createPivotTable", "setPivotTable", "showPivotDetails", "refreshPivotTables", "removePivotTable", "insertSlicer", "setSlicer", "setSlicerItems", "deleteSlicer", "protectSheet", "addComment", "replyToComment", "editComment", "resolveComment", "deleteComment"];
const DOCX = ["setParagraphText", "setRunFormatting", "setParagraphAlign", "setTableCellText", "insertTableRow", "deleteTableRow", "insertTableColumn", "deleteTableColumn", "acceptRevision", "rejectRevision", "acceptAllRevisions", "rejectAllRevisions", "addComment", "replyToComment", "resolveComment", "deleteComment"];
const PPTX = ["setShapeText", "patchShapeGeometry", "setShapeTextStyle", "setShapeRunStyle", "setShapeParagraphAlign", "setShapeBullets", "setShapeAutofit", "setNotesText", "addShape", "addEquation", "setEquation", "addSmartArt", "setSmartArt", "deleteShape", "duplicateShape", "bringForward", "sendBackward", "bringToFront", "sendToBack", "groupShapes", "ungroupShapes", "setShapeFill", "setShapeLine", "addSlide", "deleteSlide", "duplicateSlide", "reorderSlide", "setSlideCellText", "insertSlideTableRow", "deleteSlideTableRow", "insertSlideTableColumn", "deleteSlideTableColumn"];

// What each command does, written for a model choosing a tool. Indexes are 0-based everywhere.
const DESC = {
  setCellInput: "Type into one cell as a user would in the formula bar: '=SUM(A1:A3)' becomes a formula, '42' a number, 'hello' text. Address the cell with `cell` ('Sheet1!B3').",
  setCellValue: "Set one cell's literal value (string, number, boolean or null to clear) without formula parsing.",
  applyStyle: "Format a range. `patch` is nested like Excel's style parts, e.g. { font: { bold: true, color: { rgb: 'FFC00000' } }, fill: { type: 'pattern', pattern: 'solid', fgColor: { rgb: 'FFFFF2CC' } }, numFmt: '0.00%', alignment: { horizontal: 'center', wrapText: true } }. Colours are ARGB hex ({ rgb }) or theme colours ({ theme, tint }). get_range with styles returns this same shape, so a look can be copied. Keys not listed are refused. `range` may carry the sheet: 'Sheet1!A1:C3'.",
  applyCellStyle: "Apply a named cell style (e.g. 'Good', 'Heading 1', 'Currency') to a range.",
  addSheet: "Add a worksheet, optionally named and at a position.",
  renameSheet: "Rename the worksheet at `index`.",
  deleteSheet: "Delete the worksheet at `index`.",
  insertRows: "Insert `count` empty rows before row `at` (0-based). Formulas, charts and defined names shift as in Excel.",
  deleteRows: "Delete `count` rows starting at row `at` (0-based). References into deleted rows become #REF!.",
  insertColumns: "Insert `count` empty columns before column `at` (0-based, A = 0).",
  deleteColumns: "Delete `count` columns starting at column `at` (0-based, A = 0).",
  insertChart: "Insert a chart of `kind` built from `range` (one cell charts its current region). get_content then lists it with its id.",
  setChartType: "Change chart `id` to another kind.",
  setChartLook: "Change how chart `id` looks: kind, title, legend side, data labels, gridlines and axis titles. What you leave out stays as it is; empty title text takes that title off.",
  setChartRange: "Point chart `id` at a new source range on its own sheet (for a chart that came with the file also `Data!A1:C9`). `seriesIn` says whether each series is a row or a column; without `range` the chart keeps its cells and only turns (Switch Row/Column).",
  setChartTitle: "Set chart `id`'s title; empty text removes it.",
  setChartBox: "Move and size chart `id` (pixels at 100% zoom).",
  nudgeChart: "Move chart `id` by dx, dy pixels.",
  deleteChart: "Delete chart `id`.",
  createTable: "Make an Excel table of `range` (one cell takes its current region), with banded rows and filter buttons. `headers` says whether the first row names the columns (guessed when left out). Prefer a table to loose formatting for data people will sort, filter or add to; formulas can then name columns, as in =SUM(Table1[Price]).",
  setTableOptions: "Change the Excel table at a cell: its name, its range (the header row stays where it is), a total row, filter buttons, banded rows or columns, bold first or last column. Formulas that name the table follow a new name.",
  setTableStyle: "Give the Excel table at a cell another built-in style, such as TableStyleLight9, TableStyleMedium2 or TableStyleDark3.",
  addTableRow: "Add an empty row at the end of the Excel table at a cell. It takes the column formulas; a total row and the cells under the table move down.",
  convertTableToRange: "Turn the Excel table at a cell back into plain cells. They keep their look, and formulas that named the table name its cells.",
  insertSparklines: "Put a small chart (line, column or winloss) in each cell of `location` (one column or one row, e.g. 'N2:N8'), one for each row or column of `data` (e.g. 'B2:M8'). Good for showing a trend beside a row of numbers.",
  setSparklines: "Change the group of sparklines at a cell: its kind, marked points (high, low, negative, first, last, markers), a zero axis, one shared scale, and its color (accent1 to accent6, dark1 or #RRGGBB).",
  clearSparklines: "Take the sparklines out of the cells of `range`; with `group: true`, the whole groups they belong to.",
  pasteCells: "Copy a block of cells to another place, as Copy and Paste Special do: formats, merges and formulas come along and relative references follow. `from` is the block ({ sheet: 0, range: 'A1:D20' }), `sheet`, `row` and `col` its new top left cell. `mode` narrows it: values, formulas, formats, noBorders, columnWidths, or link for formulas that keep reading the copied cells. `operation` adds to, subtracts from, multiplies or divides the numbers already there.",
  createPivotTable: "Summarize a table of data: a PivotTable groups its rows by the fields in `rows` and `columns` and works out `values` for each group. `source` is the data with its column names in the first row ('Data!A1:F500', or a table's name). Example: { sheet: 0, source: 'Data!A1:F500', rows: ['Region'], columns: ['Quarter'], values: [{ field: 'Sales', function: 'sum' }] }. It goes on a new sheet unless `to` names a cell. Prefer it to writing SUMIFS formulas for a summary the user will want to rearrange.",
  setPivotTable: "Change a PivotTable, by its name (`pivot`) or a cell in it. Each of rows, columns, filters and values replaces the list it had; what is left out stays. `hide` leaves items out by field ({ Region: ['West'] }), `sort` orders a field, `group` shows dates by month, quarter or year ({ Date: ['months', 'years'] }) and numbers in steps ({ Age: { by: 10 } }), `calculated` adds a formula over the fields ({ Margin: 'Profit/Sales' }), `collapse` folds a row field.",
  showPivotDetails: "List the rows of data behind one number of a PivotTable, as a table on a new sheet: what a double-click on it does in Excel. `row` and `col` name the number's cell.",
  refreshPivotTables: "Work PivotTables out again after their data changed (they do not follow it by themselves, as in Excel). `all: true` does every one in the workbook.",
  removePivotTable: "Take a PivotTable and its cells off the sheet. Its data stays, and its slicers go with it.",
  insertSlicer: "Put filter buttons for people to click beside an Excel table or a PivotTable: one slicer for each of `fields`, on the sheet `sheet`. Name the source with `table` or `pivot` (a PivotTable on that sheet), or give a cell in it. Good on a dashboard.",
  setSlicer: "Change the slicer `name`: caption, header, columns of buttons, style (SlicerStyleLight1 to 6, SlicerStyleDark1 to 6), order, and its box in pixels at 100% zoom.",
  setSlicerItems: "Filter with the slicer `name`: the buttons in `items` are pressed and no others; `null` clears the filter. `getSlicers()` lists the slicers with their buttons.",
  deleteSlicer: "Delete the slicer `name`. What it filtered stays filtered.",
  protectSheet: "Protect a worksheet, so that its locked cells refuse every edit (`sheet_protected`), or take the protection off with `protect: false`. Cells are locked unless their style has protection: { locked: false }: unlock the input cells first with apply_style. `allow` lists what stays possible, e.g. { formatCells: true, sort: true }. Unprotect only when the user asked for it; a sheet with a password must be unprotected by the user.",
  setParagraphText: "Replace the whole text of a paragraph. Address it with `blockId` from get_content (or `blockIndex`).",
  setRunFormatting: "Set bold/italic/underline/size/colour on one run of a paragraph (all runs when `runIndex` is omitted).",
  setParagraphAlign: "Align a paragraph: left, center, right or justify.",
  setTableCellText: "Replace the text of one table cell (row, col 0-based) in the table block.",
  insertTableRow: "Insert a row into a table block at `at`.",
  deleteTableRow: "Delete row `at` from a table block.",
  insertTableColumn: "Insert a column into a table block at `at`.",
  deleteTableColumn: "Delete column `at` from a table block.",
  acceptRevision: "Accept one tracked change by its revision id.",
  rejectRevision: "Reject one tracked change by its revision id.",
  acceptAllRevisions: "Accept every tracked change in the document.",
  rejectAllRevisions: "Reject every tracked change in the document.",
  "xlsx:addComment": "Add a comment to a cell that has neither a comment nor a note. `getComments()` lists the workbook's comments with their ids.",
  "xlsx:replyToComment": "Reply to a cell's comment. A reply reopens a resolved one.",
  "xlsx:editComment": "Replace the text of a comment or reply.",
  "xlsx:deleteComment": "Delete a comment with its replies, or one reply.",
  addComment: "Add a comment anchored on a paragraph (or one of its runs).",
  replyToComment: "Reply to an existing comment.",
  resolveComment: "Mark a comment resolved (or reopen it with resolved: false).",
  deleteComment: "Delete a comment and its replies.",
  setShapeText: "Replace all text in a shape. Address the shape with `elementId` (the shape id from get_content) on `slideIndex`.",
  patchShapeGeometry: "Move, resize, rotate or flip a shape (px, 96 per inch).",
  setShapeTextStyle: "Set bold/italic/size/colour on all text of a shape.",
  setShapeRunStyle: "Set bold/italic/underline/size/colour on one run of one paragraph in a shape.",
  setShapeParagraphAlign: "Align one paragraph of a shape: left, center, right or justify.",
  setShapeBullets: "Turn bullets or numbering on or off for a paragraph range of a shape (kind: none, bullet, number).",
  setShapeAutofit: "Set how a shape and its text fit: `normal` makes the text smaller so it fits the shape, `shrink` changes the shape's height to fit its text, `none` does neither.",
  setNotesText: "Replace the speaker notes of a slide.",
  addShape: "Add a preset shape (e.g. rect, roundRect, ellipse, line) to a slide at x, y with width, height (px, 96 per inch). A line or straightConnector1 with `attach: \"both\"` drawn from the edge of one shape to the edge of another stays attached to them.",
  addEquation: "Add an equation to a slide, written in Office's linear format (x=(-b±√(b^2-4ac))/2a, e^(iπ)+1=0) or picked from the gallery by `builtin` name. It is saved as real Office Math, so PowerPoint can edit it. Centred at x, y px (the slide's centre by default).",
  setEquation: "Replace the equation in an equation shape (linear format, or a gallery `builtin` name).",
  addSmartArt: "Add a SmartArt diagram to a slide: `layout` (blockList, verticalBlockList, process, cycle, orgChart, venn) and its outline as `items` (strings, or { text, level } for sub-items). Saved as a real SmartArt diagram PowerPoint can edit.",
  setSmartArt: "Change a SmartArt diagram's outline (`items` or `text`) and/or its `layout`.",
  deleteShape: "Delete a shape.",
  duplicateShape: "Duplicate a shape on the same slide.",
  bringForward: "Move a shape one step up the z-order.",
  sendBackward: "Move a shape one step down the z-order.",
  bringToFront: "Move a shape to the top of the z-order.",
  sendToBack: "Move a shape to the bottom of the z-order.",
  groupShapes: "Group shapes (by id) into a new group with `groupId`.",
  ungroupShapes: "Ungroup a group shape.",
  setShapeFill: "Set a shape's fill colour ('#RRGGBB'), or null for no fill.",
  setShapeLine: "Set a shape's outline colour, width and arrowheads.",
  addSlide: "Add a slide (at the end, or at `at`).",
  deleteSlide: "Delete the slide at `index`.",
  duplicateSlide: "Duplicate the slide at `index`.",
  reorderSlide: "Move the slide at `from` to position `to`.",
  setSlideCellText: "Replace the text of one cell of a table shape on a slide.",
  insertSlideTableRow: "Insert a row above or below `row` in a slide table.",
  deleteSlideTableRow: "Delete `row` from a slide table.",
  insertSlideTableColumn: "Insert a column left or right of `col` in a slide table.",
  deleteSlideTableColumn: "Delete `col` from a slide table.",
};

const KIND = { type: "string", enum: ["column", "column-stacked", "column-percent", "bar", "bar-stacked", "bar-percent", "line", "line-markers", "line-stacked", "area", "area-stacked", "area-percent", "pie", "doughnut", "scatter", "scatter-lines", "combo", "combo-secondary"] };
const CHART_ID = { type: "integer", minimum: 1, description: "Chart id, as get_content lists it under the sheet's `charts`." };
// Chart and Excel comment commands are applyEdit-only (no corpus op yet), so their arguments live here.
const COMMENT_ID = { type: "string", description: "Id of a comment or reply, as getComments() gives it." };
const EXTRA = {
  "xlsx:addComment": { required: ["sheet", "row", "col", "text"], properties: { sheet: { type: "integer", minimum: 0 }, row: { type: "integer", minimum: 0 }, col: { type: "integer", minimum: 0 }, text: { type: "string", minLength: 1 }, author: { type: "string" } } },
  "xlsx:replyToComment": { required: ["parentId", "text"], properties: { parentId: COMMENT_ID, text: { type: "string", minLength: 1 }, author: { type: "string" } } },
  "xlsx:editComment": { required: ["id", "text"], properties: { id: COMMENT_ID, text: { type: "string", minLength: 1 } } },
  "xlsx:resolveComment": { required: ["id"], properties: { id: COMMENT_ID, resolved: { type: "boolean" } } },
  "xlsx:deleteComment": { required: ["id"], properties: { id: COMMENT_ID } },
  insertChart: { required: ["sheet", "range", "kind"], properties: { sheet: { type: "integer", minimum: 0 }, range: { type: "string" }, kind: KIND } },
  setChartType: { required: ["id", "kind"], properties: { id: CHART_ID, kind: KIND } },
  setChartLook: {
    required: ["id"],
    properties: {
      id: CHART_ID,
      kind: KIND,
      title: { type: "string", maxLength: 255 },
      legend: { type: "string", enum: ["none", "right", "top", "left", "bottom"] },
      labels: { type: "string", enum: ["none", "value", "percent"], description: "percent is for pie and doughnut." },
      gridlines: { type: "boolean" },
      categoryTitle: { type: "string", maxLength: 255 },
      valueTitle: { type: "string", maxLength: 255 },
    },
  },
  setChartRange: { required: ["id"], properties: { id: CHART_ID, range: { type: "string" }, seriesIn: { type: "string", enum: ["rows", "columns"] } } },
  setChartTitle: { required: ["id", "title"], properties: { id: CHART_ID, title: { type: "string", maxLength: 255 } } },
  setChartBox: { required: ["id", "x", "y", "w", "h"], properties: { id: CHART_ID, x: { type: "number" }, y: { type: "number" }, w: { type: "number" }, h: { type: "number" } } },
  nudgeChart: { required: ["id", "dx", "dy"], properties: { id: CHART_ID, dx: { type: "number" }, dy: { type: "number" } } },
  deleteChart: { required: ["id"], properties: { id: CHART_ID } },
};

const AT = { sheet: { type: "integer", minimum: 0 }, row: { type: "integer", minimum: 0 }, col: { type: "integer", minimum: 0 } };
const AT_CELL = ["sheet", "row", "col"];
const ON = { type: "boolean" };
const FIELDS = { type: "array", items: { type: ["string", "integer"] }, description: "Column names of the data, outermost first." };
const PIVOT = {
  rows: FIELDS,
  columns: FIELDS,
  filters: FIELDS,
  values: {
    type: "array",
    items: {
      type: "object",
      required: ["field"],
      properties: {
        field: { type: ["string", "integer"] },
        function: { type: "string", enum: ["sum", "count", "average", "max", "min", "product", "countNums", "stdDev", "stdDevp", "var", "varp"] },
        showAs: { type: "string", enum: ["normal", "percentOfTotal", "percentOfCol", "percentOfRow", "runTotal", "difference", "percent", "percentDiff"], description: "A share of a total; or along the field `base`: a running total, or the difference from (difference, percentDiff) or share of (percent) `baseItem`" },
        base: { type: ["string", "integer"], description: "A field in rows or columns; the innermost row field when left out" },
        baseItem: { description: "'previous' (when left out), 'next', or an item as the report shows it" },
        name: { type: "string" },
        numberFormat: { type: "string", description: "e.g. '#,##0' or '0.0%'" },
      },
    },
  },
  hide: { type: "object", additionalProperties: { type: "array" }, description: "Items to leave out, by field name; [] shows them all again." },
  group: {
    type: "object",
    additionalProperties: {
      type: ["array", "object"],
      items: { type: "string", enum: ["days", "months", "quarters", "years"] },
      properties: { start: { type: "number" }, end: { type: "number" }, by: { type: "number", exclusiveMinimum: 0 } },
    },
    description: "By field name: the units to show a column of dates by (months of several years need years too), or { by, start, end } to cut a column of numbers into steps; start and end are the data's own when left out. [] shows single dates or numbers again.",
  },
  calculated: {
    type: "object",
    additionalProperties: { type: ["string", "object", "null"], properties: { name: { type: "string" }, formula: { type: "string" } } },
    description: "Calculated fields by name: a formula over the other fields, worked out from their sums on every line ({ Margin: 'Profit/Sales' }; names with spaces in single quotes). They go in values. { name, formula } renames one, null deletes it.",
  },
  sort: { type: "object", additionalProperties: { type: "string", enum: ["ascending", "descending"] } },
  collapse: { type: "object", required: ["field"], properties: { field: { type: ["string", "integer"] }, item: {}, collapsed: ON } },
  layout: { type: "string", enum: ["compact", "outline", "tabular"] },
  subtotals: ON,
  grandTotalRow: ON,
  grandTotalColumn: ON,
  style: { type: ["string", "null"], description: "PivotStyleLight1 to 28, PivotStyleMedium1 to 28, PivotStyleDark1 to 28; null for none." },
  rowHeaders: ON,
  columnHeaders: ON,
  bandedRows: ON,
  bandedColumns: ON,
  name: { type: "string" },
  replace: { ...ON, description: "Cover cells that hold something. Ask the user first." },
};
Object.assign(EXTRA, {
  createTable: { required: ["sheet", "range"], properties: { sheet: AT.sheet, range: { type: "string" }, headers: ON, style: { type: "string", description: "Built-in style name; TableStyleMedium2 when left out." } } },
  setTableOptions: {
    required: AT_CELL,
    properties: { ...AT, name: { type: "string", maxLength: 255 }, range: { type: "string", description: "The whole table with its header row, e.g. 'A4:F20'." }, headerRow: ON, totalsRow: ON, filterButton: ON, bandedRows: ON, bandedColumns: ON, firstColumn: ON, lastColumn: ON },
  },
  setTableStyle: { required: [...AT_CELL, "style"], properties: { ...AT, style: { type: "string" } } },
  addTableRow: { required: AT_CELL, properties: { ...AT } },
  convertTableToRange: { required: AT_CELL, properties: { ...AT } },
  insertSparklines: { required: ["sheet", "kind", "data", "location"], properties: { sheet: AT.sheet, kind: { type: "string", enum: ["line", "column", "winloss"] }, data: { type: "string" }, location: { type: "string" } } },
  setSparklines: {
    required: AT_CELL,
    properties: { ...AT, kind: { type: "string", enum: ["line", "column", "winloss"] }, high: ON, low: ON, negative: ON, first: ON, last: ON, markers: ON, axis: ON, sameScale: ON, color: { type: "string" }, data: { type: "string" }, location: { type: "string" }, one: ON },
  },
  clearSparklines: { required: ["sheet", "range"], properties: { sheet: AT.sheet, range: { type: "string" }, group: ON } },
  pasteCells: {
    required: ["from", ...AT_CELL],
    properties: {
      from: { type: "object", required: ["sheet", "range"], properties: { sheet: AT.sheet, range: { type: "string", description: "A1 range without a sheet name, e.g. 'A1:D20'" } } },
      ...AT,
      mode: { type: "string", enum: ["all", "formats", "noBorders", "formulas", "formulasNumberFormats", "values", "valuesNumberFormats", "valuesSourceFormats", "columnWidths", "validation", "comments", "link"] },
      operation: { type: "string", enum: ["add", "subtract", "multiply", "divide"] },
      skipBlanks: ON,
      transpose: ON,
      keepColumnWidths: ON,
    },
  },
  createPivotTable: { required: ["sheet"], properties: { ...AT, source: { type: "string" }, to: { type: "string" }, ...PIVOT } },
  setPivotTable: { required: ["sheet"], properties: { ...AT, pivot: { type: "string" }, source: { type: "string" }, ...PIVOT } },
  showPivotDetails: { required: AT_CELL, properties: AT },
  refreshPivotTables: { required: ["sheet"], properties: { ...AT, all: ON, pivot: { type: "string" }, replace: ON } },
  removePivotTable: { required: ["sheet"], properties: { ...AT, pivot: { type: "string" } } },
  insertSlicer: { required: ["sheet", "fields"], properties: { ...AT, fields: { type: "array", items: { type: "string" }, minItems: 1 }, table: { type: "string" }, pivot: { type: "string" } } },
  setSlicer: {
    required: ["name"],
    properties: {
      name: { type: "string" }, caption: { type: "string", maxLength: 255 }, showCaption: ON, columns: { type: "integer", minimum: 1, maximum: 100 }, style: { type: "string" }, descending: ON,
      crossFilter: { type: "string", enum: ["showItemsWithDataAtTop", "showItemsWithNoData", "none"] }, hideNoData: ON,
      box: { type: "object", required: ["x", "y", "w", "h"], properties: { x: { type: "number" }, y: { type: "number" }, w: { type: "number" }, h: { type: "number" } } },
    },
  },
  setSlicerItems: { required: ["name", "items"], properties: { name: { type: "string" }, items: { type: ["array", "null"], items: { type: "string" } }, replace: ON } },
  deleteSlicer: { required: ["name"], properties: { name: { type: "string" } } },
  protectSheet: { required: ["sheet"], properties: { sheet: AT.sheet, protect: ON, allow: { type: "object", additionalProperties: ON } } },
});

// applyStyle's patch is `{ type: "object" }` in edits/schema.json; spell out what the engine reads (style_patch.rs) so a
// model does not guess flat keys like `bold`, which the engine ignores.
// Keys match what the engine's style patch reads (rs/crates/nitro-xml-xlsx/src/edit/style_patch.rs) and what
// get_range({ styles: true }) returns, so a style read back can be applied again. Unknown keys are refused;
// values are left loose where Excel has long lists (border styles, fill patterns).
const COLOR = { type: "object", additionalProperties: false, description: "ARGB hex { rgb: 'FF1F4E79' }, or a theme colour { theme: 4, tint: 0.4 }", properties: { rgb: { type: "string", pattern: "^[0-9A-Fa-f]{8}$" }, theme: { type: "number" }, tint: { type: "number" }, indexed: { type: "number" }, auto: { type: "boolean" } } };
const EDGE = { type: "object", additionalProperties: false, required: ["style"], properties: { style: { type: "string", description: "thin, medium, thick, dashed, dotted, double, hair, mediumDashed, dashDot, ..." }, color: COLOR } };
const STYLE_PATCH = {
  type: "object",
  additionalProperties: false,
  properties: {
    font: { type: "object", additionalProperties: false, properties: { bold: { type: "boolean" }, italic: { type: "boolean" }, underline: { type: "string", description: "single, double, singleAccounting, doubleAccounting or none" }, strike: { type: "boolean" }, size: { type: "number", description: "Points" }, name: { type: "string" }, color: COLOR, vertAlign: { type: "string", enum: ["superscript", "subscript", "baseline"] }, family: { type: "number" }, scheme: { type: "string" } } },
    fill: { type: "object", additionalProperties: false, properties: { type: { type: "string", enum: ["pattern", "gradient"] }, pattern: { type: "string", description: "solid, none, gray125, darkGrid, ..." }, fgColor: COLOR, bgColor: COLOR, gradient: { type: "string" }, degree: { type: "number" }, stops: { type: "array", items: { type: "object", additionalProperties: false, properties: { position: { type: "number" }, color: COLOR } } } } },
    border: { type: "object", additionalProperties: false, properties: { left: EDGE, right: EDGE, top: EDGE, bottom: EDGE, diagonal: EDGE, diagonalUp: { type: "boolean" }, diagonalDown: { type: "boolean" } } },
    numFmt: { type: "string", description: "Excel number format code, e.g. '#,##0.00', '0%', 'yyyy-mm-dd'" },
    alignment: { type: "object", additionalProperties: false, properties: { horizontal: { type: "string", description: "general, left, center, right, fill, justify, centerContinuous, distributed" }, vertical: { type: "string", description: "top, center, bottom, justify, distributed" }, wrapText: { type: "boolean" }, shrinkToFit: { type: "boolean" }, indent: { type: "number" }, textRotation: { type: "number" }, readingOrder: { type: "number" } } },
    protection: { type: "object", additionalProperties: false, properties: { locked: { type: "boolean" }, hidden: { type: "boolean" } } },
    cellStyleName: { type: "string" },
    quotePrefix: { type: "boolean" },
    pivotButton: { type: "boolean" },
  },
};

function opSchema(format, command) {
  const own = EXTRA[`${format}:${command}`];
  if (own) return structuredClone(own);
  if (EXTRA[command]) return structuredClone(EXTRA[command]);
  if (command === "applyStyle") {
    const branch = schema.$defs.op.allOf.find((b) => b.if.properties.op.const === "applyStyle");
    const t = structuredClone(branch.then);
    t.properties.patch = structuredClone(STYLE_PATCH);
    return t;
  }
  for (const branch of schema.$defs.op.allOf) {
    const c = branch.if.properties.op;
    if (c.const === command || (c.enum && c.enum.includes(command))) return structuredClone(branch.then);
  }
  throw new Error(`gen-agent-tools: ${command} has no arguments in edits/schema.json`);
}

function inlineRefs(v) {
  if (Array.isArray(v)) return v.map(inlineRefs);
  if (!v || typeof v !== "object") return v;
  if (typeof v.$ref === "string") {
    const name = v.$ref.replace("#/$defs/", "");
    return inlineRefs(structuredClone(schema.$defs[name]));
  }
  return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, inlineRefs(x)]));
}

const snake = (s) => s.replace(/[A-Z]/g, (c) => "_" + c.toLowerCase());

/** Adds the stable-address arguments the kit resolves before calling applyEdit. */
function withAddresses(format, s) {
  const p = (s.properties ||= {});
  let req = s.required || [];
  const alt = [];
  if (format === "xlsx") {
    if (p.sheet) p.sheet = { type: ["integer", "string"], description: "Sheet index (0-based) or sheet name." };
    if (p.row && p.col && p.sheet) {
      p.cell = { type: "string", description: "A1 address, optionally with the sheet: 'B3' or 'Sheet1!B3' or \"'My sheet'!B3\"." };
      alt.push(["cell"]);
      alt.push(["sheet", "row", "col"]);
      req = req.filter((k) => !["sheet", "row", "col"].includes(k));
    } else if (p.range && p.sheet) {
      p.range = { type: "string", description: "A1 range, optionally with the sheet: 'A1:C3' or 'Sheet1!A1:C3'." };
      req = req.filter((k) => k !== "sheet");
    }
  }
  if (format === "docx" && p.blockIndex) {
    p.blockId = { type: "string", description: "Block id from get_content (e.g. 'p12', 't3'); preferred over blockIndex." };
    p.blockIndex.description = "0-based body block index; use blockId when you have it.";
    alt.push(["blockId"], ["blockIndex"]);
    req = req.filter((k) => k !== "blockIndex");
  }
  if (format === "pptx" && p.elementId && p.elementIndex) {
    p.elementId.description = "Shape id from get_content; preferred over elementIndex.";
  }
  s.required = req;
  if (alt.length) s.anyOf = alt.map((r) => ({ required: r }));
  if (!s.required.length) delete s.required;
  return s;
}

function tool(format, command) {
  const s = withAddresses(format, inlineRefs(opSchema(format, command)));
  return {
    name: snake(command),
    format,
    command,
    description: DESC[`${format}:${command}`] || DESC[command],
    inputSchema: { type: "object", ...s },
  };
}

const READS = [
  { name: "get_content", format: "*", read: "content", description: "Read the document as data: docx blocks (paragraphs with ids, style, text; tables as rows), pptx slides (shape ids, text, notes), xlsx sheets with used ranges. Call this first to learn the ids to edit. Pass formatting: true to also get each paragraph's runs with bold, italic, size and colour (docx, pptx) and shape fills (pptx).", inputSchema: { type: "object", properties: { offset: { type: "integer", minimum: 0 }, limit: { type: "integer", minimum: 1 }, formatting: { type: "boolean" } } } },
  { name: "get_range", format: "xlsx", read: "range", description: "Read values (and optionally formulas, number formats and styles) of an xlsx range such as 'Sheet1!A1:F20'. With styles, each cell gets an index into styleTable, whose entries have the same shape apply_style takes as patch.", inputSchema: { type: "object", required: ["range"], properties: { range: { type: "string" }, formulas: { type: "boolean" }, formats: { type: "boolean" }, styles: { type: "boolean" } } } },
  { name: "get_document_theme", format: "*", read: "theme", description: "Read the file's own Office theme: colour slots dk1, lt1, dk2, lt2, accent1 to accent6, hlink, folHlink as #RRGGBB, and the heading and body fonts. Use it to keep new content on brand. In xlsx a theme colour { theme: n } counts lt1, dk1, lt2, dk2, then accent1 to accent6 from 0, so accent1 is { theme: 4 }. Returns null when the file has no theme.", inputSchema: { type: "object", properties: {} } },
  { name: "find_text", format: "*", read: "find", description: "Find text (case-insensitive) and return stable addresses: xlsx cells ('Sheet1!B3'), docx block ids, pptx slide index and shape id.", inputSchema: { type: "object", required: ["text"], properties: { text: { type: "string", minLength: 1 }, limit: { type: "integer", minimum: 1 } } } },
];

const out = {
  $comment: "Generated by scripts/gen-agent-tools.mjs from edits/schema.json. Do not edit by hand.",
  version: 1,
  tools: [
    ...READS,
    ...XLSX.map((c) => tool("xlsx", c)),
    ...DOCX.map((c) => tool("docx", c)),
    ...PPTX.map((c) => tool("pptx", c)),
  ],
};
for (const t of out.tools) if (!t.description) throw new Error(`gen-agent-tools: ${t.command} has no description`);
const text = JSON.stringify(out, null, 2) + "\n";
// The same catalog as an ES module, so browsers and bundlers need no JSON import attributes.
const js = `// SPDX-License-Identifier: MIT\n// Generated by scripts/gen-agent-tools.mjs. Do not edit by hand.\nexport default ${JSON.stringify(out)};\n`;
if (process.argv.includes("--check")) {
  for (const [url, want] of [[OUT, text], [OUT_JS, js]]) {
    let cur = "";
    try { cur = readFileSync(url, "utf8"); } catch { /* missing counts as stale */ }
    if (cur !== want) {
      console.error(`gen-agent-tools: ${fileURLToPath(url)} is stale; run node scripts/gen-agent-tools.mjs`);
      process.exit(1);
    }
  }
} else {
  writeFileSync(OUT, text);
  writeFileSync(OUT_JS, js);
  console.log(`wrote ${out.tools.length} tools`);
}
