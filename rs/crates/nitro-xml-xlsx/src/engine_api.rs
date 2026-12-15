// SPDX-License-Identifier: MIT
//! Viewer engine API helpers (#19): sheets list, copy, hyperlinks, search.

use nitro_xml_opc::opc::hyperlink_policy;
use serde_json::{json, Map, Value};

use crate::address::parse_range;
use crate::model::{ActiveWorksheet, SheetState, WorkbookSlice};
use crate::sheet_access::CellIndex;
use crate::view::cell_view::{cell_view, CellViewOptions};
use crate::view::sheets_ref::AllSheetsRef;

pub fn visible_sheets_json(workbook: &WorkbookSlice) -> Value {
    let sheets: Vec<Value> = workbook
        .sheets
        .iter()
        .enumerate()
        .filter(|(_, s)| s.state == SheetState::Visible)
        .map(|(index, stub)| {
            let mut m = Map::new();
            m.insert("index".into(), json!(index));
            m.insert("name".into(), Value::String(stub.name.clone()));
            m.insert("sheetId".into(), json!(stub.sheet_id));
            m.insert("state".into(), Value::String(stub.state.as_str().into()));
            Value::Object(m)
        })
        .collect();
    Value::Array(sheets)
}

fn displayed_text(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    index: &CellIndex,
    row: u32,
    col: u32,
    sheet_index: usize,
    all_sheets: AllSheetsRef,
) -> String {
    let opts = CellViewOptions {
        sheet_index: Some(sheet_index),
        all_sheets: Some(all_sheets),
        ..CellViewOptions::default()
    };
    cell_view(workbook, sheet, index, row, col, opts).text
}

pub fn cell_text_tsv(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: &[Option<ActiveWorksheet>],
    range_ref: &str,
) -> Result<String, String> {
    cell_text_tsv_in(
        workbook,
        sheet,
        sheet_index,
        AllSheetsRef::Sparse(all_sheets),
        range_ref,
    )
}

/// [`cell_text_tsv`] over a dense sheet list (the edit host's grid, whose cells hold the edits).
pub fn cell_text_tsv_in(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: AllSheetsRef,
    range_ref: &str,
) -> Result<String, String> {
    range_tsv(workbook, sheet, sheet_index, all_sheets, range_ref, false)
}

/// Copy-path TSV that skips hidden rows (rows an AutoFilter hid), over a sparse sheet list.
pub fn visible_cell_text_tsv(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: &[Option<ActiveWorksheet>],
    range_ref: &str,
) -> Result<String, String> {
    range_tsv(
        workbook,
        sheet,
        sheet_index,
        AllSheetsRef::Sparse(all_sheets),
        range_ref,
        true,
    )
}

/// [`visible_cell_text_tsv`] over the edit host's dense grid.
pub fn visible_cell_text_tsv_dense(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: &[ActiveWorksheet],
    range_ref: &str,
) -> Result<String, String> {
    range_tsv(
        workbook,
        sheet,
        sheet_index,
        AllSheetsRef::Dense(all_sheets),
        range_ref,
        true,
    )
}

fn range_tsv(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: AllSheetsRef,
    range_ref: &str,
    skip_hidden_rows: bool,
) -> Result<String, String> {
    let range = parse_range(range_ref).ok_or_else(|| format!("invalid range {}", range_ref))?;
    let index = CellIndex::build(sheet);
    let mut lines = Vec::new();
    for row in range.start.row..=range.end.row {
        if skip_hidden_rows && sheet.row_info.get(&row).and_then(|r| r.hidden) == Some(true) {
            continue;
        }
        let mut cols = Vec::new();
        for col in range.start.col..=range.end.col {
            cols.push(displayed_text(
                workbook,
                sheet,
                &index,
                row,
                col,
                sheet_index,
                all_sheets,
            ));
        }
        lines.push(cols.join("\t"));
    }
    Ok(lines.join("\n"))
}

