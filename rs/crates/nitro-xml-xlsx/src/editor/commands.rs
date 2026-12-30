// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/ui/commands/font.ts,
// alignment.ts and number.ts (style patches for Home ribbon ids); changes listed in PROVENANCE.md.
//! Map chrome command ids onto #66/#67 edit ops (`applyStyle`, `setCellInput`, sheets).

use serde_json::{json, Value};

use crate::address::{format_address, parse_range, MAX_COL, MAX_ROW};
use crate::edit::host::XlsxHost;
use crate::model::CellAddress;
use crate::numfmt::{step_decimals, BUILTIN_NUMBER_FORMATS};
use crate::styles::style_at;
use nitro_xml_opc::edit::EditError;

/// `format.number:<code>` sets the number format of the selection (Format Cells, Number tab).
pub const NUMBER_FORMAT_PREFIX: &str = "format.number:";

/// `format.apply:<json>` is the Format Cells dialog's OK: one `formatCells` command (one undo step) carrying
/// only the properties the person changed, as `{"font":{..},"alignment":{..},"fill":{..},"numFmt":"..","merge":bool,
/// "protection":{"locked":bool,"hidden":bool},"border":{"top":{"style":"thick","color":{..}}|null,..}}` (see
/// `edit::border_spec` for the border edges).
pub const FORMAT_APPLY_PREFIX: &str = "format.apply:";

/// `<merge id>:confirm` (`home.merge-center:confirm`, ...) is the same merge once the person has accepted Excel's
/// warning that it keeps only the upper-left value. Without it a merge that would discard values is refused with
/// `merge_discards_values`. In a `format.apply:` spec the same answer is the field `"confirm": true`.
pub const MERGE_CONFIRM_SUFFIX: &str = ":confirm";

/// `format.row-height:<points>`, `format.column-width:<characters>` and `format.default-width:<characters>` are the
/// answers of Home > Format's size dialogs: the typed number rides in the id and the rows or columns are the
/// selection's, so one command is one undo step.
const ROW_HEIGHT_PREFIX: &str = "format.row-height:";
const COLUMN_WIDTH_PREFIX: &str = "format.column-width:";
const DEFAULT_WIDTH_PREFIX: &str = "format.default-width:";

/// Refusals of Home > Format's size and visibility commands (the code leads the message, as in the other refusals).
pub const HOME_CELLS_REFUSAL_CODES: &[&str] = &[
    "row_height_invalid",
    "column_width_invalid",
    "default_width_invalid",
    "too_many_rows",
];

/// Excel's limits: a row is at most 409 points tall, a column at most 255 characters wide.
const MAX_ROW_HEIGHT_PT: f64 = 409.0;
const MAX_COLUMN_CHARS: f64 = 255.0;
/// Most rows one Hide, Unhide or Row Height command names: each one is an entry of the sheet and a line of the file.
const MAX_ROWS_PER_COMMAND: u32 = 100_000;

/// Active cell plus the A1 range the ribbon should format.
#[derive(Debug, Clone)]
pub struct SelectionTarget {
    pub sheet: u32,
    pub row: u32,
    pub col: u32,
    pub range: String,
    /// First visible `(row, col)` of the sheet's scroll position, read when the command runs.
    /// Freeze commands freeze relative to it, as Excel does.
    pub top_left: (u32, u32),
    /// The rest of a multi-range selection (Ctrl+click), as A1 ranges after `range`. Only the
    /// Borders presets read these; every other command acts on `range`.
    pub extra_ranges: Vec<String>,
}

impl SelectionTarget {
    /// A target for a view scrolled to the sheet origin.
    pub fn cell(sheet: u32, row: u32, col: u32) -> Self {
        Self {
            sheet,
            row,
            col,
            range: format_address(&CellAddress { row, col }),
            top_left: (0, 0),
            extra_ranges: Vec::new(),
        }
    }

    /// The same target for a view whose first visible cell is `(row, col)`.
    pub fn with_top_left(mut self, row: u32, col: u32) -> Self {
        self.top_left = (row, col);
        self
    }
}

/// A chrome id that this editor can run, or a pass-through the stub registry still records.
#[derive(Debug, Clone)]
pub enum MappedCommand {
    Save,
    Undo,
    Redo,
    /// `(op id, args, structure change, history label)`.
    Op {
        id: &'static str,
        args: Value,
        structure: bool,
        label: &'static str,
    },
    /// A command whose payload cannot be read: refused with this error, nothing changes.
    Refused(EditError),
    Unmapped,
}

const FONT_SIZES: &[f64] = &[
    8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0, 28.0, 36.0, 48.0, 72.0,
];

/// Ribbon ids that add a conditional-format preset (the id after `home.cf-` names the preset).
const CF_PRESET_COMMANDS: &[&str] = &[
    "home.cf-top10-items",
    "home.cf-top10-percent",
    "home.cf-bottom10-items",
    "home.cf-bottom10-percent",
    "home.cf-above-average",
    "home.cf-below-average",
    "home.cf-duplicate",
    "home.cf-unique",
    "home.cf-bar-blue",
    "home.cf-bar-green",
    "home.cf-bar-red",
    "home.cf-bar-orange",
    "home.cf-bar-lightblue",
    "home.cf-bar-purple",
    "home.cf-scale-gyr",
    "home.cf-scale-ryg",
    "home.cf-scale-gwr",
    "home.cf-scale-rwg",
    "home.cf-scale-bwr",
    "home.cf-scale-rwb",
    "home.cf-scale-wr",
    "home.cf-scale-rw",
    "home.cf-scale-wg",
    "home.cf-scale-gw",
    "home.cf-scale-gy",
    "home.cf-scale-yg",
    "home.cf-icons-3arrows",
    "home.cf-icons-3lights",
    "home.cf-icons-3symbols",
    "home.cf-icons-3flags",
    "home.cf-icons-4arrows",
    "home.cf-icons-5arrows",
    "home.cf-icons-5rating",
    "home.cf-icons-5quarters",
    "home.cf-icons-3arrows-gray",
    "home.cf-icons-3triangles",
    "home.cf-icons-4arrows-gray",
    "home.cf-icons-5arrows-gray",
    "home.cf-icons-3lights-rimmed",
    "home.cf-icons-3signs",
    "home.cf-icons-4lights",
    "home.cf-icons-redtoblack",
    "home.cf-icons-3symbols-plain",
    "home.cf-icons-3stars",
    "home.cf-icons-4rating",
    "home.cf-icons-5boxes",
];

/// Gridline colours the View ribbon offers: `view.gridcolor:<indexed colorId>` or `:auto`.
const VIEW_GRID_COLORS: &[&str] = &[
    "view.gridcolor:auto",
    "view.gridcolor:8",
    "view.gridcolor:23",
    "view.gridcolor:10",
    "view.gridcolor:17",
    "view.gridcolor:12",
    "view.gridcolor:20",
];

/// The ids the Page Layout ribbon sends (`page_op` reads them). `page.scale` and `page.print-titles` also take a value
/// after a colon (`page.scale:85`, `page.print-titles:$1:$2`); the Scale box and the Print Titles dialog send those.
pub const PAGE_LAYOUT_COMMANDS: &[&str] = &[
    "page.margins:normal",
    "page.margins:wide",
    "page.margins:narrow",
    "page.orientation:portrait",
    "page.orientation:landscape",
    "page.size:1",
    "page.size:5",
    "page.size:9",
    "page.size:8",
    "page.size:3",
    "page.fit-width:0",
    "page.fit-width:1",
    "page.fit-width:2",
    "page.fit-height:0",
    "page.fit-height:1",
    "page.fit-height:2",
    "page.scale",
    "page.gridlines-print",
    "page.headings-print",
    "page.print-area-set",
    "page.print-area-clear",
    // The dialog is the frame's (`xlsx-page-layout.js`); it sends `page.print-titles:<rows>` itself.
    "page.print-titles-dialog",
];

