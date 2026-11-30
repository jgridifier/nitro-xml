// SPDX-License-Identifier: MIT
//! AutoFilter and Sort commands (#577): toggleAutoFilter, applyColumnFilter,
//! clearAutoFilter, reapplyAutoFilter, sortRange, and filter-menu data.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use crate::address::{column_label, parse_range, MAX_COL, MAX_ROW};
use crate::formula_translate::translate_formula;
use crate::model::{
    ActiveWorksheet, AutoFilter, AutoFilterValues, CellAddress, CellRange, DumpCell, DumpCellValue,
    FilterColumn, RowInfo, WorkbookSlice,
};
use crate::render::current_region;
use crate::sheet_access::{get_cell, used_range, CellIndex};
use crate::view::cell_view::{cell_view, CellViewOptions};
use crate::view::sheets_ref::AllSheetsRef;

use super::cells::{host_mut, sheet_err};
use super::host::XlsxHost;

const MAX_MENU_VALUES: usize = 10_000;

fn is_row_hidden(sheet: &ActiveWorksheet, row: u32) -> bool {
    sheet.row_info.get(&row).and_then(|r| r.hidden) == Some(true)
}

fn set_row_hidden(sheet: &mut ActiveWorksheet, row: u32, hidden: bool) {
    let mut info = sheet.row_info.get(&row).cloned().unwrap_or_default();
    if hidden {
        info.hidden = Some(true);
    } else {
        info.hidden = None;
        if info.height == Some(0.0) {
            info.height = None;
        }
    }
    if info == RowInfo::default() {
        sheet.row_info.remove(&row);
    } else {
        sheet.row_info.insert(row, info);
    }
}

fn normalize_range(r: CellRange) -> CellRange {
    CellRange {
        start: CellAddress {
            row: r.start.row.min(r.end.row),
            col: r.start.col.min(r.end.col),
        },
        end: CellAddress {
            row: r.start.row.max(r.end.row),
            col: r.start.col.max(r.end.col),
        },
    }
}

/// Resolve the AutoFilter or Sort range from the active cell / selection,
/// expanding single-cell selections to `current_region` (or `used_range` when empty).
pub fn determine_region(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    row: u32,
    col: u32,
    range_str: Option<&str>,
) -> Option<CellRange> {
    let used = used_range(sheet);
    if let Some(raw) = range_str.filter(|s| !s.is_empty()) {
        if let Some(parsed) = parse_range(raw).map(normalize_range) {
            let whole_sheet = parsed.start.row == 0
                && parsed.end.row == MAX_ROW
                && parsed.start.col == 0
                && parsed.end.col == MAX_COL;
            let single = parsed.start.row == parsed.end.row && parsed.start.col == parsed.end.col;
            if !whole_sheet && !single {
                let mut out = parsed;
                if out.start.row == 0 && out.end.row == MAX_ROW {
                    if let Some(u) = &used {
                        out.start.row = u.start.row;
                        out.end.row = u.end.row.max(u.start.row);
                    }
                }
                if out.start.col == 0 && out.end.col == MAX_COL {
                    if let Some(u) = &used {
                        out.start.col = u.start.col;
                        out.end.col = u.end.col.max(u.start.col);
                    }
                }
                return Some(out);
            }
        }
    }

    let cr = current_region(workbook, sheet, CellAddress { row, col });
    if cr.start.row != cr.end.row || cr.start.col != cr.end.col {
        return Some(cr);
    }
    if let Some(u) = used {
        return Some(u);
    }
    None
}

/// Range to sort when `sortRange` is invoked on `(row, col)` / `range_str`.
fn resolve_sort_range(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    row: u32,
    col: u32,
    range_str: Option<&str>,
) -> Option<CellRange> {
    if let Some(af) = &sheet.auto_filter {
        if row >= af.range.start.row
            && row <= af.range.end.row
            && col >= af.range.start.col
            && col <= af.range.end.col
        {
            return Some(af.range.clone());
        }
    }
    determine_region(workbook, sheet, row, col, range_str)
}

