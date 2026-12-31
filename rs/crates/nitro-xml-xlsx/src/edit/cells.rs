// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/edit/cell-values.ts
// (writeInput, writeValue, clearContents) and src/core/xlsx/edit/format.ts
// (applyStyle / patchRangeWith) plus ensureCell/pruneCell/baseStyleId from
// src/core/xlsx/edit/context.ts; changes listed in PROVENANCE.md.
//! Cell value and style command runners for the shared edit registry (#66).

use std::any::Any;
use std::collections::HashMap;

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use crate::address::{parse_range, MAX_COL, MAX_ROW};
use crate::cf::author::{CfOp, Highlight};
use crate::formula_translate::translate_formula;
use crate::model::{ActiveWorksheet, CellRange, DumpCell, DumpCellValue};
use crate::numfmt::{parse_cell_input, CellValue, FormatOptions};
use crate::styles::style_at;

use super::format_lines::{is_whole_line, patch_lines, Boundary};
use super::host::XlsxHost;
use super::style_patch::{apply_style_patch, style_patch_from_value, StylePatch};

pub(super) fn host_mut(host: &mut dyn Any) -> Result<&mut XlsxHost, EditError> {
    host.downcast_mut::<XlsxHost>()
        .ok_or_else(|| EditError::Other {
            message: "expected XlsxHost".into(),
        })
}