/// Borders menu ids: `home.border-<preset>` draws that preset (see `edit::borders`).
pub const BORDER_COMMANDS: &[&str] = &[
    "home.border-all",
    "home.border-outside",
    "home.border-thick-outside",
    // The Rust chrome menu's name for Thick Outside Borders.
    "home.border-thick-box",
    "home.border-bottom",
    "home.border-top",
    "home.border-left",
    "home.border-right",
    "home.border-bottom-double",
    "home.border-thick-bottom",
    "home.border-top-bottom",
    "home.border-none",
];

/// The Borders button itself: repeats the last preset used.
pub const BORDERS_BUTTON: &str = "home.borders";

/// Ribbon / shortcut ids that correspond to cell, style, or sheet ops.
pub fn map_chrome_command(id: &str, target: &SelectionTarget, host: &XlsxHost) -> MappedCommand {
    let (id, confirm) = match id.strip_suffix(MERGE_CONFIRM_SUFFIX) {
        Some(base)
            if matches!(
                base,
                "home.merge-center" | "home.merge-across" | "home.merge-cells"
            ) =>
        {
            (base, true)
        }
        _ => (id, false),
    };
    match id {
        "file.save" => return MappedCommand::Save,
        "edit.undo" => return MappedCommand::Undo,
        "edit.redo" => return MappedCommand::Redo,
        // Cut and Paste need the browser clipboard; the loader runs them (setCellBlock) and
        // this arm only records that the ids are known to the editor.
        // Paste's options are the engine's `pasteCells` with another mode, or for text the same block write (xlsx-paste-modes.js).
        "home.cut"
        | "home.paste"
        | "home.paste-values"
        | "home.paste-formulas"
        | "home.paste-transpose"
        | "home.paste-values-number"
        | "home.paste-values-source"
        | "home.paste-formulas-number"
        | "home.paste-no-borders"
        | "home.paste-column-widths"
        | "home.paste-link"
        | "home.paste-special"
        | "home.paste-formatting" => return MappedCommand::Unmapped,
        // Dialogs the loader owns (Manage Rules, Data Validation): the id opens a dialog, and the dialog's OK sends
        // the engine commands (`updateCfRule`, `setDataValidation`, ...) through `applyEdit`.
        // Format Cells is one of them: its OK sends `format.number:<code>` (see `NUMBER_FORMAT_PREFIX`).
        // Create Table (Ctrl+T, Insert > Table, Home > Format as Table) opens the Create Table dialog; its OK sends
        // `createTable`. Convert to Range sends `convertTableToRange` from the cell the dialog layer reads.
        // `format.cells-font` (Ctrl+Shift+F, Ctrl+Shift+P) opens the same dialog on its Font tab, Orientation > Format
        // Cell Alignment on its Alignment tab. Link opens the hyperlink dialog (`setHyperlink`).
        "home.cf-manage"
        | "data.validation"
        | "format.cells"
        | "format.cells-font"
        | "home.alignment-settings"
        | "insert.link"
        // Home > Cells > Format: the loader asks the question (Row Height, Column Width, Default Width), fits the
        // columns (AutoFit Column Width) or opens the sheet tab bar's own rename box, Move or Copy dialog, colour menu
        // and Unhide list. The answer arrives as `format.row-height:<points>` and the like (the prefixes above).
        // AutoFit Row Height is the engine's own `autoFitRowHeight` (mapped below).
        | "format.row-height"
        | "format.column-width"
        | "format.default-width"
        | "format.autofit-columns"
        | "sheet.rename"
        | "sheet.move-copy"
        | "sheet.tab-color"
        | "sheet.unhide"
        | "insert.table"
        | "home.format-as-table"
        | "table.convert-to-range"
        // Table Design: `XlsxView::dispatch_chrome` reads the table under the active cell and runs `setTableOptions`.
        | "insert.pivot-table"
        | "data.refresh-all"
        | "pivot.refresh"
        | "pivot.change-source"
        | "pivot.field-list"
        | "pivot.expand"
        | "pivot.collapse"
        | "pivot.group"
        | "pivot.ungroup"
        | "pivot.calculated-field"
        | "pivot.clear"
        | "pivot.remove"
        | "pivot.layout"
        | "pivot.subtotals"
        | "pivot.grand-totals"
        | "pivot.style"
        | "pivot.row-headers"
        | "pivot.column-headers"
        | "pivot.banded-rows"
        | "pivot.banded-columns"
        // Slicers: the page's dialogs and tab run `insertSlicer`, `setSlicer` and `deleteSlicer`.
        | "insert.slicer"
        | "slicer.settings"
        | "slicer.header"
        | "slicer.columns"
        | "slicer.style"
        | "slicer.sort"
        | "slicer.clear"
        | "slicer.multi"
        | "slicer.delete"
        | "insert.sparkline-line"
        | "insert.sparkline-column"
        | "insert.sparkline-winloss"
        | "sparkline.edit-data"
        | "sparkline.kind"
        | "sparkline.high"
        | "sparkline.low"
        | "sparkline.negative"
        | "sparkline.first"
        | "sparkline.last"
        | "sparkline.markers"
        | "sparkline.axis"
        | "sparkline.same-scale"
        | "sparkline.color"
        | "sparkline.clear"
        | "sparkline.clear-group"
        | "table.name"
        | "table.resize"
        | "table.total-row"
        | "table.filter-button"
        | "table.banded-rows"
        | "table.banded-columns"
        | "table.first-column"
        | "table.last-column" => return MappedCommand::Unmapped,
        // Format Painter copy and paste need the session's clip: `EditorSession::dispatch_chrome` runs them
        // before this map, so they are known here and never reach it.
        "home.format-painter" | "home.format-copy" | "home.format-paste" => {
            return MappedCommand::Unmapped
        }
        // Formulas tab: Insert Function, Name Manager and Define Name open the loader's dialogs (their OK sends
        // `host-insert-function` or `defineName`), the traces draw arrows or select cells (`host-trace`, `host-goto-special`), Evaluate Formula is `host-evaluate`, Calculate Now is run by
        // `EditorSession::dispatch_chrome` and F4's Repeat by the wasm dispatcher before this map.
        "formulas.insert-function"
        | "formulas.name-manager"
        | "formulas.define-name"
        | "formulas.error-menu"
        | "formulas.trace-precedents"
        | "formulas.trace-dependents"
        | "formulas.remove-arrows"
        | "formulas.go-to-precedents"
        | "formulas.go-to-dependents"
        | "formulas.evaluate"
        | "formulas.calculate-now"
        | "edit.repeat" => return MappedCommand::Unmapped,
        // Insert / Edit Note open the loader's note box, whose commit sends `setNote`; New Comment its pane (`addComment`).
        "review.new-note" | "review.edit-note" | "review.new-comment" => return MappedCommand::Unmapped,
        "review.delete-note" => {
            return op(
                "deleteNote",
                json!({ "sheet": target.sheet, "range": format_address(&CellAddress { row: target.row, col: target.col }) }),
                false,
                "Delete Note",
            );
        }
        // Clear > Clear Comments and Notes: the notes of the selection, nothing to do without one.
        "home.clear-comments" => {
            let any = host.sheet(target.sheet).is_ok_and(|s| {
                parse_range(&target.range).is_some_and(|r| {
                    s.notes.iter().any(|n| {
                        (r.start.row..=r.end.row).contains(&n.row)
                            && (r.start.col..=r.end.col).contains(&n.col)
                    })
                })
            });
            if !any {
                return MappedCommand::Unmapped;
            }
            return op(
                "deleteNote",
                json!({ "sheet": target.sheet, "range": target.range }),
                false,
                "Clear Comments and Notes",
            );
        }
        "review.toggle-note" => {
            return op(
                "showNote",
                json!({ "sheet": target.sheet, "row": target.row, "col": target.col, "show": "toggle" }),
                false,
                "Show/Hide Note",
            );
        }
        "review.show-all-notes" => {
            return op(
                "showAllNotes",
                json!({ "sheet": target.sheet, "show": "toggle" }),
                false,
                "Show All Notes",
            );
        }
        "home.clear-contents" => {
            return op(
                "setCellInput",
                json!({
                    "sheet": target.sheet,
                    "row": target.row,
                    "col": target.col,
                    "text": "",
                }),
                false,
                "Clear Contents",
            );
        }
        // Tab-bar operations carry their arguments: `sheet.do:{"op":"moveSheet","from":0,"to":2}`.
        _ if id.starts_with("sheet.do:") => return sheet_do(&id["sheet.do:".len()..]),
        // Any chart type by name: `insert.chart=column-stacked`.
        _ if matches!(id.split_once('='), Some(("insert.chart", _))) => {
            return op(
                "insertChart",
                json!({ "sheet": target.sheet, "range": target.range, "kind": &id["insert.chart=".len()..] }),
                false,
                "Insert Chart",
            );
        }
        "insert.chart-column" | "insert.chart-bar" | "insert.chart-line" | "insert.chart-pie" => {
            let (kind, label) = match id {
                "insert.chart-column" => ("column", "Insert Column Chart"),
                "insert.chart-bar" => ("bar", "Insert Bar Chart"),
                "insert.chart-line" => ("line", "Insert Line Chart"),
                _ => ("pie", "Insert Pie Chart"),
            };
            return op(
                "insertChart",
                json!({ "sheet": target.sheet, "range": target.range, "kind": kind }),
                false,
                label,
            );
        }
        "sheet.insert" => {
            return op(
                "addSheet",
                json!({ "at": target.sheet }),
                true,
                "Insert Sheet",
            );
        }
        // Home > Format > Hide & Unhide: the selection's rows or columns. The last visible sheet cannot be hidden
        // (the engine refuses it, as Excel does).
        "format.hide-rows"
        | "format.hide-columns"
        | "format.unhide-rows"
        | "format.unhide-columns" => return hide_op(id, target, host),
        "sheet.hide" => {
            return op(
                "setSheetState",
                json!({ "index": target.sheet, "state": "hidden" }),
                true,
                "Hide Sheet",
            );
        }
        // Page Layout tab: `page.<setting>:<value>`, the print area from the selection, the print titles dialog's OK.
        _ if id.starts_with("page.") => return page_op(id, target, host),
        _ if id.starts_with(ROW_HEIGHT_PREFIX)
            || id.starts_with(COLUMN_WIDTH_PREFIX)
            || id.starts_with(DEFAULT_WIDTH_PREFIX) =>
        {
            return size_op(id, target);
        }
        // View > Show: flip the active sheet's gridlines / headings / formulas flag.
        // Formulas > Show Formulas (Ctrl+`) is the same switch as View > Show > Formulas.
        "view.gridlines" | "view.headings" | "view.formulas" | "formulas.show-formulas" => {
            let view = host.sheet(target.sheet).ok().map(|s| &s.view);
            let (key, now, label) = match id {
                "view.gridlines" => (
                    "showGridLines",
                    view.is_none_or(|v| v.show_grid_lines),
                    "Gridlines",
                ),
                "view.headings" => (
                    "showHeaders",
                    view.is_none_or(|v| v.show_headers),
                    "Headings",
                ),
                _ => (
                    "showFormulas",
                    view.is_some_and(|v| v.show_formulas == Some(true)),
                    "Show Formulas",
                ),
            };
            return op(
                "setSheetView",
                json!({ "sheet": target.sheet, key: !now }),
                false,
                label,
            );
        }
        // View > Window > Freeze Panes: rows above and columns left of the active cell, the top row, the
        // first column, or none. Freezing the sheet origin (A1) freezes nothing, as in Excel.
        "view.freeze-panes"
        | "view.freeze-top-row"
        | "view.freeze-first-column"
        | "view.unfreeze-panes" => {
            // Excel freezes what is visible: the band starts at the first visible row / column, and
            // Freeze Panes splits at the active cell, so an active cell above or left of the visible
            // area freezes nothing on that axis.
            let (top_row, top_col) = target.top_left;
            let (rows, cols) = match id {
                "view.freeze-top-row" => (1, 0),
                "view.freeze-first-column" => (0, 1),
                "view.unfreeze-panes" => (0, 0),
                _ => (
                    target.row.saturating_sub(top_row),
                    target.col.saturating_sub(top_col),
                ),
            };
            // The same split already in place is a no-op.
            let frozen = host
                .sheet(target.sheet)
                .ok()
                .and_then(|s| s.view.freeze.as_ref())
                .map_or((0, 0, 0, 0), |f| {
                    (f.rows, f.cols, f.origin_row, f.origin_col)
                });
            let want = (
                if rows > 0 { top_row + rows } else { 0 },
                if cols > 0 { top_col + cols } else { 0 },
                if rows > 0 { top_row } else { 0 },
                if cols > 0 { top_col } else { 0 },
            );
            if frozen == want {
                return MappedCommand::Unmapped;
            }
            return op(
                "setSheetView",
                json!({
                    "sheet": target.sheet,
                    "freezeRows": rows,
                    "freezeCols": cols,
                    "topLeftRow": top_row,
                    "topLeftCol": top_col,
                }),
                false,
                "Freeze Panes",
            );
        }
        // View > Show > Gridline Color: `view.gridcolor:<indexed colorId>` or `view.gridcolor:auto`.
        _ if VIEW_GRID_COLORS.contains(&id) => {
            let color = match &id["view.gridcolor:".len()..] {
                "auto" => Value::Null,
                n => match n.parse::<u32>() {
                    Ok(n) => json!(n),
                    Err(_) => return MappedCommand::Unmapped,
                },
            };
            return op(
                "setSheetView",
                json!({ "sheet": target.sheet, "gridColorId": color }),
                false,
                "Gridline Color",
            );
        }
        "sheet.delete" => {
            return op(
                "deleteSheet",
                json!({ "index": target.sheet }),
                true,
                "Delete Sheet",
            );
        }
        // Home > Format > AutoFit Row Height: every row the selection touches, fitted in one undo step.
        "format.autofit-rows" => {
            let Some(range) = parse_range(&target.range) else {
                return MappedCommand::Refused(EditError::refused(
                    "autofit_bad_selection",
                    format!("`{}` is not a cell range", target.range),
                ));
            };
            return op(
                "autoFitRowHeight",
                json!({
                    "sheet": target.sheet,
                    "spans": [[range.start.row.min(range.end.row), range.start.row.max(range.end.row)]],
                }),
                false,
                "AutoFit Row Height",
            );
        }
        "cells.insert-rows"
        | "cells.delete-rows"
        | "cells.insert-columns"
        | "cells.delete-columns" => {
            return shift_op(id, target);
        }
        "data.filter" => {
            return op(
                "toggleAutoFilter",
                json!({
                    "sheet": target.sheet,
                    "row": target.row,
                    "col": target.col,
                    "range": target.range,
                }),
                false,
                "Filter",
            );
        }
        // The cell context menu's "Filter by Selected Cell's Value" (no ribbon button): switches the filter on
        // when it is off, then filters the cursor's column to the cursor cell's text, as one undo step.
        "data.filter-cell-value" => {
            return op(
                "filterByCellValue",
                json!({
                    "sheet": target.sheet,
                    "row": target.row,
                    "col": target.col,
                    "range": target.range,
                }),
                false,
                "Filter by Selected Cell's Value",
            );
        }
        "data.filter-clear" => {
            return op(
                "clearAutoFilter",
                json!({ "sheet": target.sheet, "row": target.row, "col": target.col }),
                false,
                "Clear Filter",
            );
        }
        "data.filter-reapply" => {
            return op(
                "reapplyAutoFilter",
                json!({ "sheet": target.sheet, "row": target.row, "col": target.col }),
                false,
                "Reapply Filter",
            );
        }
        "data.sort-asc" => {
            return op(
                "sortRange",
                json!({
                    "sheet": target.sheet,
                    "row": target.row,
                    "col": target.col,
                    "range": target.range,
                    "ascending": true,
                }),
                false,
                "Sort",
            );
        }
        // The Custom Sort dialog (loader) builds `levels` itself; invoked without it (a host calling the
        // command id directly) it sorts the cursor column A to Z, the dialog's default first level.
        "data.sort-custom" => {
            return op(
                "sortRange",
                json!({
                    "sheet": target.sheet,
                    "row": target.row,
                    "col": target.col,
                    "range": target.range,
                    "ascending": true,
                }),
                false,
                "Sort",
            );
        }
        "data.sort-desc" => {
            return op(
                "sortRange",
                json!({
                    "sheet": target.sheet,
                    "row": target.row,
                    "col": target.col,
                    "range": target.range,
                    "ascending": false,
                }),
                false,
                "Sort",
            );
        }
        "cells.insert-shift-down"
        | "cells.insert-shift-right"
        | "cells.delete-shift-up"
        | "cells.delete-shift-left" => {
            return shift_cells_op(id, target);
        }
        "home.fill-down" | "home.fill-up" | "home.fill-right" | "home.fill-left" => {
            return fill_op(id, target);
        }
        // Series needs the dialog's answers (rows or columns, type, step, stop): the host opens the dialog and sends
        // `fillSeries` with them. Reaching here without them is refused, not guessed at.
        "home.fill-series" => {
            return MappedCommand::Refused(EditError::refused(
                "fill_series_needs_options",
                "Series needs its options: send fillSeries with axis, type, step and stop",
            ));
        }
        "data.group" | "data.ungroup" | "data.show-detail" | "data.hide-detail" => {
            return outline_op(id, target, host);
        }
        "data.clear-outline" => {
            return outline_clear(target);
        }
        "data.flash-fill" => {
            return op(
                "flashFill",
                json!({ "sheet": target.sheet, "row": target.row, "col": target.col }),
                false,
                "Flash Fill",
            );
        }
        "data.text-to-columns"
        | "data.remove-duplicates"
        | "data.subtotal"
        | "data.goal-seek"
        | "data.data-table" => {
            return MappedCommand::Refused(EditError::refused(
                "data_tool_needs_options",
                "This command needs its options: send textToColumns, removeDuplicates, subtotal or createDataTable with them",
            ));
        }
        "review.protect-sheet" => {
            return MappedCommand::Refused(EditError::refused(
                "protect_sheet_needs_options",
                "This command needs its options: send protectSheet with them",
            ));
        }
        "home.autosum"
        | "home.autosum-average"
        | "home.autosum-count"
        | "home.autosum-max"
        | "home.autosum-min" => {
            return super::autosum::autosum_op(id, target, host);
        }
        _ => {}
    }

    // `home.cf-rule:<json>`: a value-based highlight rule from the dialog (kind, values, style).
    if let Some(rule) = id.strip_prefix("home.cf-rule:") {
        return match serde_json::from_str::<Value>(rule) {
            Ok(rule) => op(
                "addConditionalFormat",
                json!({ "sheet": target.sheet, "range": cf_range(target), "rule": rule }),
                false,
                "Conditional Formatting",
            ),
            Err(_) => MappedCommand::Unmapped,
        };
    }

    match id {
        "home.cf-clear-selection" => {
            return op(
                "clearConditionalFormats",
                json!({ "sheet": target.sheet, "range": cf_range(target) }),
                false,
                "Clear Rules",
            );
        }
        "home.cf-clear-sheet" => {
            return op(
                "clearConditionalFormats",
                json!({ "sheet": target.sheet }),
                false,
                "Clear Rules",
            );
        }
        _ if CF_PRESET_COMMANDS.contains(&id) => {
            return op(
                "addConditionalFormat",
                json!({
                    "sheet": target.sheet,
                    "range": cf_range(target),
                    "preset": &id["home.cf-".len()..],
                }),
                false,
                "Conditional Formatting",
            );
        }
        _ => {}
    }

    // `home.border-<preset>`: Excel's Borders menu. The session adds the pen colour (`color`).
    if let (true, Some(preset)) = (
        BORDER_COMMANDS.contains(&id),
        id.strip_prefix("home.border-"),
    ) {
        let preset = if preset == "thick-box" {
            "thick-outside"
        } else {
            preset
        };
        let ranges: Vec<String> = std::iter::once(style_range(target))
            .chain(target.extra_ranges.iter().cloned())
            .collect();
        return op(
            "applyBorders",
            json!({
                "sheet": target.sheet,
                "ranges": ranges,
                "preset": preset,
            }),
            false,
            "Borders",
        );
    }

    if let Some((command, value)) = super::color_pick::split_color_id(id) {
        return match super::color_pick::color_choice_patch(command, value) {
            Ok(patch) => op(
                "applyStyle",
                json!({
                    "sheet": target.sheet,
                    "range": style_range(target),
                    "patch": patch,
                }),
                false,
                if command == super::color_pick::FILL_COLOR {
                    "Fill Color"
                } else {
                    "Font Color"
                },
            ),
            Err(message) => MappedCommand::Refused(EditError::Other { message }),
        };
    }

    // Home's Font and Font Size boxes: the value rides in the id; a refused one changes nothing.
    if let Some((command, value)) = super::font_pick::split_font_id(id) {
        let label = match command {
            "home.font-name" => "Font",
            "home.font-size" => "Font Size",
            other => {
                return MappedCommand::Refused(EditError::Other {
                    message: format!("{other} is not a font command"),
                })
            }
        };
        return match super::font_pick::font_choice_patch(command, value) {
            Ok(patch) => op(
                "applyStyle",
                json!({
                    "sheet": target.sheet,
                    "range": style_range(target),
                    "patch": patch,
                }),
                false,
                label,
            ),
            Err(refusal) => MappedCommand::Refused(refusal),
        };
    }

    match id {
        _ if id.starts_with(FORMAT_APPLY_PREFIX) => {
            let mut spec: Value = match serde_json::from_str(&id[FORMAT_APPLY_PREFIX.len()..]) {
                Ok(v @ Value::Object(_)) => v,
                Ok(_) => {
                    return MappedCommand::Refused(EditError::Other {
                        message: "format.apply needs a JSON object".into(),
                    })
                }
                Err(e) => {
                    return MappedCommand::Refused(EditError::Other {
                        message: format!("format.apply payload is not valid JSON: {e}"),
                    })
                }
            };
            let merge = spec.as_object_mut().and_then(|o| o.remove("merge"));
            let confirmed = spec.as_object_mut().and_then(|o| o.remove("confirm"));
            // The Border tab is positional (outline and inside edges), so it is not part of the uniform `patch`.
            let border = spec.as_object_mut().and_then(|o| o.remove("border"));
            let mut args = json!({
                "sheet": target.sheet,
                "range": style_range(target),
                "patch": spec,
            });
            if let Some(m) = &merge {
                args["merge"] = m.clone();
            }
            if let Some(c) = confirmed {
                args["confirm"] = c;
            }
            if let Some(b) = border {
                args["border"] = b;
            }
            return op("formatCells", args, merge.is_some(), "Format Cells");
        }
        "home.merge-center" => {
            return op(
                "mergeCells",
                json!({
                    "sheet": target.sheet,
                    "range": style_range(target),
                    "mode": "merge-center",
                    "confirm": confirm,
                }),
                true,
                "Merge & Center",
            );
        }
        "home.merge-across" => {
            return op(
                "mergeCells",
                json!({
                    "sheet": target.sheet,
                    "range": style_range(target),
                    "mode": "merge-across",
                    "confirm": confirm,
                }),
                true,
                "Merge Across",
            );
        }
        "home.merge-cells" => {
            return op(
                "mergeCells",
                json!({
                    "sheet": target.sheet,
                    "range": style_range(target),
                    "mode": "merge",
                    "confirm": confirm,
                }),
                true,
                "Merge Cells",
            );
        }
        "home.unmerge" => {
            return op(
                "unmerge",
                json!({
                    "sheet": target.sheet,
                    "range": style_range(target),
                }),
                true,
                "Unmerge Cells",
            );
        }
        _ => {}
    }

    let Some(patch) = style_patch(id, target, host) else {
        return MappedCommand::Unmapped;
    };
    op(
        "applyStyle",
        json!({
            "sheet": target.sheet,
            "range": style_range(target),
            "patch": patch,
        }),
        false,
        super::undo_names::style_command_label(id),
    )
}

