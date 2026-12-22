// SPDX-License-Identifier: MIT
//! Sorting (#577): `sortRange` sorts the rows of a range by one or more keys.
//!
//! Behaviour follows Excel:
//! - the range is the selection when it is more than one cell, else the AutoFilter range the
//!   cell sits in, else its current region;
//! - rows move whole (every cell of the range, with its style, note and link), ties keep their
//!   order (the sort is stable), blanks always sort last, and rows hidden by a filter stay put;
//! - a formula moves like a copy: its relative references are shifted by the distance the row
//!   moved (so `=B2*2` that lands in row 5 reads `=B5*2`), absolute references stay. References
//!   from other cells into the sorted range are left alone, as Excel does;
//! - a range with merged cells of differing sizes, or an array formula, is refused.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError, EditScope};
use serde_json::Value;

use crate::address::{format_range, parse_range};
use crate::formula_translate::translate_formula;
use crate::model::{
    ActiveWorksheet, CellAddress, CellRange, DumpCell, DumpCellValue, SortCondition, SortState,
    WorkbookSlice,
};
use crate::sheet_access::{get_cell, CellIndex};
use crate::view::cell_view::{cell_view, CellViewOptions};
use crate::view::sheets_ref::AllSheetsRef;

use super::cells::{host_mut, sheet_err};
use super::filter::{determine_region, is_row_hidden, opt_bool, opt_bool_opt, opt_str, req_u32};
use super::host::XlsxHost;

/// Message Excel shows when a sort meets merged cells of different sizes.
pub const MERGED_REFUSAL: &str = "To sort, all the merged cells need to be the same size.";

#[derive(Debug, Clone)]
pub enum SortKey {
    Number(f64),
    Text(String),
    Bool(bool),
    Error(String),
    Blank,
}

impl SortKey {
    fn rank(&self) -> u8 {
        match self {
            Self::Number(_) => 0,
            Self::Text(_) => 1,
            Self::Bool(_) => 2,
            Self::Error(_) => 3,
            Self::Blank => 4,
        }
    }
}

/// Order two keys. Blanks come last in both directions; otherwise numbers, text, logicals and
/// errors in that order ascending and the reverse descending. Text ignores case, and two texts
/// that differ only in case are equal so a stable sort leaves them as they were.
pub fn sort_cmp_key(a: &SortKey, b: &SortKey, ascending: bool) -> Ordering {
    match (a, b) {
        (SortKey::Blank, SortKey::Blank) => Ordering::Equal,
        (SortKey::Blank, _) => Ordering::Greater,
        (_, SortKey::Blank) => Ordering::Less,
        _ => {
            let ord = a.rank().cmp(&b.rank()).then_with(|| match (a, b) {
                (SortKey::Number(x), SortKey::Number(y)) => x.total_cmp(y),
                (SortKey::Text(x), SortKey::Text(y)) => x.cmp(y),
                (SortKey::Bool(x), SortKey::Bool(y)) => x.cmp(y),
                (SortKey::Error(x), SortKey::Error(y)) => x.cmp(y),
                _ => Ordering::Equal,
            });
            if ascending {
                ord
            } else {
                ord.reverse()
            }
        }
    }
}

/// The sort key of a cell; `display_text` backs a cell with no stored value (a formula that has
/// not been calculated).
pub fn sort_key_from_cell(cell: Option<&DumpCell>, display_text: &str) -> SortKey {
    let Some(c) = cell else {
        return SortKey::Blank;
    };
    let text = |s: &str| {
        if s.is_empty() {
            SortKey::Blank
        } else {
            SortKey::Text(s.to_lowercase())
        }
    };
    match &c.value {
        DumpCellValue::Null => text(display_text),
        DumpCellValue::Number(n) => SortKey::Number(*n),
        DumpCellValue::NumberRaw(s) => match s.trim().parse::<f64>() {
            Ok(n) if n.is_finite() => SortKey::Number(n),
            _ => text(s),
        },
        DumpCellValue::Bool(b) => SortKey::Bool(*b),
        DumpCellValue::Error(e) => SortKey::Error(e.to_string()),
        DumpCellValue::String(s) => text(s),
    }
}

/// One sort level: an absolute column and a direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortLevel {
    pub col: u32,
    pub ascending: bool,
}