/// Displayed text of every non-empty cell in column `col` (0-based), for header AutoFit (#629).
/// Same text the grid paints (number formats applied); empty cells are skipped.
pub fn column_display_texts(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: AllSheetsRef,
    col: u32,
) -> Vec<String> {
    let index = CellIndex::build(sheet);
    let mut rows: Vec<u32> = sheet
        .cells
        .iter()
        .filter(|c| c.col == col)
        .map(|c| c.row)
        .collect();
    rows.sort_unstable();
    rows.dedup();
    rows.into_iter()
        .map(|row| displayed_text(workbook, sheet, &index, row, col, sheet_index, all_sheets))
        .filter(|t| !t.is_empty())
        .collect()
}

/// One cell as a host JSON value: numbers stay numbers, booleans stay booleans, errors are their
/// `#...` text and empty cells are `null`.
fn cell_value_json(cell: Option<&crate::model::DumpCell>) -> Value {
    use crate::model::DumpCellValue as V;
    match cell.map(|c| &c.value) {
        None | Some(V::Null) => Value::Null,
        Some(V::Number(n)) => json!(n),
        Some(V::NumberRaw(s)) => s.parse::<f64>().map(|n| json!(n)).unwrap_or(json!(&**s)),
        Some(V::String(s)) | Some(V::Error(s)) => json!(&**s),
        Some(V::Bool(b)) => json!(b),
    }
}

/// The cells of the `rows` x `cols` window at `start`, row-major, without indexing the sheet:
/// the sheet's maintained index when it is current, else one pass over `cells` that keeps only
/// cells inside the window. Cost is bounded by the window, not by the sheet's occupied cells.
fn window_cells(
    sheet: &ActiveWorksheet,
    start: crate::model::CellAddress,
    rows: usize,
    cols: usize,
) -> Vec<Option<&crate::model::DumpCell>> {
    let mut out = vec![None; rows * cols];
    if sheet.cell_pos.synced_len() == sheet.cells.len() {
        for r in 0..rows {
            for c in 0..cols {
                out[r * cols + c] =
                    sheet
                        .cell_pos
                        .get(sheet, start.row + r as u32, start.col + c as u32);
            }
        }
        return out;
    }
    for cell in &sheet.cells {
        let (Some(r), Some(c)) = (
            cell.row.checked_sub(start.row),
            cell.col.checked_sub(start.col),
        ) else {
            continue;
        };
        if (r as usize) < rows && (c as usize) < cols {
            out[r as usize * cols + c as usize] = Some(cell);
        }
    }
    out
}

/// Stored cell values of `range` as JSON rows for a host selection snapshot (#561):
/// numbers stay numbers, booleans stay booleans, errors are their `#...` text and empty cells are
/// `null`. At most `cap` cells are read; whole rows are dropped past the cap (at least one row is
/// kept, clipped to `cap` columns). Returns `(rows, truncated)`.
pub fn cell_values_json(
    sheet: &ActiveWorksheet,
    range_ref: &str,
    cap: usize,
) -> Result<(Value, bool), String> {
    let range = parse_range(range_ref).ok_or_else(|| format!("invalid range {}", range_ref))?;
    let (rows, cols) = clipped_dims(&range, cap);
    let full = (range.end.row - range.start.row) as u64 + 1;
    let full_cols = (range.end.col - range.start.col) as u64 + 1;
    let truncated = rows as u64 != full || cols as u64 != full_cols;
    let index = CellIndex::build(sheet);
    let mut out = Vec::with_capacity(rows);
    for r in 0..rows as u32 {
        let mut line = Vec::with_capacity(cols);
        for c in 0..cols as u32 {
            let cell = crate::sheet_access::get_cell(
                sheet,
                &index,
                range.start.row + r,
                range.start.col + c,
            );
            line.push(cell_value_json(cell));
        }
        out.push(Value::Array(line));
    }
    Ok((Value::Array(out), truncated))
}