/// Fill Down / Up / Right / Left (Ctrl+D, Ctrl+R): copy the selection's first line (last for Up / Left)
/// over the rest, formulas translated; a one-line selection copies from the neighbouring line.
/// Unlike the fill handle this never extends a series.
fn fill_op(id: &str, target: &SelectionTarget) -> MappedCommand {
    let a = CellAddress {
        row: target.row,
        col: target.col,
    };
    let r = parse_range(&target.range).unwrap_or(crate::model::CellRange { start: a, end: a });
    let (r0, r1, c0, c1) = (r.start.row, r.end.row, r.start.col, r.end.col);
    let (direction, src, count) = match id {
        "home.fill-down" if r1 > r0 => ("down", (r0, c0, r0, c1), r1 - r0),
        "home.fill-down" if r0 > 0 => ("down", (r0 - 1, c0, r0 - 1, c1), 1),
        "home.fill-up" if r1 > r0 => ("up", (r1, c0, r1, c1), r1 - r0),
        "home.fill-up" if r0 < MAX_ROW => ("up", (r0 + 1, c0, r0 + 1, c1), 1),
        "home.fill-right" if c1 > c0 => ("right", (r0, c0, r1, c0), c1 - c0),
        "home.fill-right" if c0 > 0 => ("right", (r0, c0 - 1, r1, c0 - 1), 1),
        "home.fill-left" if c1 > c0 => ("left", (r0, c1, r1, c1), c1 - c0),
        "home.fill-left" if c0 < MAX_COL => ("left", (r0, c0 + 1, r1, c0 + 1), 1),
        // A single cell on the edge the fill copies from has no neighbouring line to copy: nothing is filled.
        "home.fill-down" | "home.fill-up" | "home.fill-right" | "home.fill-left" => {
            return MappedCommand::Refused(EditError::refused(
                "fill_nothing",
                "There is nothing to fill: select more than one cell, or a cell next to the cells to copy",
            ));
        }
        _ => return MappedCommand::Unmapped,
    };
    let addr = |row, col| format_address(&CellAddress { row, col });
    let range = format!("{}:{}", addr(src.0, src.1), addr(src.2, src.3));
    op(
        "fillRange",
        json!({
            "sheet": target.sheet,
            "range": range,
            "direction": direction,
            "count": count,
            "mode": "copy",
        }),
        false,
        "Fill",
    )
}

