// SPDX-License-Identifier: MIT
//! Table Design: a table's name, size, total row, stripes and filter buttons (`setTableOptions`), and what the tab
//! shows for the table under the active cell ([`options_json`]).

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError, EditScope};
use serde_json::{json, Map, Value};

use crate::address::{format_range, parse_range};
use crate::formula::StructuredRef;
use crate::model::{ActiveWorksheet, CellAddress, CellRange, DumpCellValue};
use crate::numfmt::CellValue;
use crate::slicer::{Slicer, SlicerSource};
use crate::table::{live_tables, Table};

use super::cells::{get_cell, write_input, write_value};
use super::filter::req_u32;
use super::host::{XlsxHost, TABLES_PART};
use super::shift::{host_mut, sheet_err};
use super::shift_cells::{shift_cell_block, CellShift};
use super::table_live::{
    fill_rows, free_column_name, free_for_table, is_blank, next_column_id, plan_headers,
    remap_filters,
};
use super::table_refs::{rename_table, structured_text};

fn refuse(code: &'static str, message: String) -> EditError {
    EditError::refused(code, message)
}

/// The look options: only the table's part changes, never a cell or a value.
const LOOK: &[&str] = &["bandedRows", "bandedColumns", "firstColumn", "lastColumn"];
/// Every option `setTableOptions` takes.
const OPTIONS: &[&str] = &[
    "name",
    "range",
    "headerRow",
    "totalsRow",
    "filterButton",
    "bandedRows",
    "bandedColumns",
    "firstColumn",
    "lastColumn",
];

/// What undo of a `setTableOptions` has to put back, by what it asks for.
pub fn scopes(args: &Value, sheet: u32) -> (ChangeKind, Vec<EditScope>) {
    let has = |key: &str| args.get(key).is_some_and(|v| !v.is_null());
    if ["name", "range", "headerRow", "totalsRow"]
        .into_iter()
        .any(has)
    {
        (ChangeKind::Sheets, vec![EditScope::Workbook])
    } else if has("filterButton") {
        (ChangeKind::Structure, vec![EditScope::Sheet { sheet }])
    } else {
        let parts = vec![TABLES_PART.to_owned()];
        (ChangeKind::Format, vec![EditScope::Parts { sheet, parts }])
    }
}

/// Whether a `setTableOptions` changes only how the table looks.
pub fn only_look(args: &Value) -> bool {
    OPTIONS
        .iter()
        .filter(|key| args.get(**key).is_some_and(|v| !v.is_null()))
        .all(|key| LOOK.contains(key))
}

/// What the Table Design tab shows for the table at (`row`, `col`), and what its filter leaves on show.
pub fn options_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<Value> {
    let table = crate::table::table_at(sheet, row, col)?;
    let mut out = options_json(table);
    if let Some((found, total)) = (!table.filter_columns.is_empty())
        .then(|| table.filter_model())
        .flatten()
        .and_then(|af| super::filter::record_counts_on(sheet, &af))
    {
        out["found"] = format!("{found} of {total} records found").into();
    }
    Some(out)
}

fn options_json(table: &Table) -> Value {
    json!({
        "name": table.display_name,
        "range": format_range(&table.range),
        "style": table.style_name,
        "headerRow": table.header_row,
        "totalsRow": table.totals_row,
        "filterButton": table.auto_filter,
        "bandedRows": table.show_row_stripes,
        "bandedColumns": table.show_column_stripes,
        "firstColumn": table.show_first_column,
        "lastColumn": table.show_last_column,
    })
}

fn position(sheet: &ActiveWorksheet, row: u32, col: u32) -> Result<usize, EditError> {
    sheet
        .tables
        .iter()
        .position(|t| !t.removed && t.contains(row, col))
        .ok_or_else(|| {
            refuse(
                "table_not_found",
                "Select a cell in the table you want to change.".into(),
            )
        })
}

fn flag(args: &Map<String, Value>, key: &str) -> Result<Option<bool>, EditError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(on)) => Ok(Some(*on)),
        Some(_) => Err(refuse(
            "bad_argument",
            format!("`{key}` must be true or false."),
        )),
    }
}

fn text<'a>(args: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, EditError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.trim())),
        Some(_) => Err(refuse("bad_argument", format!("`{key}` must be text."))),
    }
}