/// A sort as asked for by a command.
pub struct SortRequest<'a> {
    /// The active cell.
    pub row: u32,
    pub col: u32,
    /// The selection, when the user selected more than one cell.
    pub range: Option<&'a str>,
    /// Levels, first = primary. Empty means "by the active cell's column".
    pub levels: Vec<SortLevel>,
    /// Direction for the implicit single level.
    pub ascending: bool,
    /// Whether the first row is a header; `None` guesses like Excel.
    pub header: Option<bool>,
}

pub(super) fn is_text_cell(c: &DumpCell) -> bool {
    c.formula.is_none() && matches!(&c.value, DumpCellValue::String(s) if !s.trim().is_empty())
}

/// Excel's header guess: the first row is a header when every cell in it is text and the row
/// below differs from it in type or formatting.
pub fn detect_header(sheet: &ActiveWorksheet, index: &CellIndex, range: &CellRange) -> bool {
    if range.end.row <= range.start.row {
        return false;
    }
    let (r0, r1) = (range.start.row, range.start.row + 1);
    let mut differs = false;
    for col in range.start.col..=range.end.col {
        let Some(top) = get_cell(sheet, index, r0, col).filter(|c| is_text_cell(c)) else {
            return false;
        };
        match get_cell(sheet, index, r1, col) {
            Some(below) => {
                if !is_text_cell(below) || below.style_id != top.style_id {
                    differs = true;
                }
            }
            None => differs |= top.style_id.is_some(),
        }
    }
    differs
}

fn refuse(code: &'static str, message: &str) -> EditError {
    EditError::refused(code, message)
}

/// Merged cells inside a sort range must all be the same single-row size and appear in every
/// data row, so a row is the same shape wherever it lands.
fn check_merges(
    sheet: &ActiveWorksheet,
    range: &CellRange,
    first_data: u32,
) -> Result<(), EditError> {
    let touching: Vec<&CellRange> = sheet
        .merges
        .iter()
        .filter(|m| {
            m.start.row <= range.end.row
                && m.end.row >= first_data
                && m.start.col <= range.end.col
                && m.end.col >= range.start.col
        })
        .collect();
    if touching.is_empty() {
        return Ok(());
    }
    let size = |m: &CellRange| (m.end.row - m.start.row, m.end.col - m.start.col);
    let first = size(touching[0]);
    if touching.iter().any(|m| size(m) != first) {
        return Err(refuse("sort_merged_cells", MERGED_REFUSAL));
    }
    if touching.iter().any(|m| {
        m.start.col < range.start.col
            || m.end.col > range.end.col
            || m.start.row < first_data
            || m.end.row > range.end.row
    }) {
        return Err(refuse("sort_merged_cells", MERGED_REFUSAL));
    }
    // Same size, so the shape is uniform only when every data row holds the same merges.
    let shape = |row: u32| -> Vec<(u32, u32)> {
        let mut v: Vec<(u32, u32)> = touching
            .iter()
            .filter(|m| m.start.row <= row && m.end.row >= row)
            .map(|m| (m.start.col, m.end.col))
            .collect();
        v.sort_unstable();
        v
    };
    let reference = shape(first_data);
    if first.0 > 0 || (first_data..=range.end.row).any(|r| shape(r) != reference) {
        return Err(refuse("sort_merged_cells", MERGED_REFUSAL));
    }
    Ok(())
}

fn text_of(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    index: &CellIndex,
    sheet_index: usize,
    all_sheets: AllSheetsRef<'_>,
    row: u32,
    col: u32,
) -> String {
    let opts = CellViewOptions {
        sheet_index: Some(sheet_index),
        all_sheets: Some(all_sheets),
        ..CellViewOptions::default()
    };
    cell_view(workbook, sheet, index, row, col, opts).text
}

/// The sort range for a request, and whether its first row is a header.
fn resolve(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    req: &SortRequest<'_>,
) -> Option<(CellRange, bool)> {
    let selection = req.range.and_then(parse_range);
    // In a table the whole table sorts, whatever part of it is selected, and never its total row or what is under it.
    if let Some(t) = crate::table::table_at(sheet, req.row, req.col) {
        let within = |r: &CellRange| {
            t.contains(r.start.row, r.start.col) && t.contains(r.end.row, r.end.col)
        };
        if selection.as_ref().is_none_or(within) {
            let mut range = t.range.clone();
            range.end.row = t.last_data_row();
            return Some((range, t.header_row));
        }
    }
    let selected = selection.is_some_and(|r| r.start != r.end);
    let in_af = sheet.auto_filter.as_ref().filter(|af| {
        req.row >= af.range.start.row
            && req.row <= af.range.end.row
            && req.col >= af.range.start.col
            && req.col <= af.range.end.col
    });
    let range = match (selected, in_af) {
        (false, Some(af)) => af.range.clone(),
        _ => determine_region(workbook, sheet, req.row, req.col, req.range)?,
    };
    let header = req.header.unwrap_or_else(|| {
        // The header row of an AutoFilter is a header by definition.
        sheet.auto_filter.as_ref().is_some_and(|af| {
            af.range.start.row == range.start.row
                && af.range.start.col <= range.end.col
                && af.range.end.col >= range.start.col
        }) || detect_header(sheet, &CellIndex::build(sheet), &range)
    });
    Some((range, header))
}

