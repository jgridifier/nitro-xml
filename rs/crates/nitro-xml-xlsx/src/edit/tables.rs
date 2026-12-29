// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/edit/tables.ts (createTable, nextTableName)
// and src/core/xlsx/edit/table-header-names.ts (uniqueHeaders); the header detection, the
// refusals, the region expansion and Convert to Range follow Excel and are not upstream.
// Changes listed in PROVENANCE.md.
//! Format as Table (Ctrl+T) and Convert to Range as edit commands.
//!
//! `createTable` makes one table from a range in one undo step: it expands a single cell to its
//! current region, detects a header row the way Excel does, inserts `Column1..N` headers when there
//! is none (shifting the cells below down, as Excel inserts a row), names the table `Table1`,
//! `Table2`, ... and gives it the chosen built-in style with banded rows and filter buttons.
//! `convertTableToRange` removes the table and keeps its look as direct cell formatting.
//!
//! Refused with an [`EditError`], never worked around: a range that overlaps another table, a
//! merged cell, a PivotTable or the sheet's own filter; a single empty cell with no data around it.
//! Converting a table writes the structured references formulas make to it as cell references.

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use crate::address::{format_range, parse_range, MAX_COL, MAX_ROW};
use crate::display_text::{display_text, Cell};
use crate::model::{CellAddress, CellRange, DumpCellValue};
use crate::numfmt::CellValue;
use crate::sheet_access::{dump_value_to_cell_value, used_range};
use crate::styles::style_at;
use crate::table::{live_tables, Table};
use crate::table_style::{look_for_table, parse_style_name, under_cell_style};

use super::cells::{ensure_cell, set_style_id, write_value};
use super::host::XlsxHost;
use super::shift::{host_mut, sheet_err};
use super::shift_cells::{shift_cell_block, CellShift};
use super::style_patch::intern_style;

/// The style a new table gets, as in Excel.
pub const DEFAULT_TABLE_STYLE: &str = "TableStyleMedium2";

/// Most cells Convert to Range bakes the style into (it writes every cell of the table).
const CONVERT_CELL_CAP: u64 = 200_000;

/// The codes a refused table command leads its error with, so the host can show the plain message.
/// (`pivot_*` refusals come through [`crate::pivot::PIVOT_REFUSAL_CODES`].)
pub const TABLE_REFUSAL_CODES: &[&str] = &[
    "table_range",
    "table_no_data",
    "table_overlap",
    "table_merged",
    "table_filter",
    "table_style",
    "table_not_found",
    "table_header_row",
    "table_last_row",
    "table_totals_row",
    "table_name",
    "table_name_taken",
    "table_too_large",
];

fn refuse(code: &'static str, message: &str) -> EditError {
    EditError::refused(code, message)
}

/// Unique header names: blanks become `ColumnN`, repeats get a number suffix (`Name2`), compared
/// case-insensitively, as upstream and Excel do.
pub fn unique_headers(texts: &[String]) -> Vec<String> {
    let mut used: HashSet<String> = HashSet::new();
    texts
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let trimmed = text.trim();
            let base = if trimmed.is_empty() {
                format!("Column{}", i + 1)
            } else {
                trimmed.to_owned()
            };
            if used.insert(base.to_lowercase()) {
                return base;
            }
            let mut n = 2;
            loop {
                let candidate = format!("{base}{n}");
                if used.insert(candidate.to_lowercase()) {
                    return candidate;
                }
                n += 1;
            }
        })
        .collect()
}

/// Lower-cased names no new table may take: every live table's names and every defined name.
fn taken_names(host: &XlsxHost) -> HashSet<String> {
    host.sheets
        .iter()
        .flat_map(live_tables)
        .flat_map(|t| [t.name.to_lowercase(), t.display_name.to_lowercase()])
        .chain(
            host.workbook
                .defined_names
                .iter()
                .map(|n| n.name.to_lowercase()),
        )
        .collect()
}