/// `setTableOptions {sheet, row, col, name?, range?, headerRow?, totalsRow?, filterButton?, bandedRows?, bandedColumns?,
/// firstColumn?, lastColumn?}` on the table at (`row`, `col`). Undo puts the whole of it back, so a refusal half way
/// (a taken name after a total row) leaves nothing behind: the session restores its snapshot.
pub fn set_options(
    host: &mut XlsxHost,
    sheet_index: u32,
    (row, col): (u32, u32),
    args: &Map<String, Value>,
) -> Result<(), EditError> {
    let at = position(host.sheet(sheet_index).map_err(sheet_err)?, row, col)?;
    let name = text(args, "name")?;
    let range = text(args, "range")?;
    let header = flag(args, "headerRow")?;
    let totals = flag(args, "totalsRow")?;
    let filter = flag(args, "filterButton")?;
    let look: Vec<(&str, bool)> = LOOK
        .iter()
        .filter_map(|key| flag(args, key).transpose().map(|v| v.map(|v| (*key, v))))
        .collect::<Result<_, _>>()?;
    if name.is_none()
        && range.is_none()
        && header.is_none()
        && totals.is_none()
        && filter.is_none()
        && look.is_empty()
    {
        return Err(refuse(
            "bad_argument",
            format!("Name something to change: {}.", OPTIONS.join(", ")),
        ));
    }
    // What can be refused without touching anything comes first.
    if let Some(name) = name {
        check_name(host, sheet_index, at, name)?;
    }
    if let Some(range) = range {
        resize(host, sheet_index, at, range)?;
    }
    if let Some(on) = header {
        set_header(host, sheet_index, at, on)?;
    }
    if let Some(on) = totals {
        set_totals(host, sheet_index, at, on)?;
    }
    if let Some(name) = name {
        rename(host, sheet_index, at, name);
    }
    if let Some(on) = filter {
        set_filter_button(host, sheet_index, at, on)?;
    }
    let table = &mut host.sheet_mut(sheet_index).map_err(sheet_err)?.tables[at];
    for (key, on) in look {
        match key {
            "bandedRows" => table.show_row_stripes = on,
            "bandedColumns" => table.show_column_stripes = on,
            "firstColumn" => table.show_first_column = on,
            _ => table.show_last_column = on,
        }
    }
    table.part_edited = true;
    host.dirty_sheets.insert(sheet_index);
    Ok(())
}

/// Refuses a name Excel would: malformed, or already a table's or a defined name.
fn check_name(host: &XlsxHost, sheet: u32, at: usize, name: &str) -> Result<(), EditError> {
    if crate::names::validate_name(name).is_err() {
        return Err(refuse(
            "table_name",
            format!("`{name}` can't be a table name. Start with a letter or an underscore, and use letters, numbers, periods and underscores, with no spaces."),
        ));
    }
    let own = &host.sheet(sheet).map_err(sheet_err)?.tables[at];
    let wanted = name.to_lowercase();
    let taken = host
        .sheets
        .iter()
        .flat_map(live_tables)
        .filter(|t| t.id != own.id)
        .any(|t| t.display_name.to_lowercase() == wanted || t.name.to_lowercase() == wanted)
        || host
            .workbook
            .defined_names
            .iter()
            .any(|n| n.name.to_lowercase() == wanted);
    if taken {
        return Err(refuse(
            "table_name_taken",
            format!(
                "`{name}` is already the name of something in this workbook. Pick another name."
            ),
        ));
    }
    Ok(())
}