/// Insert or delete the rows/columns the selection spans (Excel: Insert/Delete Sheet Rows/Columns).
/// Insert puts as many blank lines before the first selected one as the selection covers.
fn shift_op(id: &str, target: &SelectionTarget) -> MappedCommand {
    let range = parse_range(&target.range).unwrap_or_else(|| {
        let a = CellAddress {
            row: target.row,
            col: target.col,
        };
        crate::model::CellRange { start: a, end: a }
    });
    let (rows, insert) = (id.ends_with("rows"), id.starts_with("cells.insert"));
    let (at, count) = if rows {
        (
            range.start.row,
            range.end.row.saturating_sub(range.start.row) + 1,
        )
    } else {
        (
            range.start.col,
            range.end.col.saturating_sub(range.start.col) + 1,
        )
    };
    let (cmd, label) = match (rows, insert) {
        (true, true) => ("insertRows", "Insert Rows"),
        (true, false) => ("deleteRows", "Delete Rows"),
        (false, true) => ("insertColumns", "Insert Columns"),
        (false, false) => ("deleteColumns", "Delete Columns"),
    };
    op(
        cmd,
        json!({ "sheet": target.sheet, "at": at, "count": count }),
        true,
        label,
    )
}

/// Insert or delete the selected cells and shift their neighbours (Excel's Insert / Delete dialog on a
/// cell range). The id names the direction: `cells.insert-shift-down`, `cells.delete-shift-left`, ...
fn shift_cells_op(id: &str, target: &SelectionTarget) -> MappedCommand {
    let (cmd, label) = if id.starts_with("cells.insert") {
        ("insertCells", "Insert Cells")
    } else {
        ("deleteCells", "Delete Cells")
    };
    let shift = id.rsplit('-').next().unwrap_or_default();
    op(
        cmd,
        json!({ "sheet": target.sheet, "range": target.range, "shift": shift }),
        true,
        label,
    )
}