struct FilterCtx<'a> {
    workbook: &'a WorkbookSlice,
    sheet: &'a ActiveWorksheet,
    index: &'a CellIndex,
    sheet_index: usize,
    all_sheets: Option<&'a [ActiveWorksheet]>,
}

fn displayed_cell_text(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    index: &CellIndex,
    row: u32,
    col: u32,
    sheet_index: usize,
    all_sheets: Option<&[ActiveWorksheet]>,
) -> String {
    let opts = CellViewOptions {
        sheet_index: all_sheets.map(|_| sheet_index),
        all_sheets: all_sheets.map(AllSheetsRef::Dense),
        ..CellViewOptions::default()
    };
    cell_view(workbook, sheet, index, row, col, opts).text
}

fn row_matches_filter_col(
    ctx: &FilterCtx<'_>,
    af_start_col: u32,
    fc: &FilterColumn,
    row: u32,
) -> bool {
    let Some(fl) = &fc.filters else {
        return true;
    };
    let col = af_start_col + fc.col_id;
    let text = displayed_cell_text(
        ctx.workbook,
        ctx.sheet,
        ctx.index,
        row,
        col,
        ctx.sheet_index,
        ctx.all_sheets,
    );
    if text.is_empty() {
        fl.blank
    } else {
        fl.values.iter().any(|v| v == &text)
    }
}

fn row_matches_filters(
    ctx: &FilterCtx<'_>,
    af: &AutoFilter,
    row: u32,
    skip_col_id: Option<u32>,
) -> bool {
    af.filter_columns
        .iter()
        .filter(|fc| Some(fc.col_id) != skip_col_id)
        .all(|fc| row_matches_filter_col(ctx, af.range.start.col, fc, row))
}

fn apply_visibility_from_filter(host: &mut XlsxHost, sheet_idx: u32) -> Result<(), EditError> {
    let workbook = host.workbook.clone();
    let all_sheets = host.sheets.clone();
    let sheet = host.sheet_mut(sheet_idx).map_err(sheet_err)?;
    let Some(af) = sheet.auto_filter.clone() else {
        return Ok(());
    };
    let index = CellIndex::build(sheet);
    let hidden_rows: Vec<bool> = {
        let ctx = FilterCtx {
            workbook: &workbook,
            sheet,
            index: &index,
            sheet_index: sheet_idx as usize,
            all_sheets: Some(&all_sheets),
        };
        (af.range.start.row.saturating_add(1)..=af.range.end.row)
            .map(|r| !row_matches_filters(&ctx, &af, r, None))
            .collect()
    };
    for (offset, hidden) in hidden_rows.into_iter().enumerate() {
        set_row_hidden(sheet, af.range.start.row + 1 + offset as u32, hidden);
    }
    Ok(())
}

/// Toggle AutoFilter on the active sheet. Turning it off unhides filtered rows.
pub fn toggle_auto_filter(
    host: &mut XlsxHost,
    sheet_idx: u32,
    row: u32,
    col: u32,
    range_str: Option<&str>,
) -> Result<(), EditError> {
    let workbook = host.workbook.clone();
    let sheet = host.sheet_mut(sheet_idx).map_err(sheet_err)?;
    if let Some(af) = sheet.auto_filter.take() {
        for r in af.range.start.row.saturating_add(1)..=af.range.end.row {
            set_row_hidden(sheet, r, false);
        }
        host.dirty_sheets.insert(sheet_idx);
        host.all_formulas_stale = true;
        return Ok(());
    }
    if let Some(range) = determine_region(&workbook, sheet, row, col, range_str) {
        sheet.auto_filter = Some(AutoFilter {
            range,
            filter_columns: Vec::new(),
        });
        host.dirty_sheets.insert(sheet_idx);
    }
    Ok(())
}