/// Give the table its new name, and every formula and defined name that uses the old one.
fn rename(host: &mut XlsxHost, sheet: u32, at: usize, name: &str) {
    let Some(old) = host
        .sheets
        .get(sheet as usize)
        .map(|s| s.tables[at].display_name.clone())
        .filter(|old| old != name)
    else {
        return;
    };
    let mut touched: Vec<(u32, u32, u32)> = Vec::new();
    for (index, sheet) in host.sheets.iter_mut().enumerate() {
        for cell in &mut sheet.cells {
            if let Some(next) = cell
                .formula
                .as_deref()
                .and_then(|f| rename_table(f, &old, name))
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
        if let Some(next) = rename_table(&defined.formula, &old, name) {
            defined.formula = next;
            host.workbook_dirty = true;
        }
    }
    if let Some(sheet) = host.sheets.get_mut(sheet as usize) {
        let table = &mut sheet.tables[at];
        table.name = name.to_owned();
        table.display_name = name.to_owned();
    }
}

/// Show or hide the filter buttons. Hiding them clears the table's filter, so no row stays hidden with no way back.
pub(super) fn set_filter_button(
    host: &mut XlsxHost,
    sheet_index: u32,
    at: usize,
    on: bool,
) -> Result<(), EditError> {
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    let table = &mut sheet.tables[at];
    if on && !table.header_row {
        return Err(refuse(
            "table_header_row",
            format!(
                "{} has no header row to put filter buttons on.",
                table.display_name
            ),
        ));
    }
    if table.auto_filter == on {
        return Ok(());
    }
    table.auto_filter = on;
    table.part_edited = true;
    table.sort_state = None;
    let filtered = !std::mem::take(&mut table.filter_columns).is_empty();
    let rows = table.first_data_row()..=table.last_data_row();
    if filtered {
        for row in rows {
            super::filter::set_row_hidden(sheet, row, false);
        }
        host.all_formulas_stale = true;
    }
    host.dirty_sheets.insert(sheet_index);
    Ok(())
}

/// Take the header row away, or bring it back. As Excel: the header cells are emptied and the data stays where it is;
/// turned on again, the names go in the row above when that is empty, else the table moves down a row to make room.
fn set_header(host: &mut XlsxHost, sheet_index: u32, at: usize, on: bool) -> Result<(), EditError> {
    let table = host.sheet(sheet_index).map_err(sheet_err)?.tables[at].clone();
    if table.header_row == on {
        return Ok(());
    }
    let cols = table.range.start.col..=table.range.end.col;
    if !on {
        let sliced = |s: &Slicer| matches!(&s.source, SlicerSource::Table { table: id, .. } if *id == table.id);
        if host.slicers.list.iter().any(sliced) {
            return Err(refuse(
                "table_has_slicer",
                format!(
                    "A slicer filters {}, and it needs the header row. Delete the slicer first.",
                    table.display_name
                ),
            ));
        }
        if table.auto_filter {
            set_filter_button(host, sheet_index, at, false)?;
        }
        // The table lets go of the row first, or emptying it would rename the columns.
        let live = &mut host.sheet_mut(sheet_index).map_err(sheet_err)?.tables[at];
        live.range.start.row += 1;
        live.header_row = false;
        for col in cols {
            write_value(
                host,
                sheet_index,
                table.range.start.row,
                col,
                &CellValue::Blank,
            )?;
        }
        return Ok(());
    }
    let first = table.range.start.row;
    let strip = |row: u32| CellRange {
        start: CellAddress {
            row,
            col: table.range.start.col,
        },
        end: CellAddress {
            row,
            col: table.range.end.col,
        },
    };
    let above = first.checked_sub(1).filter(|&row| {
        host.sheet(sheet_index).is_ok_and(|sheet| {
            cols.clone().all(|c| is_blank(get_cell(sheet, row, c)))
                && free_for_table(sheet, at, &strip(row))
        })
    });
    let row = match above {
        Some(row) => row,
        None => {
            shift_cell_block(host, sheet_index, &strip(first), CellShift::Down, true)?;
            first
        }
    };
    {
        let live = &mut host.sheet_mut(sheet_index).map_err(sheet_err)?.tables[at];
        live.range.start.row = row;
        live.header_row = true;
        live.auto_filter = true;
    }
    for (col, name) in cols.zip(&table.columns) {
        write_value(host, sheet_index, row, col, &CellValue::Text(name.clone()))?;
    }
    Ok(())
}

/// Add a total row under the table ("Total" in its first column, the last column added up), or take it away.
fn set_totals(host: &mut XlsxHost, sheet_index: u32, at: usize, on: bool) -> Result<(), EditError> {
    let table = host.sheet(sheet_index).map_err(sheet_err)?.tables[at].clone();
    if table.totals_row == on {
        return Ok(());
    }
    let strip = |row: u32| CellRange {
        start: CellAddress {
            row,
            col: table.range.start.col,
        },
        end: CellAddress {
            row,
            col: table.range.end.col,
        },
    };
    if !on {
        let row = table.range.end.row;
        {
            let table = &mut host.sheet_mut(sheet_index).map_err(sheet_err)?.tables[at];
            table.range.end.row = row - 1;
            table.totals_row = false;
        }
        // What is below comes up, as it went down when the row was added.
        return shift_cell_block(host, sheet_index, &strip(row), CellShift::Up, false);
    }
    let row = table.range.end.row + 1;
    let (free, numeric) = {
        let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
        let below = strip(row);
        let empty = (below.start.col..=below.end.col).all(|c| is_blank(get_cell(sheet, row, c)));
        let last = table.range.end.col;
        let numeric = (table.first_data_row()..=table.last_data_row()).any(|r| {
            get_cell(sheet, r, last).is_some_and(|c| {
                matches!(
                    c.value,
                    DumpCellValue::Number(_) | DumpCellValue::NumberRaw(_)
                )
            })
        });
        (empty && free_for_table(sheet, at, &below), numeric)
    };
    if !free {
        shift_cell_block(host, sheet_index, &strip(row), CellShift::Down, true)?;
    }
    {
        let table = &mut host.sheet_mut(sheet_index).map_err(sheet_err)?.tables[at];
        table.range.end.row = row;
        table.totals_row = true;
    }
    let (first, last) = (table.range.start.col, table.range.end.col);
    if last > first {
        write_value(
            host,
            sheet_index,
            row,
            first,
            &CellValue::Text("Total".into()),
        )?;
    }
    // As Excel: the last column is added up, or counted when it holds no number.
    let column = StructuredRef {
        table: None,
        specials: Vec::new(),
        column: table.columns.last().cloned(),
        column2: None,
    };
    let function = if numeric { 109 } else { 103 };
    let formula = format!(
        "=SUBTOTAL({function},{})",
        structured_text(&table.display_name, &column)
    );
    write_input(host, sheet_index, row, last, &formula)?;
    // The total reads in its column's number format.
    let format = {
        let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
        get_cell(sheet, table.last_data_row(), last)
            .and_then(|c| c.style_id)
            .filter(|id| *id != 0 && numeric)
    };
    if let Some(style) = format {
        let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
        let cell = super::cells::ensure_cell(sheet, row, last);
        if cell.style_id.is_none_or(|id| id == 0) {
            super::cells::set_style_id(cell, style);
        }
    }
    Ok(())
}

/// The row under the last data row of the table at `at`, over its columns: where Tab in the last cell adds one.
fn next_row(table: &Table) -> CellRange {
    let row = table.last_data_row() + 1;
    CellRange {
        start: CellAddress {
            row,
            col: table.range.start.col,
        },
        end: CellAddress {
            row,
            col: table.range.end.col,
        },
    }
}

/// Whether the table can take in the row under it as it is, with nothing to move out of the way.
fn row_is_free(sheet: &ActiveWorksheet, at: usize) -> bool {
    let table = &sheet.tables[at];
    let strip = next_row(table);
    !table.totals_row
        && (strip.start.col..=strip.end.col)
            .all(|col| is_blank(get_cell(sheet, strip.start.row, col)))
        && free_for_table(sheet, at, &strip)
}

/// Whether (`row`, `col`) is a table's last data cell with something under the table to move before it can grow.
pub fn new_row_moves_cells(host: &XlsxHost, sheet_index: u32, row: u32, col: u32) -> bool {
    host.sheet(sheet_index).is_ok_and(|sheet| {
        position(sheet, row, col).is_ok_and(|at| {
            let table = &sheet.tables[at];
            row == table.last_data_row() && col == table.range.end.col && !row_is_free(sheet, at)
        })
    })
}

/// What undo of `addTableRow` has to put back.
pub fn add_row_scopes(
    host: &XlsxHost,
    sheet_index: u32,
    row: u32,
    col: u32,
) -> Result<(ChangeKind, Vec<EditScope>), EditError> {
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let at = position(sheet, row, col)?;
    if !row_is_free(sheet, at) {
        return Ok((ChangeKind::Sheets, vec![EditScope::Workbook]));
    }
    Ok((
        ChangeKind::Cells,
        vec![
            EditScope::Cells {
                sheet: sheet_index,
                ranges: vec![format_range(&next_row(&sheet.tables[at]))],
            },
            EditScope::Parts {
                sheet: sheet_index,
                parts: vec![TABLES_PART.to_owned()],
            },
        ],
    ))
}

/// Add an empty row at the end of the table's data, as Tab in its last cell does: it takes the column formulas, and the
/// total row and whatever is under the table move down.
pub fn add_row(host: &mut XlsxHost, sheet_index: u32, at: usize) -> Result<(), EditError> {
    let (table, free) = {
        let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
        (sheet.tables[at].clone(), row_is_free(sheet, at))
    };
    let strip = next_row(&table);
    let row = strip.start.row;
    if !free {
        // The total row counts as what is under the table while it moves.
        let live = &mut host.sheet_mut(sheet_index).map_err(sheet_err)?.tables[at];
        live.range.end.row = row - 1;
        live.totals_row = false;
        shift_cell_block(host, sheet_index, &strip, CellShift::Down, true)?;
    }
    let live = &mut host.sheet_mut(sheet_index).map_err(sheet_err)?.tables[at];
    live.range.end.row = row + u32::from(table.totals_row);
    live.totals_row = table.totals_row;
    live.sort_state = None;
    live.part_edited = true;
    fill_rows(host, sheet_index, at, (row, row), row - 1)?;
    host.dirty_sheets.insert(sheet_index);
    Ok(())
}

/// Resize Table: the header stays in its row, columns the table keeps stay the columns they were, new ones are named by
/// their header cell, and new rows take the column formulas.
fn resize(host: &mut XlsxHost, sheet_index: u32, at: usize, text: &str) -> Result<(), EditError> {
    let bare = text.trim_start_matches('=').replace('$', "");
    let bare = bare.rsplit('!').next().unwrap_or_default();
    let next = parse_range(bare)
        .ok_or_else(|| refuse("table_range", format!("`{text}` is not a range of cells.")))?;
    let old = host.sheet(sheet_index).map_err(sheet_err)?.tables[at].clone();
    if next == old.range {
        return Ok(());
    }
    if old.totals_row {
        return Err(refuse(
            "table_totals_row",
            "Turn off the Total Row before you resize the table.".into(),
        ));
    }
    if next.start.row != old.range.start.row
        || next.start.col > old.range.end.col
        || next.end.col < old.range.start.col
    {
        return Err(refuse(
            "table_range",
            format!(
                "The headers must stay in row {}, and the new range must overlap the table.",
                old.range.start.row + 1
            ),
        ));
    }
    if next.end.row < next.start.row + u32::from(old.header_row) {
        return Err(refuse(
            "table_last_row",
            "A table needs at least one row under its headers.".into(),
        ));
    }
    if !free_for_table(host.sheet(sheet_index).map_err(sheet_err)?, at, &next) {
        return Err(refuse(
            "table_overlap",
            "The new range covers another table, merged cells, a PivotTable or the sheet's filter. Pick cells without them.".into(),
        ));
    }
    let mut table = old.clone();
    table.columns.clear();
    table.column_ids.clear();
    table.range = next.clone();
    table.sort_state = None;
    table.part_edited = true;
    let mut fresh = Vec::new();
    for col in next.start.col..=next.end.col {
        let was = col
            .checked_sub(old.range.start.col)
            .map(|i| i as usize)
            .filter(|i| *i < old.columns.len());
        match was {
            Some(i) => {
                table.columns.push(old.columns[i].clone());
                table
                    .column_ids
                    .push(old.column_ids.get(i).copied().unwrap_or(i as u32 + 1));
            }
            None => {
                fresh.push(table.columns.len());
                table.columns.push(String::new());
                table.column_ids.push(0);
            }
        }
    }
    // Ids of columns that left the table are not given to new ones.
    let next_id = next_column_id(&old);
    for (id, i) in (next_id..).zip(fresh) {
        table.columns[i] = free_column_name(&table.columns);
        table.column_ids[i] = id;
    }
    table.filter_columns = remap_filters(&old.filter_columns, |c| {
        let col = old.range.start.col + c;
        (next.start.col..=next.end.col)
            .contains(&col)
            .then(|| col - next.start.col)
    });
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    sheet.tables[at] = table;
    if let Some(plan) = plan_headers(host, sheet_index) {
        plan.apply(host)?;
    }
    if next.end.row > old.range.end.row {
        let rows = (old.range.end.row + 1, next.end.row);
        fill_rows(host, sheet_index, at, rows, old.range.end.row)?;
    }
    host.all_formulas_stale = true;
    Ok(())
}

pub fn register(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("addTableRow", "addTableRow").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let (row, col) = (req_u32(args, "row")?, req_u32(args, "col")?);
            let at = position(h.sheet(sheet).map_err(sheet_err)?, row, col)?;
            add_row(h, sheet, at)?;
            Ok(ChangeSet::new(ChangeKind::Cells, "addTableRow").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("setTableOptions", "setTableOptions").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let cell = (req_u32(args, "row")?, req_u32(args, "col")?);
            let map = args
                .as_object()
                .ok_or_else(|| refuse("bad_argument", "setTableOptions needs an object.".into()))?;
            set_options(h, sheet, cell, map)?;
            let (kind, _) = scopes(args, sheet);
            Ok(ChangeSet::new(kind, "setTableOptions").with_sheet(sheet))
        }),
    );
}