fn first_free_name(taken: &HashSet<String>) -> String {
    (1..)
        .map(|n| format!("Table{n}"))
        .find(|name| !taken.contains(&name.to_lowercase()))
        .expect("an unused table name exists")
}

/// `Table1`, `Table2`, ...: the first name no table (live or not yet saved) and no defined name uses.
pub fn next_table_name(host: &XlsxHost) -> String {
    first_free_name(&taken_names(host))
}

/// Copies of `tables` for a duplicated sheet: new tables (written as new parts) under fresh names
/// and ids, as Excel names the tables of a copied sheet.
pub fn duplicate_tables(host: &XlsxHost, tables: &[Table]) -> Vec<Table> {
    let mut taken = taken_names(host);
    let mut id = next_table_id(host);
    tables
        .iter()
        .filter(|t| !t.removed)
        .map(|t| {
            let name = first_free_name(&taken);
            taken.insert(name.to_lowercase());
            let copy = Table {
                id,
                name: name.clone(),
                display_name: name,
                part_name: None,
                ..t.clone()
            };
            id += 1;
            copy
        })
        .collect()
}

/// `formula` naming the copies (`names`: old name, new name) in place of the tables of the sheet it was copied from;
/// `None` when it names none of them.
pub(super) fn with_copies(formula: &str, names: &[(String, String)]) -> Option<String> {
    let mut out: Option<String> = None;
    for (old, new) in names {
        out = super::table_refs::rename_table(out.as_deref().unwrap_or(formula), old, new).or(out);
    }
    out
}

/// The formulas of a duplicated sheet, pointed at its own tables.
pub(super) fn point_at_copies(cells: &mut [crate::model::DumpCell], names: &[(String, String)]) {
    if names.is_empty() {
        return;
    }
    // A table's column holds one formula word for word, so each text is rewritten once.
    let mut known: HashMap<String, String> = HashMap::new();
    for formula in cells.iter_mut().filter_map(|c| c.formula.as_mut()) {
        if let Some(next) = known.get(formula.as_str()) {
            formula.clone_from(next);
        } else if let Some(next) = with_copies(formula, names) {
            known.insert(std::mem::replace(formula, next.clone()), next);
        }
    }
}

fn next_table_id(host: &XlsxHost) -> u32 {
    host.sheets
        .iter()
        .flat_map(live_tables)
        .map(|t| t.id)
        .max()
        .unwrap_or(0)
        + 1
}