/// Host `getRange()` read (#630): values like [`cell_values_json`], plus per-cell formulas
/// (`"=SUM(A1:A3)"`, `null` for constants), number-format codes and cell styles when asked.
/// Returns `{ range, rows, cols, values, formulas?, formats?, styles?, styleTable?, truncated,
/// nextRange? }`;
/// `nextRange` is the unread remainder when whole rows were clipped by `cap`.
pub fn cell_range_json(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    range_ref: &str,
    cap: usize,
    formulas: bool,
    formats: bool,
    styles: bool,
) -> Result<Value, String> {
    let range = parse_range(range_ref).ok_or_else(|| format!("invalid range {}", range_ref))?;
    let (rows, cols) = clipped_dims(&range, cap);
    let full_rows = (range.end.row - range.start.row) as u64 + 1;
    let full_cols = (range.end.col - range.start.col) as u64 + 1;
    let truncated = rows as u64 != full_rows || cols as u64 != full_cols;
    let read = crate::model::CellRange {
        start: range.start,
        end: crate::model::CellAddress {
            row: range.start.row + rows as u32 - 1,
            col: range.start.col + cols as u32 - 1,
        },
    };
    let cells = window_cells(sheet, range.start, rows, cols);
    let mut out = Map::new();
    out.insert("range".into(), json!(crate::address::format_range(&read)));
    out.insert("rows".into(), json!(rows));
    out.insert("cols".into(), json!(cols));
    let grid = |f: &dyn Fn(Option<&crate::model::DumpCell>) -> Value| {
        Value::Array(
            cells
                .chunks(cols)
                .map(|row| Value::Array(row.iter().map(|c| f(*c)).collect()))
                .collect(),
        )
    };
    out.insert("values".into(), grid(&cell_value_json));
    if formulas {
        out.insert(
            "formulas".into(),
            grid(&|cell| match cell.and_then(|c| c.formula.as_deref()) {
                Some(f) if f.starts_with('=') => json!(f),
                Some(f) => json!(format!("={f}")),
                None => Value::Null,
            }),
        );
    }
    if formats {
        out.insert(
            "formats".into(),
            grid(&|cell| {
                json!(
                    crate::styles::style_at(&workbook.styles, cell.and_then(|c| c.style_id))
                        .num_fmt
                )
            }),
        );
    }
    if styles {
        // Each distinct style once in `styleTable`, in the shape `applyStyle` takes, so a reader
        // can patch what it read; `styles` holds an index per cell (small for large ranges).
        // Slot 0 is always the workbook's default style, so a reader can tell formatted cells.
        let mut table = vec![crate::styles::style_at(&workbook.styles, Some(0)).to_json()];
        let mut seen: std::collections::HashMap<u32, usize> =
            std::collections::HashMap::from([(0, 0)]);
        let ids: Vec<Value> = cells
            .chunks(cols)
            .map(|row| {
                Value::Array(
                    row.iter()
                        .map(|c| {
                            let id = c.and_then(|c| c.style_id).unwrap_or(0);
                            let slot = *seen.entry(id).or_insert_with(|| {
                                table.push(
                                    crate::styles::style_at(&workbook.styles, Some(id)).to_json(),
                                );
                                table.len() - 1
                            });
                            json!(slot)
                        })
                        .collect(),
                )
            })
            .collect();
        out.insert("styles".into(), Value::Array(ids));
        out.insert("styleTable".into(), Value::Array(table));
    }
    out.insert("truncated".into(), json!(truncated));
    if truncated && cols as u32 == range.end.col - range.start.col + 1 {
        let next = crate::model::CellRange {
            start: crate::model::CellAddress {
                row: read.end.row + 1,
                col: range.start.col,
            },
            end: range.end,
        };
        out.insert(
            "nextRange".into(),
            json!(crate::address::format_range(&next)),
        );
    }
    Ok(Value::Object(out))
}

/// Rows and columns of `range` that fit in `cap` cells (whole rows first).
pub fn clipped_dims(range: &crate::model::CellRange, cap: usize) -> (usize, usize) {
    let rows = (range.end.row.saturating_sub(range.start.row) as usize).saturating_add(1);
    let cols = (range.end.col.saturating_sub(range.start.col) as usize).saturating_add(1);
    let cap = cap.max(1);
    let cols = cols.min(cap);
    (rows.min((cap / cols).max(1)), cols)
}

fn link_allowed(target: &Option<String>, location: &Option<String>) -> bool {
    if location.as_ref().is_some_and(|l| !l.is_empty()) {
        return true;
    }
    let href = target.as_deref().filter(|s| !s.is_empty());
    hyperlink_policy(href).store
}