/// The selection as a range; a selection that is not one is refused, never replaced by the active cell.
fn selected_range(target: &SelectionTarget) -> Result<crate::model::CellRange, EditError> {
    parse_range(&target.range).ok_or_else(|| EditError::Other {
        message: format!("`{}` is not a cell range", target.range),
    })
}

/// The first and last row (or column) the selection spans.
fn span(range: &crate::model::CellRange, rows: bool) -> (u32, u32) {
    if rows {
        (range.start.row, range.end.row)
    } else {
        (range.start.col, range.end.col)
    }
}

fn too_many_rows(count: u32) -> EditError {
    EditError::refused(
        "too_many_rows",
        format!(
            "{count} rows are too many for one command: select at most {MAX_ROWS_PER_COMMAND} rows"
        ),
    )
}

/// Data > Group, Ungroup, Show Detail and Hide Detail over the selection.
fn outline_op(id: &str, target: &SelectionTarget, host: &XlsxHost) -> MappedCommand {
    let range = match selected_range(target) {
        Ok(r) => r,
        Err(e) => return MappedCommand::Refused(e),
    };
    let sheet = match host.sheet(target.sheet) {
        Ok(s) => s,
        Err(message) => return MappedCommand::Refused(EditError::Other { message }),
    };
    let Some((mut args, label)) =
        crate::edit::outline::command_args(sheet, id, span(&range, true), span(&range, false))
    else {
        return MappedCommand::Unmapped;
    };
    args["sheet"] = json!(target.sheet);
    op("setOutline", args, false, label)
}