fn normalized(r: CellRange) -> CellRange {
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

pub(super) fn cell_text(
    host: &XlsxHost,
    sheet: &crate::model::ActiveWorksheet,
    row: u32,
    col: u32,
) -> String {
    sheet
        .find_cell_pos(row, col)
        .map(|i| &sheet.cells[i])
        .map(|c| {
            display_text(
                &host.workbook,
                Some(&Cell {
                    value: dump_value_to_cell_value(&c.value),
                    style_id: c.style_id,
                    rich_text: c.rich_text().cloned(),
                }),
            )
        })
        .unwrap_or_default()
}

fn cell_has_content(
    host: &XlsxHost,
    sheet: &crate::model::ActiveWorksheet,
    row: u32,
    col: u32,
) -> bool {
    !cell_text(host, sheet, row, col).is_empty()
}

/// The range a Create Table acts on: the selected range (whole rows and columns clipped to the
/// used range), or, for one cell, the current region around it.
pub fn resolve_range(
    host: &mut XlsxHost,
    sheet_index: u32,
    selection: &str,
) -> Result<CellRange, EditError> {
    let parsed = parse_range(selection).map(normalized).ok_or_else(|| {
        refuse(
            "table_range",
            &format!("`{selection}` is not a cell range."),
        )
    })?;
    host.sheet_mut(sheet_index)
        .map_err(sheet_err)?
        .ensure_cell_pos();
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let single = parsed.start == parsed.end;
    let no_data = || {
        refuse(
            "table_no_data",
            "There is no data to make a table from. Select the cells you want in the table.",
        )
    };
    if single {
        let region = crate::render::current_region(&host.workbook, sheet, parsed.start);
        if region.start == region.end
            && !cell_has_content(host, sheet, parsed.start.row, parsed.start.col)
        {
            return Err(no_data());
        }
        return Ok(region);
    }
    let mut out = parsed;
    let whole_rows = out.start.row == 0 && out.end.row == MAX_ROW;
    let whole_cols = out.start.col == 0 && out.end.col == MAX_COL;
    if whole_rows || whole_cols {
        let used = used_range(sheet).ok_or_else(no_data)?;
        if whole_rows {
            out.start.row = used.start.row;
            out.end.row = used.end.row;
        }
        if whole_cols {
            out.start.col = used.start.col;
            out.end.col = used.end.col;
        }
    }
    Ok(out)
}

/// Excel's guess at whether the first row is a header row: it is when every cell of the first row
/// is text and the row below it is not all text (a number, a date, a blank).
pub fn detect_headers(
    host: &XlsxHost,
    sheet: &crate::model::ActiveWorksheet,
    range: &CellRange,
) -> bool {
    if range.end.row <= range.start.row {
        return false;
    }
    let is_text = |row: u32, col: u32| {
        sheet.find_cell_pos(row, col).is_some_and(
            |i| matches!(&sheet.cells[i].value, DumpCellValue::String(s) if !s.trim().is_empty()),
        )
    };
    let _ = host;
    let cols = range.start.col..=range.end.col;
    let first_all_text = cols.clone().all(|c| is_text(range.start.row, c));
    let below_all_text = cols.clone().all(|c| is_text(range.start.row + 1, c));
    first_all_text && !below_all_text
}

fn check_range(host: &XlsxHost, sheet_index: u32, range: &CellRange) -> Result<(), EditError> {
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let overlaps = |a: &CellRange| {
        a.start.row <= range.end.row
            && a.end.row >= range.start.row
            && a.start.col <= range.end.col
            && a.end.col >= range.start.col
    };
    crate::pivot::refuse_pivot_range(sheet, range)?;
    if live_tables(sheet).any(|t| overlaps(&t.range)) {
        return Err(refuse(
            "table_overlap",
            "A table can't overlap another table. Select cells outside the existing table.",
        ));
    }
    if sheet.merges.iter().any(overlaps) {
        return Err(refuse(
            "table_merged",
            "A table can't contain merged cells. Unmerge the cells first.",
        ));
    }
    if sheet
        .auto_filter
        .as_ref()
        .is_some_and(|af| overlaps(&af.range))
    {
        return Err(refuse(
            "table_filter",
            "The sheet's filter covers these cells. Turn the filter off first; the table brings its own filter buttons.",
        ));
    }
    Ok(())
}

/// What the Create Table dialog opens with: the range Excel would use for `selection`, whether it
/// guesses the first row is a header row, and the name the table would get. Changes nothing.
pub fn detect_json(
    host: &mut XlsxHost,
    sheet_index: u32,
    selection: &str,
) -> Result<Value, EditError> {
    let range = resolve_range(host, sheet_index, selection)?;
    check_range(host, sheet_index, &range)?;
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    Ok(json!({
        "sheet": sheet_index,
        "range": format_range(&range),
        "hasHeaders": detect_headers(host, sheet, &range),
        "name": next_table_name(host),
    }))
}

/// Make a table of `selection` (see [`resolve_range`]); `headers` `None` detects the header row.
pub fn create_table(
    host: &mut XlsxHost,
    sheet_index: u32,
    selection: &str,
    headers: Option<bool>,
    style: &str,
) -> Result<(), EditError> {
    if parse_style_name(style).is_none() {
        return Err(refuse(
            "table_style",
            &format!("`{style}` is not a built-in table style."),
        ));
    }
    let mut range = resolve_range(host, sheet_index, selection)?;
    check_range(host, sheet_index, &range)?;
    let has_headers = match headers {
        Some(h) => h,
        None => detect_headers(host, host.sheet(sheet_index).map_err(sheet_err)?, &range),
    };
    if !has_headers {
        // Excel inserts the header row above the data: the cells of these columns move down one.
        let row = CellRange {
            start: range.start,
            end: CellAddress {
                row: range.start.row,
                col: range.end.col,
            },
        };
        shift_cell_block(host, sheet_index, &row, CellShift::Down, true)?;
        range.end.row += 1;
    }
    let width = (range.end.col - range.start.col + 1) as usize;
    host.sheet_mut(sheet_index)
        .map_err(sheet_err)?
        .ensure_cell_pos();
    let texts: Vec<String> = {
        let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
        (0..width as u32)
            .map(|i| {
                if has_headers {
                    cell_text(host, sheet, range.start.row, range.start.col + i)
                } else {
                    String::new()
                }
            })
            .collect()
    };
    let names = unique_headers(&texts);
    for (i, name) in names.iter().enumerate() {
        let col = range.start.col + i as u32;
        let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
        let unchanged = sheet.find_cell_pos(range.start.row, col).is_some_and(|p| {
            matches!(&sheet.cells[p].value, DumpCellValue::String(s) if **s == **name)
                && sheet.cells[p].formula.is_none()
        });
        if !unchanged {
            write_value(
                host,
                sheet_index,
                range.start.row,
                col,
                &CellValue::Text(name.clone()),
            )?;
        }
    }
    let columns = range.clone();
    let name = next_table_name(host);
    let table = Table {
        id: next_table_id(host),
        display_name: name.clone(),
        name,
        range,
        header_row: true,
        totals_row: false,
        column_ids: (1..=names.len() as u32).collect(),
        columns: names,
        style_name: Some(style.to_owned()),
        show_row_stripes: true,
        show_column_stripes: false,
        show_first_column: false,
        show_last_column: false,
        auto_filter: true,
        filter_columns: Vec::new(),
        sort_state: None,
        part_edited: false,
        part_name: None,
        removed: false,
    };
    host.sheet_mut(sheet_index)
        .map_err(sheet_err)?
        .tables
        .push(table);
    super::autosize::fit_headers(host, sheet_index, &columns)?;
    host.dirty_sheets.insert(sheet_index);
    Ok(())
}

/// Convert the table at (`row`, `col`) back to a plain range. The table style stays as the cells'
/// own formatting (what the cells looked like is what they keep), the filter buttons go.
pub fn convert_to_range(
    host: &mut XlsxHost,
    sheet_index: u32,
    row: u32,
    col: u32,
) -> Result<(), EditError> {
    let (index, table) = {
        let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
        sheet
            .tables
            .iter()
            .enumerate()
            .find(|(_, t)| !t.removed && t.contains(row, col))
            .map(|(i, t)| (i, t.clone()))
            .ok_or_else(|| {
                refuse(
                    "table_not_found",
                    "Select a cell in the table you want to convert to a range.",
                )
            })?
    };
    let r = &table.range;
    let cells = u64::from(r.end.row - r.start.row + 1) * u64::from(r.end.col - r.start.col + 1);
    if cells > CONVERT_CELL_CAP {
        return Err(refuse(
            "table_too_large",
            &format!(
                "{} has more than {CONVERT_CELL_CAP} cells; converting it would write all of them.",
                table.display_name
            ),
        ));
    }
    if let Some(look) = look_for_table(&table) {
        host.sheet_mut(sheet_index)
            .map_err(sheet_err)?
            .ensure_cell_pos();
        for r_ in r.start.row..=r.end.row {
            for c in r.start.col..=r.end.col {
                let Some(diff) = look.style_at(&table, r_, c) else {
                    continue;
                };
                let current = {
                    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
                    super::cells::cell_style_id(sheet, r_, c)
                };
                let base = style_at(&host.workbook.styles, current).clone();
                let normal = host.workbook.styles.first().map(|s| &s.font);
                let diff = under_cell_style(&diff, &base, normal);
                let mut next = base.clone();
                if let Some(fill) = diff.fill {
                    next.fill = fill;
                }
                if let Some(border) = diff.border {
                    next.border.top = border.top.or(next.border.top);
                    next.border.bottom = border.bottom.or(next.border.bottom);
                    next.border.left = border.left.or(next.border.left);
                    next.border.right = border.right.or(next.border.right);
                }
                if let Some(font) = diff.font {
                    if font.bold.is_some() {
                        next.font.bold = font.bold;
                    }
                    if font.color.is_some() {
                        next.font.color = font.color;
                    }
                }
                if next == base {
                    continue;
                }
                let id = intern_style(&mut host.workbook.styles, &mut host.style_cache, next);
                let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
                set_style_id(ensure_cell(sheet, r_, c), id);
                host.mark_touched(sheet_index, r_, c);
            }
        }
        host.styles_dirty = true;
    }
    references_to_cells(host, sheet_index, &table);
    host.sheet_mut(sheet_index).map_err(sheet_err)?.tables[index].removed = true;
    host.dirty_sheets.insert(sheet_index);
    Ok(())
}

/// Write every reference to `table` in the workbook's formulas and names as the cells it stands for.
fn references_to_cells(host: &mut XlsxHost, sheet_index: u32, table: &Table) {
    let Some(name) = host
        .sheets
        .get(sheet_index as usize)
        .map(|s| s.name.clone())
    else {
        return;
    };
    let prefix = format!("{}!", super::sheet_refs::quote_sheet(&name));
    let mut touched: Vec<(u32, u32, u32)> = Vec::new();
    for (index, sheet) in host.sheets.iter_mut().enumerate() {
        let own = index as u32 == sheet_index;
        let prefix = if own { "" } else { &prefix };
        for cell in &mut sheet.cells {
            let home = own && table.contains(cell.row, cell.col);
            if let Some(next) = cell
                .formula
                .as_deref()
                .and_then(|f| super::table_refs::to_cells(f, table, prefix, cell.row, home))
            {
                cell.formula = Some(next);
                touched.push((index as u32, cell.row, cell.col));
            }
        }
    }
    for (index, row, col) in touched {
        host.mark_touched(index, row, col);
        host.dirty_sheets.insert(index);
    }
    for defined in &mut host.workbook.defined_names {
        if let Some(next) =
            super::table_refs::to_cells(&defined.formula, table, &prefix, u32::MAX, false)
        {
            defined.formula = next;
            host.workbook_dirty = true;
        }
    }
}

fn arg_u32(args: &Value, key: &str) -> Result<u32, EditError> {
    args.get(key)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| EditError::Other {
            message: format!("missing or invalid `{key}`"),
        })
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, EditError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| EditError::Other {
            message: format!("missing or invalid `{key}`"),
        })
}