/// What a sort did.
pub struct SortOutcome {
    pub range: CellRange,
    pub header: bool,
    pub moved: bool,
}

/// Sort `req` on the sheet. Errors (with the message to show) when Excel would refuse.
pub fn sort_range(
    host: &mut XlsxHost,
    sheet_idx: u32,
    req: &SortRequest<'_>,
) -> Result<SortOutcome, EditError> {
    let (range, header, levels, visible_rows, order) = {
        let sheet = host.sheet(sheet_idx).map_err(sheet_err)?;
        let Some((range, header)) = resolve(&host.workbook, sheet, req) else {
            return Err(refuse("sort_no_data", "There is no data to sort."));
        };
        crate::pivot::refuse_pivot_range(sheet, &range)?;
        let first_data = range.start.row + u32::from(header);
        if first_data > range.end.row {
            return Err(refuse(
                "sort_no_data",
                "There is no data to sort under the header row.",
            ));
        }
        let levels: Vec<SortLevel> = if req.levels.is_empty() {
            let col = if req.col >= range.start.col && req.col <= range.end.col {
                req.col
            } else {
                range.start.col
            };
            vec![SortLevel {
                col,
                ascending: req.ascending,
            }]
        } else {
            req.levels.clone()
        };
        if let Some(l) = levels
            .iter()
            .find(|l| l.col < range.start.col || l.col > range.end.col)
        {
            return Err(refuse(
                "sort_bad_column",
                &format!(
                    "Sort column {} is outside the range being sorted.",
                    crate::address::column_label(l.col)
                ),
            ));
        }
        check_merges(sheet, &range, first_data)?;
        if sheet.cells.iter().any(|c| {
            c.row >= range.start.row
                && c.row <= range.end.row
                && c.col >= range.start.col
                && c.col <= range.end.col
                && c.array_range().is_some()
        }) {
            return Err(refuse("sort_array", "You can't change part of an array."));
        }
        let visible_rows: Vec<u32> = (first_data..=range.end.row)
            .filter(|&r| !is_row_hidden(sheet, r))
            .collect();
        let index = CellIndex::build(sheet);
        let all = AllSheetsRef::Dense(&host.sheets);
        let keys: Vec<Vec<SortKey>> = levels
            .iter()
            .map(|l| {
                visible_rows
                    .iter()
                    .map(|&r| {
                        let cell = get_cell(sheet, &index, r, l.col);
                        let display = match cell {
                            Some(c)
                                if matches!(c.value, DumpCellValue::Null)
                                    && c.formula.is_some() =>
                            {
                                text_of(
                                    &host.workbook,
                                    sheet,
                                    &index,
                                    sheet_idx as usize,
                                    all,
                                    r,
                                    l.col,
                                )
                            }
                            _ => String::new(),
                        };
                        sort_key_from_cell(cell, &display)
                    })
                    .collect()
            })
            .collect();
        let mut order: Vec<usize> = (0..visible_rows.len()).collect();
        order.sort_by(|&i, &j| {
            for (lvl, ks) in levels.iter().zip(&keys) {
                let o = sort_cmp_key(&ks[i], &ks[j], lvl.ascending);
                if o != Ordering::Equal {
                    return o;
                }
            }
            Ordering::Equal
        });
        (range, header, levels, visible_rows, order)
    };

    let moved = order.iter().enumerate().any(|(i, &src)| i != src);
    if moved {
        move_rows(host, sheet_idx, &range, &visible_rows, &order)?;
    }
    // A sort of an AutoFilter's own range is remembered so Reapply can repeat it.
    let sheet = host.sheet_mut(sheet_idx).map_err(sheet_err)?;
    if let Some(af) = sheet.auto_filter.as_mut() {
        if header && af.range.start.row == range.start.row {
            let data = CellRange {
                start: CellAddress {
                    row: range.start.row + 1,
                    col: range.start.col,
                },
                end: range.end,
            };
            af.sort_state = Some(SortState {
                conditions: levels
                    .iter()
                    .map(|l| SortCondition {
                        range: CellRange {
                            start: CellAddress {
                                row: data.start.row,
                                col: l.col,
                            },
                            end: CellAddress {
                                row: data.end.row,
                                col: l.col,
                            },
                        },
                        descending: !l.ascending,
                    })
                    .collect(),
                range: data,
                raw_xml: None,
            });
        }
    }
    host.dirty_sheets.insert(sheet_idx);
    Ok(SortOutcome {
        range,
        header,
        moved,
    })
}