/// Clear Outline takes every level off the sheet's rows and columns.
fn outline_clear(target: &SelectionTarget) -> MappedCommand {
    op(
        "setOutline",
        json!({ "sheet": target.sheet, "axis": "both", "action": "clear" }),
        false,
        "Clear Outline",
    )
}

/// Hide Rows / Columns (Ctrl+9, Ctrl+0) hides every row or column the selection touches. Unhide (Ctrl+Shift+9) shows
/// the hidden ones inside the selection, and does nothing when none is, as Excel does.
fn hide_op(id: &str, target: &SelectionTarget, host: &XlsxHost) -> MappedCommand {
    let rows = id.ends_with("rows");
    let hide = id.starts_with("format.hide");
    let range = match selected_range(target) {
        Ok(r) => r,
        Err(e) => return MappedCommand::Refused(e),
    };
    let (first, last) = span(&range, rows);
    let indices: Vec<u32> = if hide {
        let count = last - first + 1;
        if rows && count > MAX_ROWS_PER_COMMAND {
            return MappedCommand::Refused(too_many_rows(count));
        }
        (first..=last).collect()
    } else {
        let sheet = match host.sheet(target.sheet) {
            Ok(s) => s,
            Err(message) => return MappedCommand::Refused(EditError::Other { message }),
        };
        let mut found: Vec<u32> = if rows {
            sheet
                .row_info
                .iter()
                .filter(|(r, info)| (first..=last).contains(r) && info.hidden == Some(true))
                .map(|(r, _)| *r)
                .collect()
        } else {
            sheet
                .columns
                .iter()
                .filter(|c| c.hidden == Some(true))
                .flat_map(|c| c.min.max(first)..=c.max.min(last))
                .collect()
        };
        found.sort_unstable();
        found.dedup();
        found
    };
    if indices.is_empty() {
        return MappedCommand::Unmapped;
    }
    let axis = if rows { "row" } else { "col" };
    let label = match (hide, rows) {
        (true, true) => "Hide Rows",
        (true, false) => "Hide Columns",
        (false, true) => "Unhide Rows",
        (false, false) => "Unhide Columns",
    };
    op(
        "setHidden",
        json!({ "sheet": target.sheet, "axis": axis, "indices": indices, "hidden": hide }),
        false,
        label,
    )
}

/// The dialogs' answers: Row Height and Column Width size the selection's rows or columns (0 hides them), Default
/// Width sets the sheet's standard column width.
fn size_op(id: &str, target: &SelectionTarget) -> MappedCommand {
    let (prefix, code, limit, noun, label) = if id.starts_with(ROW_HEIGHT_PREFIX) {
        (
            ROW_HEIGHT_PREFIX,
            "row_height_invalid",
            MAX_ROW_HEIGHT_PT,
            "Row height",
            "Row Height",
        )
    } else if id.starts_with(COLUMN_WIDTH_PREFIX) {
        (
            COLUMN_WIDTH_PREFIX,
            "column_width_invalid",
            MAX_COLUMN_CHARS,
            "Column width",
            "Column Width",
        )
    } else {
        (
            DEFAULT_WIDTH_PREFIX,
            "default_width_invalid",
            MAX_COLUMN_CHARS,
            "Standard column width",
            "Default Width",
        )
    };
    let default_width = prefix == DEFAULT_WIDTH_PREFIX;
    let low = if default_width { "above 0" } else { "from 0" };
    let value = match id[prefix.len()..].trim().parse::<f64>() {
        Ok(v) if v.is_finite() && v >= 0.0 && v <= limit && (!default_width || v > 0.0) => v,
        _ => {
            return MappedCommand::Refused(EditError::refused(
                code,
                format!("{noun} must be a number {low} and up to {limit}."),
            ))
        }
    };
    if default_width {
        return op(
            "setDefaultColumnWidth",
            json!({ "sheet": target.sheet, "width": value }),
            false,
            label,
        );
    }
    let range = match selected_range(target) {
        Ok(r) => r,
        Err(e) => return MappedCommand::Refused(e),
    };
    if prefix == COLUMN_WIDTH_PREFIX {
        let (first, last) = span(&range, false);
        let width = crate::view::units::characters_to_column_width(
            value,
            crate::view::units::DEFAULT_MAX_DIGIT_WIDTH,
        );
        return op(
            "setColumnWidth",
            json!({ "sheet": target.sheet, "cols": (first..=last).collect::<Vec<u32>>(), "width": width }),
            false,
            label,
        );
    }
    let (first, last) = span(&range, true);
    let count = last - first + 1;
    if count > MAX_ROWS_PER_COMMAND {
        return MappedCommand::Refused(too_many_rows(count));
    }
    op(
        "setRowHeight",
        json!({ "sheet": target.sheet, "rows": (first..=last).collect::<Vec<u32>>(), "height": value }),
        false,
        label,
    )
}

/// Sheet-bar ops by name: the add, rename, move, duplicate, hide/unhide, colour and delete edits.
fn sheet_do(spec: &str) -> MappedCommand {
    let Ok(Value::Object(mut args)) = serde_json::from_str::<Value>(spec) else {
        return MappedCommand::Unmapped;
    };
    let name = args.remove("op");
    let (id, label) = match name.as_ref().and_then(Value::as_str) {
        Some("addSheet") => ("addSheet", "Insert Sheet"),
        Some("renameSheet") => ("renameSheet", "Rename Sheet"),
        Some("moveSheet") => ("moveSheet", "Move Sheet"),
        Some("duplicateSheet") => ("duplicateSheet", "Duplicate Sheet"),
        Some("setSheetState") => ("setSheetState", "Hide or Unhide Sheet"),
        Some("setTabColor") => ("setTabColor", "Tab Color"),
        Some("deleteSheet") => ("deleteSheet", "Delete Sheet"),
        _ => return MappedCommand::Unmapped,
    };
    op(id, Value::Object(args), true, label)
}