/// `createTable` and `convertTableToRange`. Both snapshot the whole workbook (`ChangeKind::Sheets`),
/// so one command is one undo step however many cells it moves or restyles.
pub fn register_table_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("createTable", "createTable").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            let range = arg_str(args, "range")?;
            let headers = match args.get("headers") {
                None | Some(Value::Null) => None,
                Some(Value::Bool(b)) => Some(*b),
                Some(_) => {
                    return Err(EditError::Other {
                        message: "`headers` must be true or false".into(),
                    })
                }
            };
            let style = match args.get("style") {
                None | Some(Value::Null) => DEFAULT_TABLE_STYLE,
                Some(Value::String(s)) => s.as_str(),
                Some(_) => {
                    return Err(EditError::Other {
                        message: "`style` must be a table style name".into(),
                    })
                }
            };
            create_table(h, sheet, range, headers, style)?;
            Ok(ChangeSet::new(ChangeKind::Sheets, "createTable").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("convertTableToRange", "convertTableToRange").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            convert_to_range(h, sheet, arg_u32(args, "row")?, arg_u32(args, "col")?)?;
            Ok(ChangeSet::new(ChangeKind::Sheets, "convertTableToRange").with_sheet(sheet))
        }),
    );
    super::table_filter::register(registry);
    super::table_design::register(registry);
}