/// Style a new cell inherits: row format, else column format.
pub fn base_style_id(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<u32> {
    if let Some(id) = sheet.row_info.get(&row).and_then(|info| info.style_id) {
        if id != 0 {
            return Some(id);
        }
    }
    sheet
        .columns
        .iter()
        .find(|c| col >= c.min && col <= c.max)
        .and_then(|c| c.style_id.filter(|id| *id != 0))
}

fn find_cell_index(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<usize> {
    sheet.find_cell_pos(row, col)
}

/// The style a cell shows: its own, else its row's or column's.
pub fn cell_style_id(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<u32> {
    get_cell(sheet, row, col)
        .map(|c| c.style_id)
        .unwrap_or_else(|| base_style_id(sheet, row, col))
}

pub(crate) fn get_cell(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<&DumpCell> {
    find_cell_index(sheet, row, col).map(|i| &sheet.cells[i])
}

/// Stored cell at a position, created (with inherited format) when missing.
pub fn ensure_cell(sheet: &mut ActiveWorksheet, row: u32, col: u32) -> &mut DumpCell {
    sheet.ensure_cell_pos();
    if let Some(i) = find_cell_index(sheet, row, col) {
        return &mut sheet.cells[i];
    }
    let style_id = base_style_id(sheet, row, col);
    sheet.push_cell(DumpCell {
        row,
        col,
        value: DumpCellValue::Null,
        type_tag: None,
        formula: None,
        style_id,
        ext: None,
    });
    let i = sheet.cells.len() - 1;
    &mut sheet.cells[i]
}

pub fn clear_contents(cell: &mut DumpCell) {
    cell.value = DumpCellValue::Null;
    cell.formula = None;
    cell.edit_ext(|e| {
        e.rich_text = None;
        e.array_range = None;
        e.dynamic_array = None;
        e.legacy_formula = None;
        e.spill_anchor = None;
    });
    cell.type_tag = None;
}

/// Drops a cell when it carries nothing worth keeping.
pub fn prune_cell(sheet: &mut ActiveWorksheet, row: u32, col: u32) {
    sheet.ensure_cell_pos();
    let Some(i) = find_cell_index(sheet, row, col) else {
        return;
    };
    let cell = &sheet.cells[i];
    // A blank cell with no style of its own still matters under a styled row or column: it shows
    // the default style where the cell would otherwise show the line's.
    let empty = matches!(cell.value, DumpCellValue::Null)
        && cell.formula.is_none()
        && cell.style_id.is_none()
        && cell.rich_text().is_none()
        && base_style_id(sheet, row, col).is_none();
    if empty {
        sheet.remove_cell_pos(i);
    }
}

fn cell_value_to_dump(value: &CellValue) -> DumpCellValue {
    match value {
        CellValue::Blank => DumpCellValue::Null,
        CellValue::Number(n) => DumpCellValue::Number(*n),
        CellValue::Text(s) => DumpCellValue::String(s.as_str().into()),
        CellValue::Bool(b) => DumpCellValue::Bool(*b),
        CellValue::Error(e) => DumpCellValue::Error(e.as_str().into()),
    }
}

fn json_to_cell_value(v: &Value) -> Result<CellValue, EditError> {
    match v {
        Value::Null => Ok(CellValue::Blank),
        Value::Bool(b) => Ok(CellValue::Bool(*b)),
        Value::Number(n) => Ok(CellValue::Number(n.as_f64().unwrap_or(0.0))),
        Value::String(s) => {
            if s.is_empty() {
                Ok(CellValue::Blank)
            } else {
                Ok(CellValue::Text(s.clone()))
            }
        }
        Value::Object(m) if m.contains_key("error") => Ok(CellValue::Error(
            m.get("error")
                .and_then(|x| x.as_str())
                .unwrap_or("#VALUE!")
                .to_owned(),
        )),
        other => Err(EditError::Other {
            message: format!("unsupported cell value: {other}"),
        }),
    }
}

pub(super) fn sheet_err(e: String) -> EditError {
    EditError::Other { message: e }
}

/// A PivotTable's cells are read-only: typing into one is refused with Excel's own message.
pub fn refuse_in_pivot(
    host: &XlsxHost,
    sheet_index: u32,
    row: u32,
    col: u32,
) -> Result<(), EditError> {
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    crate::pivot::refuse_pivot_cell(sheet, row, col)?;
    // One result of a What-If data table can't be typed over or cleared (the whole table can: `clear_data_tables`).
    if sheet.data_tables.iter().any(|t| t.contains(row, col)) {
        return Err(EditError::refused(
            "data_table_part",
            "Cannot change part of a data table.",
        ));
    }
    Ok(())
}

/// The block a `setCellBlock` clears, when every cell of it is empty text.
fn cleared_block(args: &Value) -> Option<CellRange> {
    let num = |k: &str| args.get(k).and_then(Value::as_u64).map(|n| n as u32);
    let (row, col) = (num("row")?, num("col")?);
    let rows = args.get("rows")?.as_array()?;
    let mut width = 0;
    for line in rows {
        let line = line.as_array()?;
        if line.iter().any(|c| c.as_str() != Some("")) {
            return None;
        }
        width = width.max(line.len() as u32);
    }
    (width > 0).then(|| CellRange {
        start: crate::model::CellAddress { row, col },
        end: crate::model::CellAddress {
            row: row + rows.len() as u32 - 1,
            col: col + width - 1,
        },
    })
}

/// Whether a `setCellBlock` clears a whole data table, which deletes it (Excel: select all its results, Delete).
pub(crate) fn clears_data_table(host: &XlsxHost, args: &Value) -> bool {
    let sheet = args.get("sheet").and_then(Value::as_u64).unwrap_or(0) as u32;
    host.sheet(sheet)
        .ok()
        .filter(|s| !s.data_tables.is_empty())
        .zip(cleared_block(args))
        .is_some_and(|(s, block)| s.data_tables.iter().any(|t| covers(&block, &t.range)))
}

fn covers(outer: &CellRange, inner: &CellRange) -> bool {
    outer.start.row <= inner.start.row
        && outer.start.col <= inner.start.col
        && outer.end.row >= inner.end.row
        && outer.end.col >= inner.end.col
}

fn drop_cleared_data_tables(
    host: &mut XlsxHost,
    sheet: u32,
    args: &Value,
) -> Result<(), EditError> {
    if !clears_data_table(host, args) {
        return Ok(());
    }
    if let Some(block) = cleared_block(args) {
        let ws = host.sheet_mut(sheet).map_err(sheet_err)?;
        ws.data_tables.retain(|t| !covers(&block, &t.range));
        host.dirty_sheets.insert(sheet);
    }
    Ok(())
}

/// Excel (en-US) shows a typed year-first date (`2026-03-12`) as a short date, `3/12/2026`, not as typed.
/// The input parser keeps the reference engine's `yyyy-mm-dd` (the differential corpus pins it), so the
/// entry applies the format Excel gives.
fn entry_date_format(num_fmt: String) -> String {
    match num_fmt.strip_prefix("yyyy-mm-dd") {
        Some(rest) => format!("m/d/yyyy{rest}"),
        None => num_fmt,
    }
}

/// Writes typed text into a cell without opening an undo step.
pub fn write_input(
    host: &mut XlsxHost,
    sheet_index: u32,
    row: u32,
    col: u32,
    text: &str,
) -> Result<(), EditError> {
    refuse_in_pivot(host, sheet_index, row, col)?;
    host.mark_touched(sheet_index, row, col);
    let date1904 = host.workbook.date1904;
    let format = {
        let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
        let existing = get_cell(sheet, row, col);
        let style_id = existing
            .and_then(|c| c.style_id)
            .or_else(|| base_style_id(sheet, row, col));
        style_at(&host.workbook.styles, style_id).num_fmt.clone()
    };

    if text.is_empty() {
        {
            let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
            if let Some(i) = find_cell_index(sheet, row, col) {
                clear_contents(&mut sheet.cells[i]);
            }
            prune_cell(sheet, row, col);
        }
        host.note_value_edit(sheet_index, row, col);
        return Ok(());
    }

    {
        let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
        let cell = ensure_cell(sheet, row, col);
        clear_contents(cell);
        if format == "@" {
            // The apostrophe that marks text is a mark here too, as in Excel, not a character of the cell.
            let text = text.strip_prefix('\'').unwrap_or(text);
            cell.value = DumpCellValue::String(text.into());
        }
    }
    if format == "@" {
        host.note_value_edit(sheet_index, row, col);
        return Ok(());
    }

    let parsed = parse_cell_input(
        text,
        &FormatOptions {
            date1904,
            ..FormatOptions::default()
        },
    );

    // `[@Price]` names a column of the table the cell is in; a file has to spell the table and the row out.
    let formula = parsed.formula.map(|typed| {
        let home = host
            .sheet(sheet_index)
            .ok()
            .and_then(|sheet| crate::table::table_at(sheet, row, col))
            .map(|t| t.display_name.as_str());
        super::table_refs::canonical(&typed, home).unwrap_or(typed)
    });
    let num_fmt_patch = parsed
        .num_fmt
        .map(entry_date_format)
        .filter(|_| format == "General");
    {
        let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
        let cell = ensure_cell(sheet, row, col);
        if let Some(formula) = formula {
            cell.formula = Some(formula);
            cell.value = DumpCellValue::Null;
        } else {
            cell.value = cell_value_to_dump(&parsed.value);
        }
    }

    if let Some(num_fmt) = num_fmt_patch {
        let style_id = {
            let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
            get_cell(sheet, row, col).and_then(|c| c.style_id)
        };
        let patch = StylePatch {
            num_fmt: Some(num_fmt),
            ..StylePatch::default()
        };
        let next = apply_style_patch(
            &mut host.workbook.styles,
            &mut host.style_cache,
            style_id,
            &patch,
        );
        let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
        let cell = ensure_cell(sheet, row, col);
        set_style_id(cell, next);
        prune_cell(sheet, row, col);
        host.styles_dirty = true;
    }
    host.note_value_edit(sheet_index, row, col);
    Ok(())
}

/// The cells of a `setCellBlock`: `rows` of input texts from (`row`, `col`); formulas copied from `origin` move by the offset.
fn write_block(
    h: &mut XlsxHost,
    sheet: u32,
    row: u32,
    col: u32,
    rows: &[serde_json::Value],
    origin: Option<(u64, u64)>,
) -> Result<(), EditError> {
    for (dr, line) in rows.iter().enumerate() {
        let cells = line.as_array().ok_or_else(|| EditError::Other {
            message: "setCellBlock rows must be arrays".into(),
        })?;
        for (dc, cell) in cells.iter().enumerate() {
            let text = cell.as_str().ok_or_else(|| EditError::Other {
                message: "setCellBlock cells must be strings".into(),
            })?;
            let (r, c) = (row + dr as u32, col + dc as u32);
            if r > MAX_ROW || c > MAX_COL {
                continue;
            }
            match origin {
                Some((from_r, from_c)) if text.starts_with('=') => {
                    let moved = translate_formula(
                        text,
                        r as i32 - (from_r as i32 + dr as i32),
                        c as i32 - (from_c as i32 + dc as i32),
                    );
                    write_input(h, sheet, r, c, &moved)?;
                }
                _ => write_input(h, sheet, r, c, text)?,
            }
        }
    }
    Ok(())
}

/// Writes a value into a cell (no parsing) without opening an undo step.
pub fn write_value(
    host: &mut XlsxHost,
    sheet_index: u32,
    row: u32,
    col: u32,
    value: &CellValue,
) -> Result<(), EditError> {
    refuse_in_pivot(host, sheet_index, row, col)?;
    host.mark_touched(sheet_index, row, col);
    {
        let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
        let clear = matches!(value, CellValue::Blank)
            || matches!(value, CellValue::Text(s) if s.is_empty());
        if clear {
            if let Some(i) = find_cell_index(sheet, row, col) {
                clear_contents(&mut sheet.cells[i]);
            }
            prune_cell(sheet, row, col);
        } else {
            let cell = ensure_cell(sheet, row, col);
            clear_contents(cell);
            cell.value = cell_value_to_dump(value);
        }
    }
    host.note_value_edit(sheet_index, row, col);
    Ok(())
}

pub(super) fn set_style_id(cell: &mut DumpCell, id: u32) {
    if id != 0 {
        cell.style_id = Some(id);
    } else {
        cell.style_id = None;
    }
}

fn normalize_range(range: CellRange) -> CellRange {
    CellRange {
        start: crate::model::CellAddress {
            row: range.start.row.min(range.end.row),
            col: range.start.col.min(range.end.col),
        },
        end: crate::model::CellAddress {
            row: range.start.row.max(range.end.row),
            col: range.start.col.max(range.end.col),
        },
    }
}

/// Most cells one format command (Bold, a fill, a number format, Borders, Merge) writes cell by cell.
pub const FORMAT_CELL_CAP: u64 = 4_096;

/// Refuse a range of more than [`FORMAT_CELL_CAP`] cells before anything is written, naming the
/// range and the cap. A format command never falls back to a smaller range (the active cell) instead.
pub(super) fn refuse_over_cap(range: &CellRange, text: &str, what: &str) -> Result<(), EditError> {
    let r = normalize_range(range.clone());
    let rows = u64::from(r.end.row - r.start.row) + 1;
    let cols = u64::from(r.end.col - r.start.col) + 1;
    if rows * cols > FORMAT_CELL_CAP {
        return Err(EditError::refused(
            "format_range_too_large",
            format!(
                "{what} cannot cover {text}: that is more than {FORMAT_CELL_CAP} cells. \
                 Select a smaller block, or whole rows or columns."
            ),
        ));
    }
    Ok(())
}

/// Applies a patch to every cell of a range in place (no undo step). A whole-row or whole-column
/// range sets the row or column styles instead, and the stored cells in them.
pub fn patch_range(
    host: &mut XlsxHost,
    sheet_index: u32,
    range: &CellRange,
    patch: &StylePatch,
) -> Result<(), EditError> {
    let r = normalize_range(range.clone());
    let mut memo: HashMap<u32, u32> = HashMap::new();
    if is_whole_line(&r) {
        let sheet = host
            .sheets
            .get_mut(sheet_index as usize)
            .ok_or_else(|| sheet_err(format!("No sheet at index {sheet_index}")))?;
        let (styles, cache) = (&mut host.workbook.styles, &mut host.style_cache);
        let touched = patch_lines(sheet, &r, Boundary::default(), &mut |id, _| {
            *memo
                .entry(id.unwrap_or(0))
                .or_insert_with(|| apply_style_patch(styles, cache, id, patch))
        })?;
        finish_lines(host, sheet_index, touched);
        return Ok(());
    }
    for row in r.start.row..=r.end.row {
        for col in r.start.col..=r.end.col {
            host.mark_touched(sheet_index, row, col);
            // A cell with no record of its own shows its row's or column's style: that is what
            // the patch merges into.
            let style_id = {
                let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
                get_cell(sheet, row, col)
                    .map(|c| c.style_id)
                    .unwrap_or_else(|| base_style_id(sheet, row, col))
            };
            let key = style_id.unwrap_or(0);
            let next = if let Some(&n) = memo.get(&key) {
                n
            } else {
                let n = apply_style_patch(
                    &mut host.workbook.styles,
                    &mut host.style_cache,
                    style_id,
                    patch,
                );
                memo.insert(key, n);
                n
            };
            let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
            let cell = ensure_cell(sheet, row, col);
            set_style_id(cell, next);
            prune_cell(sheet, row, col);
        }
    }
    host.dirty_sheets.insert(sheet_index);
    host.styles_dirty = true;
    Ok(())
}

/// Bookkeeping after a whole-line format: the cells it wrote are touched, blank cells that carry
/// nothing are dropped, and the sheet and style table are dirty.
pub(super) fn finish_lines(host: &mut XlsxHost, sheet_index: u32, touched: Vec<(u32, u32)>) {
    for &(row, col) in &touched {
        host.mark_touched(sheet_index, row, col);
    }
    if let Some(sheet) = host.sheets.get_mut(sheet_index as usize) {
        for (row, col) in touched {
            prune_cell(sheet, row, col);
        }
    }
    host.dirty_sheets.insert(sheet_index);
    host.styles_dirty = true;
}

pub(super) fn arg_u32(args: &Value, key: &str) -> Result<u32, EditError> {
    args.get(key)
        .and_then(|v| v.as_u64())
        .map(|n| n as u32)
        .ok_or_else(|| EditError::Other {
            message: format!("missing or invalid `{key}`"),
        })
}

/// `applyStyle` arguments, all parsed and checked before anything changes: a number format Excel cannot use and
/// a property value Excel cannot store (see `style_check`) never reach styles.xml.
pub(super) fn parse_style_args(
    args: &Value,
) -> Result<
    (
        u32,
        CellRange,
        StylePatch,
        Option<super::border_spec::BorderSpec>,
    ),
    EditError,
> {
    let sheet = arg_u32(args, "sheet")?;
    let range_str = args
        .get("range")
        .and_then(|v| v.as_str())
        .ok_or_else(|| EditError::Other {
            message: "applyStyle missing range".into(),
        })?;
    let range = parse_range(range_str).ok_or_else(|| EditError::Other {
        message: format!("bad range {range_str}"),
    })?;
    let patch_v = args.get("patch").ok_or_else(|| EditError::Other {
        message: "applyStyle missing patch".into(),
    })?;
    let patch = style_patch_from_value(patch_v).map_err(|e| EditError::Other { message: e })?;
    // Whole rows and columns are formatted through their row and column styles instead.
    if !is_whole_line(&normalize_range(range.clone())) {
        refuse_over_cap(&range, range_str, "Formatting")?;
    }
    if let Some(code) = &patch.num_fmt {
        crate::numfmt::choices::validate(code).map_err(|message| EditError::Other { message })?;
    }
    if let Some(fill) = patch_v.get("fill") {
        super::style_check::check_fill_json(fill)
            .map_err(|message| EditError::Other { message })?;
    }
    super::style_check::check_patch(&patch).map_err(|message| EditError::Other { message })?;
    if let Some(p) = &patch.protection {
        super::border_spec::check_protection(p)?;
    }
    let border = super::border_spec::BorderSpec::parse(args.get("border"))?;
    Ok((sheet, range, patch, border))
}

/// Register `setCellInput`, `setCellValue`, and `applyStyle` runners.
pub fn register_cell_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setCellInput", "setCellInput").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            let row = arg_u32(args, "row")?;
            let col = arg_u32(args, "col")?;
            let text =
                args.get("text")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| EditError::Other {
                        message: "setCellInput missing text".into(),
                    })?;
            write_input(h, sheet, row, col, text)?;
            Ok(ChangeSet::new(ChangeKind::Cells, "setCellInput").with_sheet(sheet))
        }),
    );
    // One undo step for a pasted or cleared block (`rows` is a grid of cell input texts).
    registry.register(
        Command::stub("setCellBlock", "setCellBlock").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            let row = arg_u32(args, "row")?;
            let col = arg_u32(args, "col")?;
            let rows =
                args.get("rows")
                    .and_then(|v| v.as_array())
                    .ok_or_else(|| EditError::Other {
                        message: "setCellBlock missing rows".into(),
                    })?;
            // `fromRow`/`fromCol`: where the block was copied from; formulas move by the offset.
            let origin = match (args.get("fromRow"), args.get("fromCol")) {
                (Some(r), Some(c)) => r.as_u64().zip(c.as_u64()),
                _ => None,
            };
            // `fromSheet`: a plain paste of copied cells, which copies their notes too. Whatever can refuse runs
            // before the first cell is written.
            let (block_h, block_w) = (
                rows.len() as u32,
                rows.iter()
                    .filter_map(|l| l.as_array().map(|a| a.len() as u32))
                    .max()
                    .unwrap_or(0),
            );
            let note_copies = match (args.get("fromSheet"), origin) {
                (Some(from_sheet), Some((from_r, from_c))) => {
                    let from_sheet = from_sheet
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or_else(|| EditError::Other {
                            message: "setCellBlock `fromSheet` must be a sheet index".into(),
                        })?;
                    Some(super::notes::plan_paste(
                        h,
                        from_sheet,
                        (from_r as u32, from_c as u32),
                        sheet,
                        (row, col),
                        block_h,
                        block_w,
                        false,
                    )?)
                }
                (Some(_), None) => {
                    return Err(EditError::Other {
                        message: "setCellBlock `fromSheet` needs `fromRow` and `fromCol`".into(),
                    })
                }
                _ => None,
            };
            // The formulas that read the block are marked once, after the last cell.
            h.begin_value_batch();
            drop_cleared_data_tables(h, sheet, args)?;
            let written = write_block(h, sheet, row, col, rows, origin);
            h.end_value_batch();
            written?;
            if let Some(copies) = note_copies {
                super::notes::apply_paste(h, sheet, (row, col), block_h, block_w, copies)?;
            }
            Ok(ChangeSet::new(ChangeKind::Cells, "setCellBlock").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("setCellValue", "setCellValue").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            let row = arg_u32(args, "row")?;
            let col = arg_u32(args, "col")?;
            let value = args.get("value").ok_or_else(|| EditError::Other {
                message: "setCellValue missing value".into(),
            })?;
            let cv = json_to_cell_value(value)?;
            write_value(h, sheet, row, col, &cv)?;
            Ok(ChangeSet::new(ChangeKind::Cells, "setCellValue").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("applyStyle", "applyStyle").with_runner(|host, args| {
            let h = host_mut(host)?;
            let (sheet, range, patch, border) = parse_style_args(args)?;
            patch_range(h, sheet, &range, &patch)?;
            if let Some(spec) = &border {
                super::border_spec::apply_border_spec(h, sheet, &range, spec)?;
            }
            Ok(ChangeSet::new(ChangeKind::Format, "applyStyle").with_sheet(sheet))
        }),
    );
    super::format_cells::register_format_cells(registry);
    // Conditional formatting authoring (#618): one undo step per rule.
    registry.register(
        Command::stub("addConditionalFormat", "addConditionalFormat").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            let text = |key: &str| {
                args.get(key)
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
                    .ok_or_else(|| EditError::Other {
                        message: format!("addConditionalFormat missing {key}"),
                    })
            };
            let range = text("range")?;
            // A value-based highlight rule (`rule`) or a preset id (`preset`).
            let op = match args.get("rule") {
                Some(rule) => CfOp::Highlight {
                    range,
                    rule: Highlight::from_json(rule)
                        .map_err(|message| EditError::Other { message })?,
                },
                None => CfOp::Add {
                    range,
                    preset: text("preset")?,
                },
            };
            h.cf_apply(sheet, op)
                .map_err(|message| EditError::Other { message })?;
            Ok(ChangeSet::new(ChangeKind::Format, "addConditionalFormat").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("clearConditionalFormats", "clearConditionalFormats").with_runner(
            |host, args| {
                let h = host_mut(host)?;
                let sheet = arg_u32(args, "sheet")?;
                let range = args
                    .get("range")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned);
                h.cf_apply(sheet, CfOp::Clear { range })
                    .map_err(|message| EditError::Other { message })?;
                Ok(ChangeSet::new(ChangeKind::Format, "clearConditionalFormats").with_sheet(sheet))
            },
        ),
    );
}