/// The Page Layout tab's commands. A value is parsed only far enough to be a number or a name; the op checks its range,
/// so a bad one is refused in one place with Excel's limits.
fn page_op(id: &str, target: &SelectionTarget, host: &XlsxHost) -> MappedCommand {
    use crate::page_layout::{refused, PRINT_AREA};
    let sheet = target.sheet;
    let set = |key: &str, value: Value, label: &'static str| {
        op(
            "setPageLayout",
            json!({ "sheet": sheet, key: value }),
            false,
            label,
        )
    };
    let (name, arg) = match id.split_once(':') {
        Some((name, arg)) => (name, Some(arg)),
        None => (id, None),
    };
    let number = |text: &str, code: &'static str, what: &str| -> Result<u32, MappedCommand> {
        text.trim()
            .trim_end_matches('%')
            .parse::<u32>()
            .map_err(|_| {
                MappedCommand::Refused(refused(
                    code,
                    format!("{what} must be a whole number, not `{text}`."),
                ))
            })
    };
    let layout = host.sheet(sheet).map(|s| &s.page_layout);
    match (name, arg) {
        ("page.margins", Some(m)) => set("margins", json!(m), "Margins"),
        ("page.orientation", Some(o)) => set("orientation", json!(o), "Orientation"),
        ("page.size", Some(n)) => match number(n, "page_size_invalid", "Paper size") {
            Ok(n) => set("paperSize", json!(n), "Paper Size"),
            Err(refusal) => refusal,
        },
        ("page.fit-width", Some(n)) => match number(n, "page_fit_invalid", "Pages wide") {
            Ok(n) => set("fitWidth", json!(n), "Fit to Width"),
            Err(refusal) => refusal,
        },
        ("page.fit-height", Some(n)) => match number(n, "page_fit_invalid", "Pages tall") {
            Ok(n) => set("fitHeight", json!(n), "Fit to Height"),
            Err(refusal) => refusal,
        },
        ("page.scale", Some(n)) => match number(n, "page_scale_invalid", "Scale") {
            Ok(n) => set("scale", json!(n), "Scale"),
            Err(refusal) => refusal,
        },
        ("page.gridlines-print" | "page.headings-print", None) => {
            let grid = name == "page.gridlines-print";
            let now = layout
                .ok()
                .and_then(|l| if grid { l.grid_lines() } else { l.headings() });
            match now {
                Some(now) if grid => set("gridLinesPrint", json!(!now), "Print Gridlines"),
                Some(now) => set("headingsPrint", json!(!now), "Print Headings"),
                None => MappedCommand::Refused(refused(
                    "page_layout_unreadable",
                    "The sheet's print options cannot be read, so they cannot be changed.",
                )),
            }
        }
        ("page.print-area-set", None) => {
            if !target.extra_ranges.is_empty() {
                return MappedCommand::Refused(refused(
                    "print_area_invalid",
                    "A print area is one range; select a single range of cells.",
                ));
            }
            op(
                "setPrintArea",
                json!({ "sheet": sheet, "range": target.range }),
                false,
                "Set Print Area",
            )
        }
        ("page.print-area-clear", None) => {
            let has = host
                .workbook
                .defined_names
                .iter()
                .any(|n| n.name == PRINT_AREA && n.local_sheet == Some(sheet));
            if !has {
                return MappedCommand::Unmapped;
            }
            op(
                "setPrintArea",
                json!({ "sheet": sheet, "range": Value::Null }),
                false,
                "Clear Print Area",
            )
        }
        ("page.print-titles", Some(rows)) => {
            let rows = if rows.trim().is_empty() {
                Value::Null
            } else {
                json!(rows)
            };
            op(
                "setPrintTitles",
                json!({ "sheet": sheet, "rows": rows }),
                false,
                "Print Titles",
            )
        }
        // The dialog's one command for both fields: `{"rows": "$1:$2", "cols": "$A:$A"}`, an empty text clearing that field.
        ("page.print-titles-set", Some(json_text)) => {
            let usage = |why: String| {
                MappedCommand::Refused(refused(
                    "print_titles_invalid",
                    format!("page.print-titles-set takes {{\"rows\": text, \"cols\": text}}: {why}"),
                ))
            };
            let fields = match serde_json::from_str::<Value>(json_text) {
                Ok(fields) => fields,
                Err(e) => return usage(e.to_string()),
            };
            let mut out = serde_json::Map::new();
            out.insert("sheet".into(), json!(sheet));
            for key in ["rows", "cols"] {
                match fields.get(key) {
                    Some(Value::String(s)) if s.trim().is_empty() => {
                        out.insert(key.into(), Value::Null);
                    }
                    Some(Value::String(s)) => {
                        out.insert(key.into(), json!(s));
                    }
                    _ => return usage(format!("`{key}` is missing or not text")),
                }
            }
            op("setPrintTitles", Value::Object(out), false, "Print Titles")
        }
        ("page.print-titles-dialog", None) => MappedCommand::Refused(refused(
            "page_layout_invalid",
            "Print Titles needs its dialog, which this page did not load; use page.print-titles:<rows>.",
        )),
        _ => MappedCommand::Refused(refused(
            "page_layout_invalid",
            format!("`{id}` is not a Page Layout command."),
        )),
    }
}

fn op(id: &'static str, args: Value, structure: bool, label: &'static str) -> MappedCommand {
    MappedCommand::Op {
        id,
        args,
        structure,
        label,
    }
}

/// Home toggles that read as pressed for the active cell, from the same style the
/// commands in [`style_patch`] flip, so a pressed button always means a second click clears it.
pub fn pressed_commands(target: &SelectionTarget, host: &XlsxHost) -> Vec<&'static str> {
    let style_id = host.sheet(target.sheet).ok().and_then(|sheet| {
        sheet
            .cells
            .iter()
            .find(|c| c.row == target.row && c.col == target.col)
            .and_then(|c| c.style_id)
    });
    let style = style_at(&host.workbook.styles, style_id);
    let font = &style.font;
    let align = style.alignment.as_ref();
    let horizontal = align.and_then(|a| a.horizontal.as_deref());
    // Excel's default vertical alignment is bottom.
    let vertical = align
        .and_then(|a| a.vertical.as_deref())
        .unwrap_or("bottom");
    let mut on = Vec::new();
    if font.bold == Some(true) {
        on.push("home.bold");
    }
    if font.italic == Some(true) {
        on.push("home.italic");
    }
    if font.underline.as_deref() == Some("single") {
        on.push("home.underline");
    }
    if font.strike == Some(true) {
        on.push("home.strikethrough");
    }
    match horizontal {
        Some("left") => on.push("home.align-left"),
        Some("center") => on.push("home.align-center"),
        Some("right") => on.push("home.align-right"),
        _ => {}
    }
    match vertical {
        "top" => on.push("home.align-top"),
        "center" => on.push("home.align-middle"),
        "bottom" => on.push("home.align-bottom"),
        _ => {}
    }
    if align.and_then(|a| a.wrap_text) == Some(true) {
        on.push("home.wrap-text");
    }
    if style.protection.as_ref().and_then(|p| p.locked) != Some(false) {
        on.push("format.lock-cell");
    }
    on
}

/// The angle a `home.orientation=<angle>` command names (Home > Orientation).
pub fn orientation_pick(id: &str) -> Option<&str> {
    match id.split_once('=')? {
        ("home.orientation", pick) => Some(pick),
        _ => None,
    }
}

/// The `textRotation` a pick of the Orientation menu stores: 0 to 90 turns up, 91 to 180 down (90 plus the degrees), 255
/// stacks the letters.
fn orientation(pick: &str) -> Option<f64> {
    Some(match pick {
        "counterclockwise" => 45.0,
        "clockwise" => 135.0,
        "vertical" => 255.0,
        "up" => 90.0,
        "down" => 180.0,
        _ => return None,
    })
}