/// Apply discrete value checkboxes (+ Blanks) to one AutoFilter column.
pub fn apply_column_filter(
    host: &mut XlsxHost,
    sheet_idx: u32,
    col_id: u32,
    blank: bool,
    values: Vec<String>,
) -> Result<(), EditError> {
    let workbook = host.workbook.clone();
    let all_sheets = host.sheets.clone();
    {
        let sheet = host.sheet_mut(sheet_idx).map_err(sheet_err)?;
        let Some(af) = sheet.auto_filter.as_ref() else {
            return Err(EditError::Other {
                message: "No AutoFilter on sheet".into(),
            });
        };
        let width = af.range.end.col.saturating_sub(af.range.start.col) + 1;
        if col_id >= width {
            return Err(EditError::Other {
                message: format!("AutoFilter colId {col_id} out of range"),
            });
        }
        let col = af.range.start.col + col_id;
        let index = CellIndex::build(sheet);
        let selected: HashSet<&str> = values.iter().map(String::as_str).collect();
        let mut all_selected = true;
        for r in af.range.start.row.saturating_add(1)..=af.range.end.row {
            let text = displayed_cell_text(
                &workbook,
                sheet,
                &index,
                r,
                col,
                sheet_idx as usize,
                Some(&all_sheets),
            );
            if text.is_empty() {
                if !blank {
                    all_selected = false;
                    break;
                }
            } else if !selected.contains(text.as_str()) {
                all_selected = false;
                break;
            }
        }
        let af_mut = sheet.auto_filter.as_mut().expect("auto_filter checked");
        af_mut.filter_columns.retain(|fc| fc.col_id != col_id);
        if !all_selected {
            af_mut.filter_columns.push(FilterColumn {
                col_id,
                hidden_button: None,
                show_button: None,
                filters: Some(AutoFilterValues { blank, values }),
                raw_xml: None,
            });
            af_mut.filter_columns.sort_by_key(|fc| fc.col_id);
        }
    }
    apply_visibility_from_filter(host, sheet_idx)?;
    host.dirty_sheets.insert(sheet_idx);
    host.all_formulas_stale = true;
    Ok(())
}

/// Clear all active column filters while keeping AutoFilter arrows enabled.
pub fn clear_auto_filter(host: &mut XlsxHost, sheet_idx: u32) -> Result<(), EditError> {
    let sheet = host.sheet_mut(sheet_idx).map_err(sheet_err)?;
    if let Some(af) = sheet.auto_filter.as_mut() {
        af.filter_columns.clear();
        let (r0, r1) = (af.range.start.row.saturating_add(1), af.range.end.row);
        for r in r0..=r1 {
            set_row_hidden(sheet, r, false);
        }
        host.dirty_sheets.insert(sheet_idx);
        host.all_formulas_stale = true;
    }
    Ok(())
}

#[derive(Debug, Clone)]
enum SortKey {
    Number(f64),
    Text(String, String),
    Bool(bool),
    Error(String),
    Blank,
}

impl SortKey {
    fn rank(&self) -> u8 {
        match self {
            Self::Number(_) => 0,
            Self::Text(_, _) => 1,
            Self::Bool(_) => 2,
            Self::Error(_) => 3,
            Self::Blank => 4,
        }
    }
}