/// Move the cells of `visible_rows[order[i]]` to `visible_rows[i]`, columns of `range` only.
fn move_rows(
    host: &mut XlsxHost,
    sheet_idx: u32,
    range: &CellRange,
    visible_rows: &[u32],
    order: &[usize],
) -> Result<(), EditError> {
    let mut row_map: HashMap<u32, u32> = HashMap::with_capacity(visible_rows.len());
    for (dst_idx, &src_idx) in order.iter().enumerate() {
        row_map.insert(visible_rows[src_idx], visible_rows[dst_idx]);
    }
    let in_cols = |c: u32| c >= range.start.col && c <= range.end.col;
    let mut touched: HashSet<(u32, u32)> = HashSet::new();
    {
        let sheet = host.sheet_mut(sheet_idx).map_err(sheet_err)?;
        let old = std::mem::take(&mut sheet.cells);
        let mut cells: Vec<DumpCell> = Vec::with_capacity(old.len());
        for mut cell in old {
            if in_cols(cell.col) {
                if let Some(&dst) = row_map.get(&cell.row) {
                    if dst != cell.row {
                        let d_row = dst as i32 - cell.row as i32;
                        touched.insert((cell.row, cell.col));
                        touched.insert((dst, cell.col));
                        cell.row = dst;
                        if let Some(f) = &cell.formula {
                            cell.formula = Some(translate_formula(f, d_row, 0));
                        }
                        cell.set_spill_anchor(None);
                    }
                }
            }
            cells.push(cell);
        }
        sheet.replace_cells(cells);
        // Single-cell links and notes travel with their cell.
        for link in &mut sheet.hyperlinks {
            let (s, e) = (link.range.start, link.range.end);
            if s == e && in_cols(s.col) {
                if let Some(&dst) = row_map.get(&s.row) {
                    link.range.start.row = dst;
                    link.range.end.row = dst;
                }
            }
        }
        for a in &mut sheet.notes {
            if in_cols(a.col) {
                if let Some(&dst) = row_map.get(&a.row) {
                    a.row = dst;
                }
            }
        }
    }
    // Every moved cell is an edited cell: the formulas that read it, and a moved formula itself, are stale
    // (marking every formula in the workbook stale made each later edit rescan them all).
    host.begin_value_batch();
    for (r, c) in touched {
        host.mark_touched(sheet_idx, r, c);
        host.note_value_edit(sheet_idx, r, c);
    }
    host.end_value_batch();
    Ok(())
}

/// Reapply the sort an AutoFilter remembers (no-op without one).
pub fn reapply_sort(host: &mut XlsxHost, sheet_idx: u32) -> Result<(), EditError> {
    let Some(state) = host
        .sheet(sheet_idx)
        .map_err(sheet_err)?
        .auto_filter
        .as_ref()
        .and_then(|af| af.sort_state.clone())
    else {
        return Ok(());
    };
    if state.conditions.is_empty() || state.range.start.row >= state.range.end.row {
        return Ok(());
    }
    let levels = state
        .conditions
        .iter()
        .map(|c| SortLevel {
            col: c.range.start.col,
            ascending: !c.descending,
        })
        .collect();
    let range = format_range(&state.range);
    sort_range(
        host,
        sheet_idx,
        &SortRequest {
            row: state.range.start.row,
            col: state.range.start.col,
            range: Some(&range),
            levels,
            ascending: true,
            header: Some(false),
        },
    )
    .map(|_| ())
}

/// Most cells a sort snapshots cell by cell for undo and recalculates from; a larger one snapshots the sheet and
/// recalculates everything.
const SORT_CELL_CAP: u64 = 262_144;