fn style_patch(id: &str, target: &SelectionTarget, host: &XlsxHost) -> Option<Value> {
    let style_id = host.sheet(target.sheet).ok().and_then(|sheet| {
        sheet
            .cells
            .iter()
            .find(|c| c.row == target.row && c.col == target.col)
            .and_then(|c| c.style_id)
    });
    let style = style_at(&host.workbook.styles, style_id);
    let font = &style.font;
    let align = style.alignment.as_ref();
    match id {
        "home.bold" => Some(font_toggle("bold", font.bold == Some(true), json!(true))),
        "home.italic" => Some(font_toggle(
            "italic",
            font.italic == Some(true),
            json!(true),
        )),
        "home.strikethrough" => Some(font_toggle(
            "strike",
            font.strike == Some(true),
            json!(true),
        )),
        "home.underline" => Some(font_toggle(
            "underline",
            font.underline.as_deref() == Some("single"),
            json!("single"),
        )),
        "home.underline-double" => Some(font_toggle(
            "underline",
            font.underline.as_deref() == Some("double"),
            json!("double"),
        )),
        "home.grow-font" => Some(json!({
            "font": { "size": step_font_size(font.size.unwrap_or(11.0), true) }
        })),
        "home.shrink-font" => Some(json!({
            "font": { "size": step_font_size(font.size.unwrap_or(11.0), false) }
        })),
        "home.align-left" => Some(halign(align.and_then(|a| a.horizontal.as_deref()), "left")),
        "home.align-center" => Some(halign(
            align.and_then(|a| a.horizontal.as_deref()),
            "center",
        )),
        "home.align-right" => Some(halign(align.and_then(|a| a.horizontal.as_deref()), "right")),
        "home.align-top" => Some(valign(align.and_then(|a| a.vertical.as_deref()), "top")),
        "home.align-middle" => Some(valign(align.and_then(|a| a.vertical.as_deref()), "center")),
        "home.align-bottom" => Some(valign(align.and_then(|a| a.vertical.as_deref()), "bottom")),
        // Each cell steps from its own indent (`indentBy`), so rows at several levels stay apart.
        "home.indent-increase" => Some(json!({ "alignment": { "indentBy": 1 } })),
        "home.indent-decrease" => Some(json!({ "alignment": { "indentBy": -1 } })),
        _ if orientation_pick(id).is_some() => {
            let turn = orientation_pick(id).and_then(orientation)?;
            let now = align.and_then(|a| a.text_rotation).unwrap_or(0.0);
            // Picking the angle the cell already has turns the text level again.
            let next = if now == turn {
                Value::Null
            } else {
                json!(turn)
            };
            Some(json!({ "alignment": { "textRotation": next } }))
        }
        // On a protected sheet the engine refuses it: the lock is what protects the cell.
        "format.lock-cell" => {
            let locked = style.protection.as_ref().and_then(|p| p.locked) != Some(false);
            Some(json!({ "protection": { "locked": !locked } }))
        }
        "home.wrap-text" => {
            let on = align.and_then(|a| a.wrap_text) == Some(true);
            Some(json!({
                "alignment": { "wrapText": if on { Value::Null } else { json!(true) } }
            }))
        }
        "home.percent" | "home.format-percent" => Some(num_fmt("0%")),
        // Increase / Decrease Decimal step the active cell's format; every cell of the selection gets that code.
        "home.decimal-increase" | "home.decimal-decrease" => {
            let (value, code) = super::number_dialog::active_cell(host, target);
            let delta = if id == "home.decimal-increase" { 1 } else { -1 };
            Some(num_fmt(&step_decimals(&code, delta, Some(&value))))
        }
        // The Format Cells dialog's OK: `applyStyle` refuses a code Excel cannot use.
        _ if id.starts_with(NUMBER_FORMAT_PREFIX) => {
            // Typed letters become literals, as in Excel's Custom box.
            Some(num_fmt(&crate::numfmt::choices::escape_literals(
                &id[NUMBER_FORMAT_PREFIX.len()..],
            )))
        }
        "home.comma" => Some(num_fmt(builtin(43))),
        "home.accounting" => Some(num_fmt(builtin(44))),
        "home.format-general" => Some(num_fmt("General")),
        "home.format-number" => Some(num_fmt("#,##0.00")),
        "home.format-currency" => Some(num_fmt(r##""$"#,##0.00_);\("$"#,##0.00\)"##)),
        "home.format-scientific" => Some(num_fmt("0.00E+00")),
        "home.format-date" => Some(num_fmt("d-mmm-yy")),
        "home.format-time" => Some(num_fmt("h:mm AM/PM")),
        // Number Format list: Long Date is the system long date Excel writes, Fraction is built-in 12, Text is 49.
        "home.format-long-date" => Some(num_fmt(r"[$-F800]dddd\,\ mmmm\ dd\,\ yyyy")),
        "home.format-fraction" => Some(num_fmt(builtin(12))),
        "home.format-text" => Some(num_fmt(builtin(49))),
        "home.border-bottom" => Some(json!({
            "border": { "bottom": { "style": "thin" } }
        })),
        "home.border-top" => Some(json!({
            "border": { "top": { "style": "thin" } }
        })),
        "home.border-left" => Some(json!({
            "border": { "left": { "style": "thin" } }
        })),
        "home.border-right" => Some(json!({
            "border": { "right": { "style": "thin" } }
        })),
        "home.border-none" => Some(json!({
            "border": { "top": null, "bottom": null, "left": null, "right": null }
        })),
        "home.border-all" => Some(json!({
            "border": {
                "top": { "style": "thin" },
                "bottom": { "style": "thin" },
                "left": { "style": "thin" },
                "right": { "style": "thin" }
            }
        })),
        "home.border-outside" => Some(json!({
            "border": {
                "top": { "style": "thin" },
                "bottom": { "style": "thin" },
                "left": { "style": "thin" },
                "right": { "style": "thin" }
            }
        })),
        "home.border-thick-box" => Some(json!({
            "border": {
                "top": { "style": "thick" },
                "bottom": { "style": "thick" },
                "left": { "style": "thick" },
                "right": { "style": "thick" }
            }
        })),
        _ => None,
    }
}

fn font_toggle(key: &str, on: bool, on_value: Value) -> Value {
    let mut font = serde_json::Map::new();
    font.insert(key.to_owned(), if on { Value::Null } else { on_value });
    json!({ "font": font })
}

fn halign(current: Option<&str>, value: &str) -> Value {
    let next = if current == Some(value) {
        Value::Null
    } else {
        Value::String(value.to_owned())
    };
    json!({ "alignment": { "horizontal": next } })
}

fn valign(current: Option<&str>, value: &str) -> Value {
    // Bottom is the default, so choosing it clears the stored vertical align.
    let next = if value == "bottom" || current == Some(value) {
        Value::Null
    } else {
        Value::String(value.to_owned())
    };
    json!({ "alignment": { "vertical": next } })
}

fn num_fmt(code: &str) -> Value {
    json!({ "numFmt": code })
}

fn builtin(id: u16) -> &'static str {
    BUILTIN_NUMBER_FORMATS
        .iter()
        .find(|(i, _)| *i == id)
        .map(|(_, code)| *code)
        .unwrap_or("General")
}

fn step_font_size(size: f64, grow: bool) -> f64 {
    if grow {
        FONT_SIZES
            .iter()
            .copied()
            .find(|s| *s > size + f64::EPSILON)
            .unwrap_or_else(|| (size + 10.0).min(409.0))
    } else {
        FONT_SIZES
            .iter()
            .rev()
            .copied()
            .find(|s| *s < size - f64::EPSILON)
            .unwrap_or_else(|| (size - 1.0).max(1.0))
    }
}

/// The whole selection: unlike cell styles, a rule covers a range without touching every cell.
fn cf_range(target: &SelectionTarget) -> String {
    match parse_range(&target.range) {
        Some(range) => crate::address::format_range(&range),
        None => format_address(&CellAddress {
            row: target.row,
            col: target.col,
        }),
    }
}

/// The range a format command writes. It is always the selection: a range the engine will not
/// format (too many cells) is refused by the op, never swapped for the active cell.
fn style_range(target: &SelectionTarget) -> String {
    target.range.clone()
}

#[cfg(test)]
mod tests {
    use super::CF_PRESET_COMMANDS;

    #[test]
    fn every_ribbon_cf_command_names_a_real_preset() {
        // Catches: a ribbon id listed here with no preset behind it, which would run an op that
        // errors, or a preset the ribbon can never reach.
        for id in CF_PRESET_COMMANDS {
            let preset = id.strip_prefix("home.cf-").expect("prefix");
            assert!(crate::cf::author::preset(preset).is_some(), "{id}");
        }
    }
}