pub fn hyperlinks_in_sheet(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
) -> Value {
    let mut out = Vec::new();
    for link in &sheet.hyperlinks {
        if !link_allowed(&link.target, &link.location) {
            continue;
        }
        let mut m = Map::new();
        m.insert("sheet".into(), json!(sheet_index));
        m.insert("row".into(), json!(link.range.start.row));
        m.insert("col".into(), json!(link.range.start.col));
        if let Some(t) = &link.target {
            m.insert("target".into(), Value::String(t.clone()));
        }
        if let Some(l) = &link.location {
            m.insert("location".into(), Value::String(l.clone()));
        }
        if let Some(tip) = &link.tooltip {
            m.insert("tooltip".into(), Value::String(tip.clone()));
        }
        let open = link.location.as_ref().is_some_and(|l| !l.is_empty())
            || hyperlink_policy(link.target.as_deref()).open;
        m.insert("open".into(), json!(open));
        out.push(Value::Object(m));
    }
    let _ = workbook;
    Value::Array(out)
}

pub fn hyperlink_at(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    row: u32,
    col: u32,
) -> Option<Value> {
    for link in &sheet.hyperlinks {
        if row < link.range.start.row
            || row > link.range.end.row
            || col < link.range.start.col
            || col > link.range.end.col
        {
            continue;
        }
        if !link_allowed(&link.target, &link.location) {
            return None;
        }
        let mut m = Map::new();
        m.insert("sheet".into(), json!(sheet_index));
        m.insert("row".into(), json!(row));
        m.insert("col".into(), json!(col));
        if let Some(t) = &link.target {
            m.insert("target".into(), Value::String(t.clone()));
        }
        if let Some(l) = &link.location {
            m.insert("location".into(), Value::String(l.clone()));
        }
        if let Some(tip) = &link.tooltip {
            m.insert("tooltip".into(), Value::String(tip.clone()));
        }
        let open = link.location.as_ref().is_some_and(|l| !l.is_empty())
            || hyperlink_policy(link.target.as_deref()).open;
        m.insert("open".into(), json!(open));
        let _ = workbook;
        return Some(Value::Object(m));
    }
    None
}

#[derive(Debug, Clone, Default)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub match_entire: bool,
}

pub fn search_workbook(
    workbook: &WorkbookSlice,
    sheets: &[Option<ActiveWorksheet>],
    query: &str,
    opts: SearchOptions,
) -> Value {
    search_sheets(workbook, AllSheetsRef::Sparse(sheets), query, opts)
}

/// [`search_workbook`] over either the viewer's sheet slots or the edit host's dense grid.
pub fn search_sheets(
    workbook: &WorkbookSlice,
    sheets: AllSheetsRef,
    query: &str,
    opts: SearchOptions,
) -> Value {
    if query.is_empty() {
        return Value::Array(vec![]);
    }
    let mut matches = Vec::new();
    for sheet_index in 0..sheets.len() {
        let Some(sheet) = sheets.get(sheet_index) else {
            continue;
        };
        if workbook
            .sheets
            .get(sheet_index)
            .is_some_and(|s| s.state != SheetState::Visible)
        {
            continue;
        }
        let index = CellIndex::build(sheet);
        for cell in &sheet.cells {
            let text = displayed_text(
                workbook,
                sheet,
                &index,
                cell.row,
                cell.col,
                sheet_index,
                sheets,
            );
            let hit = if opts.case_sensitive {
                if opts.match_entire {
                    text == query
                } else {
                    text.contains(query)
                }
            } else if opts.match_entire {
                text.eq_ignore_ascii_case(query)
            } else {
                text.to_ascii_lowercase()
                    .contains(&query.to_ascii_lowercase())
            };
            if hit {
                let mut m = Map::new();
                m.insert("sheet".into(), json!(sheet_index));
                m.insert("row".into(), json!(cell.row));
                m.insert("col".into(), json!(cell.col));
                m.insert("text".into(), Value::String(text));
                matches.push(Value::Object(m));
            }
        }
    }
    Value::Array(matches)
}