/// The sheet and cells a `sortRange` with these arguments moves.
pub(crate) fn target(host: &XlsxHost, args: &Value) -> Option<(u32, CellRange)> {
    let sheet = req_u32(args, "sheet").ok()?;
    let req = SortRequest {
        row: req_u32(args, "row").ok()?,
        col: req_u32(args, "col").ok()?,
        range: opt_str(args, "range").ok()?,
        levels: Vec::new(),
        ascending: true,
        header: opt_bool_opt(args, "header").ok()?,
    };
    let (range, _) = resolve(&host.workbook, host.sheet(sheet).ok()?, &req)?;
    Some((sheet, range))
}

/// The undo scope of a `sortRange`: the cells of the range it will sort (in bands, so cells it fills are emptied
/// again on undo) with the sheet's AutoFilter, hyperlinks and notes, which move or remember the sort. A sort was
/// a whole-workbook snapshot and a recalculation of every formula.
pub(crate) fn op_scope(
    host: &XlsxHost,
    args: &Value,
) -> Result<(ChangeKind, Vec<EditScope>), EditError> {
    let sheet = req_u32(args, "sheet")?;
    let whole = (ChangeKind::Structure, vec![EditScope::Sheet { sheet }]);
    let Ok(ws) = host.sheet(sheet) else {
        return Ok(whole);
    };
    let req = SortRequest {
        row: req_u32(args, "row")?,
        col: req_u32(args, "col")?,
        range: opt_str(args, "range")?,
        levels: Vec::new(),
        ascending: true,
        header: opt_bool_opt(args, "header")?,
    };
    let Some((range, _)) = resolve(&host.workbook, ws, &req) else {
        return Ok(whole);
    };
    match super::paste_cells::banded_ranges_up_to(&range, SORT_CELL_CAP) {
        Some(ranges) => Ok((
            ChangeKind::Cells,
            vec![
                EditScope::Cells { sheet, ranges },
                EditScope::Parts {
                    sheet,
                    parts: vec![
                        super::host::FILTER_PART.to_owned(),
                        super::host::LINK_PART.to_owned(),
                        super::host::NOTES_PART.to_owned(),
                    ],
                },
            ],
        )),
        None => Ok(whole),
    }
}

fn levels_from_args(args: &Value) -> Result<Vec<SortLevel>, EditError> {
    let arr = match args.get("levels") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(_) => return Err(refuse("bad_argument", "`levels` must be an array.")),
    };
    arr.iter()
        .map(|l| {
            Ok(SortLevel {
                col: l
                    .get("col")
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| refuse("sort_bad_column", "A sort level needs a column."))?,
                ascending: opt_bool(l, "ascending", true)?,
            })
        })
        .collect()
}

pub fn register_sort_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("sortRange", "sortRange").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let req = SortRequest {
                row: req_u32(args, "row")?,
                col: req_u32(args, "col")?,
                range: opt_str(args, "range")?,
                levels: levels_from_args(args)?,
                // Absent means A to Z; a wrong-typed value is refused.
                ascending: opt_bool(args, "ascending", true)?,
                header: opt_bool_opt(args, "header")?,
            };
            sort_range(h, sheet, &req)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "sortRange").with_sheet(sheet))
        }),
    );
}

/// The range and header guess a Custom Sort dialog starts from, as JSON.
pub fn sort_dialog_json(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    row: u32,
    col: u32,
    range: Option<&str>,
) -> Result<Value, String> {
    let req = SortRequest {
        row,
        col,
        range,
        levels: Vec::new(),
        ascending: true,
        header: None,
    };
    let (r, header) =
        resolve(workbook, sheet, &req).ok_or_else(|| "There is no data to sort.".to_string())?;
    let index = CellIndex::build(sheet);
    let columns: Vec<Value> = (r.start.col..=r.end.col)
        .map(|c| {
            let head = get_cell(sheet, &index, r.start.row, c)
                .map(|cell| match &cell.value {
                    DumpCellValue::String(s) => s.to_string(),
                    DumpCellValue::Number(n) => n.to_string(),
                    DumpCellValue::NumberRaw(s) => s.to_string(),
                    _ => String::new(),
                })
                .unwrap_or_default();
            serde_json::json!({ "col": c, "label": crate::address::column_label(c), "header": head })
        })
        .collect();
    Ok(serde_json::json!({
        "range": format_range(&r),
        "row": r.start.row,
        "header": header,
        "activeCol": col.clamp(r.start.col, r.end.col),
        "columns": columns,
    }))
}