fn cmp_sort_key(a: &SortKey, b: &SortKey, ascending: bool) -> Ordering {
    match (a, b) {
        (SortKey::Blank, SortKey::Blank) => Ordering::Equal,
        (SortKey::Blank, _) => Ordering::Greater, // Blanks always sort last.
        (_, SortKey::Blank) => Ordering::Less,
        _ => {
            let ord = a.rank().cmp(&b.rank()).then_with(|| match (a, b) {
                (SortKey::Number(x), SortKey::Number(y)) => x.total_cmp(y),
                (SortKey::Text(al, a0), SortKey::Text(bl, b0)) => {
                    al.cmp(bl).then_with(|| a0.cmp(b0))
                }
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

fn sort_key_from_cell(cell: Option<&DumpCell>, display_text: &str) -> SortKey {
    let Some(c) = cell else {
        return SortKey::Blank;
    };
    match &c.value {
        DumpCellValue::Null => {
            if display_text.is_empty() {
                SortKey::Blank
            } else {
                SortKey::Text(display_text.to_lowercase(), display_text.to_owned())
            }
        }
        DumpCellValue::Number(n) => SortKey::Number(*n),
        DumpCellValue::NumberRaw(s) => match s.trim().parse::<f64>() {
            Ok(n) if n.is_finite() => SortKey::Number(n),
            _ if s.is_empty() => SortKey::Blank,
            _ => SortKey::Text(s.to_lowercase(), s.clone()),
        },
        DumpCellValue::Bool(b) => SortKey::Bool(*b),
        DumpCellValue::Error(e) => SortKey::Error(e.clone()),
        DumpCellValue::String(s) => {
            let text = if display_text.is_empty() {
                s.as_str()
            } else {
                display_text
            };
            if text.is_empty() {
                SortKey::Blank
            } else {
                SortKey::Text(text.to_lowercase(), text.to_owned())
            }
        }
    }
}

/// Sort visible data rows of the current/AutoFilter region by `col`, keeping header row
/// `range.start.row` in place and leaving hidden rows untouched.
pub fn sort_range(
    host: &mut XlsxHost,
    sheet_idx: u32,
    row: u32,
    col: u32,
    range_str: Option<&str>,
    ascending: bool,
) -> Result<(), EditError> {
    let workbook = host.workbook.clone();
    let all_sheets = host.sheets.clone();
    let (range, visible_rows, order) = {
        let sheet = host.sheet(sheet_idx).map_err(sheet_err)?;
        let Some(range) = resolve_sort_range(&workbook, sheet, row, col, range_str) else {
            return Ok(());
        };
        if range.start.row >= range.end.row {
            return Ok(());
        }
        let key_col = col.clamp(range.start.col, range.end.col);
        let visible_rows: Vec<u32> = (range.start.row.saturating_add(1)..=range.end.row)
            .filter(|&r| !is_row_hidden(sheet, r))
            .collect();
        if visible_rows.len() <= 1 {
            return Ok(());
        }
        let index = CellIndex::build(sheet);
        let keys: Vec<SortKey> = visible_rows
            .iter()
            .map(|&r| {
                let cell = get_cell(sheet, &index, r, key_col);
                let text = displayed_cell_text(
                    &workbook,
                    sheet,
                    &index,
                    r,
                    key_col,
                    sheet_idx as usize,
                    Some(&all_sheets),
                );
                sort_key_from_cell(cell, &text)
            })
            .collect();
        let mut order: Vec<usize> = (0..visible_rows.len()).collect();
        order.sort_by(|&i, &j| cmp_sort_key(&keys[i], &keys[j], ascending));
        if order.iter().enumerate().all(|(i, &src)| i == src) {
            return Ok(());
        }
        (range, visible_rows, order)
    };

    let visible_set: HashSet<u32> = visible_rows.iter().copied().collect();
    let mut row_map: HashMap<u32, u32> = HashMap::with_capacity(visible_rows.len());
    for (dst_idx, &src_idx) in order.iter().enumerate() {
        row_map.insert(visible_rows[src_idx], visible_rows[dst_idx]);
    }

    let mut touched_coords: Vec<(u32, u32)> = Vec::new();
    {
        let sheet = host.sheet_mut(sheet_idx).map_err(sheet_err)?;
        let old_cells = std::mem::take(&mut sheet.cells);
        let mut kept: Vec<DumpCell> = Vec::with_capacity(old_cells.len());
        let mut moved_by_src: HashMap<u32, Vec<DumpCell>> = HashMap::new();
        for cell in old_cells {
            if visible_set.contains(&cell.row)
                && cell.col >= range.start.col
                && cell.col <= range.end.col
            {
                touched_coords.push((cell.row, cell.col));
                moved_by_src.entry(cell.row).or_default().push(cell);
            } else {
                kept.push(cell);
            }
        }
        for (&src_row, cells) in &mut moved_by_src {
            let dst_row = row_map[&src_row];
            let d_row = dst_row as i32 - src_row as i32;
            for mut cell in cells.drain(..) {
                cell.row = dst_row;
                if d_row != 0 {
                    if let Some(ref f) = cell.formula {
                        cell.formula = Some(translate_formula(f, d_row, 0));
                    }
                    cell.spill_anchor = None;
                }
                touched_coords.push((dst_row, cell.col));
                kept.push(cell);
            }
        }
        sheet.replace_cells(kept);

        // Move single-cell hyperlinks within the sorted visible rows.
        for link in &mut sheet.hyperlinks {
            if link.range.start.row == link.range.end.row
                && link.range.start.col == link.range.end.col
                && link.range.start.col >= range.start.col
                && link.range.start.col <= range.end.col
            {
                if let Some(&dst_row) = row_map.get(&link.range.start.row) {
                    link.range.start.row = dst_row;
                    link.range.end.row = dst_row;
                }
            }
        }
    }

    for (r, c) in touched_coords {
        host.mark_touched(sheet_idx, r, c);
    }
    host.dirty_sheets.insert(sheet_idx);
    host.all_formulas_stale = true;
    Ok(())
}

/// Build the AutoFilter dropdown menu payload (distinct sorted values + Blanks + check states).
pub fn autofilter_menu_json(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: Option<&[ActiveWorksheet]>,
    col_id: u32,
) -> Result<Value, String> {
    let af = sheet
        .auto_filter
        .as_ref()
        .ok_or_else(|| "No AutoFilter on sheet".to_string())?;
    let width = af.range.end.col.saturating_sub(af.range.start.col) + 1;
    if col_id >= width {
        return Err(format!("AutoFilter colId {col_id} out of range"));
    }
    let col = af.range.start.col + col_id;
    let index = CellIndex::build(sheet);
    let header_text = displayed_cell_text(
        workbook,
        sheet,
        &index,
        af.range.start.row,
        col,
        sheet_index,
        all_sheets,
    );
    let fc = af.filter_columns.iter().find(|f| f.col_id == col_id);
    let active_filter = fc.and_then(|f| f.filters.as_ref());
    let blank_checked = active_filter.is_none_or(|f| f.blank);
    let selected: Option<HashSet<&str>> =
        active_filter.map(|f| f.values.iter().map(String::as_str).collect());

    let ctx = FilterCtx {
        workbook,
        sheet,
        index: &index,
        sheet_index,
        all_sheets,
    };
    let mut has_blanks = false;
    let mut seen: BTreeMap<String, SortKey> = BTreeMap::new();
    for r in af.range.start.row.saturating_add(1)..=af.range.end.row {
        if !row_matches_filters(&ctx, af, r, Some(col_id)) {
            continue;
        }
        let text = displayed_cell_text(workbook, sheet, &index, r, col, sheet_index, all_sheets);
        if text.is_empty() {
            has_blanks = true;
            continue;
        }
        if !seen.contains_key(&text) && seen.len() < MAX_MENU_VALUES {
            let cell = get_cell(sheet, &index, r, col);
            let key = sort_key_from_cell(cell, &text);
            seen.insert(text, key);
        }
    }

    let mut items: Vec<(String, SortKey)> = seen.into_iter().collect();
    items.sort_by(|a, b| cmp_sort_key(&a.1, &b.1, true));
    let values: Vec<Value> = items
        .into_iter()
        .map(|(val, _)| {
            let checked = selected
                .as_ref()
                .is_none_or(|set| set.contains(val.as_str()));
            json!({ "val": val, "checked": checked })
        })
        .collect();

    Ok(json!({
        "sheet": sheet_index,
        "colId": col_id,
        "col": col,
        "headerRow": af.range.start.row,
        "colLabel": column_label(col),
        "headerText": header_text,
        "hasBlanks": has_blanks,
        "blankChecked": blank_checked,
        "isFiltered": active_filter.is_some(),
        "values": values,
    }))
}

pub fn register_filter_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("toggleAutoFilter", "toggleAutoFilter").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = args.get("sheet").and_then(Value::as_u64).unwrap_or(0) as u32;
            let row = args.get("row").and_then(Value::as_u64).unwrap_or(0) as u32;
            let col = args.get("col").and_then(Value::as_u64).unwrap_or(0) as u32;
            let range = args.get("range").and_then(Value::as_str);
            toggle_auto_filter(h, sheet, row, col, range)?;
            Ok(ChangeSet::new(ChangeKind::Cells, "toggleAutoFilter").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("applyColumnFilter", "applyColumnFilter").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = args.get("sheet").and_then(Value::as_u64).unwrap_or(0) as u32;
            let col_id = args.get("colId").and_then(Value::as_u64).unwrap_or(0) as u32;
            let blank = args.get("blank").and_then(Value::as_bool).unwrap_or(true);
            let values = args
                .get("values")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            apply_column_filter(h, sheet, col_id, blank, values)?;
            Ok(ChangeSet::new(ChangeKind::Cells, "applyColumnFilter").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("clearAutoFilter", "clearAutoFilter").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = args.get("sheet").and_then(Value::as_u64).unwrap_or(0) as u32;
            clear_auto_filter(h, sheet)?;
            Ok(ChangeSet::new(ChangeKind::Cells, "clearAutoFilter").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("reapplyAutoFilter", "reapplyAutoFilter").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = args.get("sheet").and_then(Value::as_u64).unwrap_or(0) as u32;
            apply_visibility_from_filter(h, sheet)?;
            h.dirty_sheets.insert(sheet);
            h.all_formulas_stale = true;
            Ok(ChangeSet::new(ChangeKind::Cells, "reapplyAutoFilter").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("sortRange", "sortRange").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = args.get("sheet").and_then(Value::as_u64).unwrap_or(0) as u32;
            let row = args.get("row").and_then(Value::as_u64).unwrap_or(0) as u32;
            let col = args.get("col").and_then(Value::as_u64).unwrap_or(0) as u32;
            let range = args.get("range").and_then(Value::as_str);
            let ascending = args
                .get("ascending")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            sort_range(h, sheet, row, col, range, ascending)?;
            Ok(ChangeSet::new(ChangeKind::Cells, "sortRange").with_sheet(sheet))
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorSession, SelectionTarget};
    use crate::engine_api::visible_cell_text_tsv_dense;
    use std::path::PathBuf;

    fn open_sample_session() -> (Vec<u8>, EditorSession) {
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/sample.xlsx");
        let bytes = std::fs::read(&path).expect("sample.xlsx");
        let session = EditorSession::open(&bytes).expect("open sample.xlsx");
        (bytes, session)
    }

    fn seed_table(session: &mut EditorSession, sheet: u32) {
        let rows = [
            ("Item", "Qty", "Calc"),
            ("Cherry", "30", "=B2*2"),
            ("Apple", "10", "=B3*2"),
            ("", "20", "=B4*2"),
            ("Banana", "40", "=B5*2"),
        ];
        for (r, (a, b, c)) in rows.iter().enumerate() {
            for (col, text) in [a, b, c].into_iter().enumerate() {
                session
                    .apply_raw(
                        "setCellInput",
                        json!({ "sheet": sheet, "row": r, "col": col, "text": text }),
                    )
                    .expect("seed cell");
            }
        }
    }

    #[test]
    fn catches_toggle_filter_menu_apply_clear_copy_undo_roundtrip() {
        // Catches: AutoFilter toggle, discrete/blank filtering, visible-only copy, undo, and XML roundtrip.
        let (bytes, mut session) = open_sample_session();
        session
            .dispatch_chrome("sheet.insert", &SelectionTarget::cell(0, 0, 0))
            .expect("add sheet");
        seed_table(&mut session, 1);

        // Toggle AutoFilter from empty cell outside the table -> falls back to used_range.
        session
            .dispatch_chrome("data.filter", &SelectionTarget::cell(1, 40, 10))
            .expect("toggle filter on");
        let af = session.host().sheets[1]
            .auto_filter
            .as_ref()
            .expect("autoFilter enabled");
        assert_eq!(af.range.start.row, 0);
        assert_eq!(af.range.start.col, 0);

        // Menu on col 0 lists distinct values + hasBlanks.
        let menu = autofilter_menu_json(
            &session.host().workbook,
            &session.host().sheets[1],
            1,
            Some(&session.host().sheets),
            0,
        )
        .expect("menu");
        assert_eq!(menu["hasBlanks"], true);
        let vals: Vec<&str> = menu["values"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["val"].as_str().unwrap())
            .collect();
        assert_eq!(vals, vec!["Apple", "Banana", "Cherry"]);

        // Filter to only "Apple" (excluding blanks).
        session
            .apply_raw(
                "applyColumnFilter",
                json!({ "sheet": 1, "colId": 0, "blank": false, "values": ["Apple"] }),
            )
            .expect("apply filter");
        assert!(is_row_hidden(&session.host().sheets[1], 1));
        assert!(!is_row_hidden(&session.host().sheets[1], 2));
        assert!(is_row_hidden(&session.host().sheets[1], 3));
        assert!(is_row_hidden(&session.host().sheets[1], 4));

        // Visible-only copy skips hidden rows (only header + Apple row).
        let tsv = visible_cell_text_tsv_dense(
            &session.host().workbook,
            &session.host().sheets[1],
            1,
            &session.host().sheets,
            "A1:B5",
        )
        .expect("visible tsv");
        assert_eq!(tsv, "Item\tQty\nApple\t10");

        // Re-selecting all values on a column without blanks clears filterColumn cleanly.
        session
            .apply_raw(
                "applyColumnFilter",
                json!({ "sheet": 1, "colId": 1, "blank": false, "values": ["10"] }),
            )
            .expect("col 1 filter");
        assert_eq!(
            session.host().sheets[1]
                .auto_filter
                .as_ref()
                .unwrap()
                .filter_columns
                .len(),
            2
        );
        session
            .apply_raw(
                "applyColumnFilter",
                json!({ "sheet": 1, "colId": 1, "blank": false, "values": ["10", "20", "30", "40"] }),
            )
            .expect("col 1 all selected");
        assert_eq!(
            session.host().sheets[1]
                .auto_filter
                .as_ref()
                .unwrap()
                .filter_columns
                .len(),
            1
        );

        // Save roundtrip preserves <autoFilter> and hidden rows.
        let saved = session.save(&bytes).expect("save");
        let reopened = EditorSession::open(&saved).expect("reopen");
        assert!(reopened.host().sheets[1].auto_filter.is_some());
        assert!(is_row_hidden(&reopened.host().sheets[1], 1));
        assert!(!is_row_hidden(&reopened.host().sheets[1], 2));

        // Undo reverts filter in one step, then clear/toggle off unhides rows.
        session
            .dispatch_chrome("edit.undo", &SelectionTarget::cell(1, 0, 0))
            .expect("undo col 1 clear");
        session
            .dispatch_chrome("edit.undo", &SelectionTarget::cell(1, 0, 0))
            .expect("undo col 1 filter");
        session
            .dispatch_chrome("edit.undo", &SelectionTarget::cell(1, 0, 0))
            .expect("undo col 0 filter");
        assert!(!is_row_hidden(&session.host().sheets[1], 1));
        assert!(session.host().sheets[1].auto_filter.is_some());

        // Clear filter leaves arrows on; toggle off removes arrows and unhides rows.
        session
            .apply_raw(
                "applyColumnFilter",
                json!({ "sheet": 1, "colId": 0, "blank": true, "values": ["Banana"] }),
            )
            .expect("filter banana");
        assert!(is_row_hidden(&session.host().sheets[1], 2));
        session
            .dispatch_chrome("data.filter-clear", &SelectionTarget::cell(1, 0, 0))
            .expect("clear");
        assert!(!is_row_hidden(&session.host().sheets[1], 2));
        assert!(session.host().sheets[1].auto_filter.is_some());
        session
            .dispatch_chrome("data.filter", &SelectionTarget::cell(1, 0, 0))
            .expect("toggle off");
        assert!(session.host().sheets[1].auto_filter.is_none());
    }

    #[test]
    fn catches_sort_keeps_header_translates_formulas_and_skips_hidden_rows() {
        // Catches: sort moving header row, breaking relative formulas, or moving hidden rows.
        let (bytes, mut session) = open_sample_session();
        // Clear sample cells below row 4 by starting from a blanked A1:C5 region after row 5 empty?
        // Actually sample.xlsx has 30 rows, so let's sort a fresh sheet we add!
        session
            .dispatch_chrome("sheet.insert", &SelectionTarget::cell(0, 0, 0))
            .expect("add sheet");
        let rows = [
            ("Name", "Score", "Double"),
            ("Zoe", "30", "=B2*2"),
            ("Amy", "10", "=B3*2"),
            ("Hidden", "5", "=B4*2"),
            ("Ben", "20", "=B5*2"),
        ];
        for (r, (a, b, c)) in rows.iter().enumerate() {
            for (col, text) in [a, b, c].into_iter().enumerate() {
                session
                    .apply_raw(
                        "setCellInput",
                        json!({ "sheet": 1, "row": r, "col": col, "text": text }),
                    )
                    .expect("seed");
            }
        }
        session
            .dispatch_chrome("data.filter", &SelectionTarget::cell(1, 0, 0))
            .expect("filter on");
        // Hide "Hidden" row (row index 3) via column filter.
        session
            .apply_raw(
                "applyColumnFilter",
                json!({ "sheet": 1, "colId": 0, "blank": false, "values": ["Zoe", "Amy", "Ben"] }),
            )
            .expect("hide row 3");
        assert!(is_row_hidden(&session.host().sheets[1], 3));

        // Sort ascending on column 0.
        session
            .dispatch_chrome("data.sort-asc", &SelectionTarget::cell(1, 1, 0))
            .expect("sort asc");

        let cell_str = |s: &EditorSession, r: u32, c: u32| -> String {
            let sh = &s.host().sheets[1];
            let idx = CellIndex::build(sh);
            displayed_cell_text(
                &s.host().workbook,
                sh,
                &idx,
                r,
                c,
                1,
                Some(&s.host().sheets),
            )
        };
        assert_eq!(cell_str(&session, 0, 0), "Name"); // header stays put
        assert_eq!(cell_str(&session, 1, 0), "Amy");
        assert_eq!(cell_str(&session, 2, 0), "Ben");
        assert_eq!(cell_str(&session, 3, 0), "Hidden"); // hidden row stayed at row 3
        assert_eq!(cell_str(&session, 4, 0), "Zoe");
        assert_eq!(
            session.input_text(1, 1, 2),
            "=B2*2",
            "Amy's formula moved from row 3 to row 2 (index 1)"
        );
        assert_eq!(
            session.input_text(1, 4, 2),
            "=B5*2",
            "Zoe's formula moved from row 2 to row 5 (index 4)"
        );

        // One undo restores original row order.
        session
            .dispatch_chrome("edit.undo", &SelectionTarget::cell(1, 0, 0))
            .expect("undo sort");
        assert_eq!(cell_str(&session, 1, 0), "Zoe");
        assert_eq!(cell_str(&session, 2, 0), "Amy");

        // Sort descending and save roundtrip.
        session
            .dispatch_chrome("data.sort-desc", &SelectionTarget::cell(1, 1, 0))
            .expect("sort desc");
        assert_eq!(cell_str(&session, 1, 0), "Zoe");
        assert_eq!(cell_str(&session, 2, 0), "Ben");
        assert_eq!(cell_str(&session, 4, 0), "Amy");
        let saved = session.save(&bytes).expect("save");
        let reopened = EditorSession::open(&saved).expect("reopen");
        let sh = &reopened.host().sheets[1];
        let idx = CellIndex::build(sh);
        assert_eq!(
            displayed_cell_text(
                &reopened.host().workbook,
                sh,
                &idx,
                1,
                0,
                1,
                Some(&reopened.host().sheets)
            ),
            "Zoe"
        );
    }
}
