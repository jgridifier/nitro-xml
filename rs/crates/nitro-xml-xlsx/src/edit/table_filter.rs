// SPDX-License-Identifier: MIT
//! A table's header menu: filter, sort and restyle a table from its own buttons.
//!
//! The filter lives in the table part (`xl/tables/tableN.xml`, its own `<autoFilter>`), never in the
//! sheet's `<autoFilter>`, so a sheet can carry its own filter and one or more tables at once. The
//! engine is the sheet filter's ([`super::filter`]): [`Table::filter_model`] presents the table as an
//! AutoFilter over its header and data rows (not the totals row), the same plan hides and shows the
//! rows, and the criteria are kept on the table. Sorting is `sortRange` over the table's rows only.
//! Every command is one undo step: the whole sheet is snapshotted, and the snapshot carries the tables.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use crate::address::format_range;
use crate::model::{
    ActiveWorksheet, CellAddress, CellRange, SortCondition, SortState, WorkbookSlice,
};
use crate::table::{live_tables, Table};
use crate::table_style::parse_style_name;
use crate::view::sheets_ref::AllSheetsRef;

use super::cells::{host_mut, sheet_err};
use super::filter::{
    autofilter_menu_json_on, commit_hidden_rows, criteria_from_args, opt_bool,
    plan_column_filter_on, req_u32, ColumnCriteria,
};
use super::host::XlsxHost;
use super::sort::{sort_range, SortLevel, SortRequest};

fn refuse(code: &'static str, message: &str) -> EditError {
    EditError::refused(code, message)
}

/// Where the live table `table_id` of `sheet` is in its table list.
fn position(sheet: &ActiveWorksheet, table_id: u32) -> Result<usize, EditError> {
    sheet
        .tables
        .iter()
        .position(|t| !t.removed && t.id == table_id)
        .ok_or_else(|| {
            refuse(
                "table_not_found",
                "This table is no longer in the workbook.",
            )
        })
}

fn live_table(sheet: &ActiveWorksheet, table_id: u32) -> Result<&Table, String> {
    live_tables(sheet)
        .find(|t| t.id == table_id)
        .ok_or_else(|| "This table is no longer in the workbook.".to_string())
}

/// The table whose header row has (`row`, `col`), and the column's offset in it, for Alt+Down on a header cell.
pub fn header_button_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<(u32, u32)> {
    live_tables(sheet)
        .find(|t| t.auto_filter && t.header_row && row == t.range.start.row && t.contains(row, col))
        .map(|t| (t.id, col - t.range.start.col))
}

/// Menu payload for one column of a table: the sheet filter menu's (`values`, `hasBlanks`, `custom`, ...),
/// plus the table's id and name.
pub fn table_menu_json(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: Option<AllSheetsRef<'_>>,
    table_id: u32,
    col_id: u32,
) -> Result<Value, String> {
    let table = live_table(sheet, table_id)?;
    let af = table
        .filter_model()
        .ok_or_else(|| format!("{} has no filter buttons.", table.display_name))?;
    let mut menu = autofilter_menu_json_on(&af, workbook, sheet, sheet_index, all_sheets, col_id)?;
    menu["table"] = json!(table.id);
    menu["tableName"] = json!(table.display_name);
    Ok(menu)
}

/// Apply one column's criteria (checklist values, a condition, or none) to a table: the rows the
/// table's filter now hides are hidden, and the criteria are kept in the table part.
pub fn apply_table_filter(
    host: &mut XlsxHost,
    sheet_idx: u32,
    table_id: u32,
    col_id: u32,
    criteria: ColumnCriteria,
) -> Result<(), EditError> {
    let (at, plan) = {
        let sheet = host.sheet(sheet_idx).map_err(sheet_err)?;
        let at = position(sheet, table_id)?;
        let table = &sheet.tables[at];
        let af = table.filter_model().ok_or_else(|| {
            refuse(
                "filter_refused",
                &format!("{} has no filter buttons.", table.display_name),
            )
        })?;
        let plan = plan_column_filter_on(
            &af,
            &host.workbook,
            sheet,
            sheet_idx as usize,
            Some(AllSheetsRef::Dense(&host.sheets)),
            col_id,
            criteria,
        )
        .map_err(|message| refuse("filter_refused", &message))?;
        (at, plan)
    };
    let filter_columns = plan.auto_filter.filter_columns.clone();
    let sheet = host.sheet_mut(sheet_idx).map_err(sheet_err)?;
    commit_hidden_rows(sheet, plan);
    let table = &mut sheet.tables[at];
    table.filter_columns = filter_columns;
    table.part_edited = true;
    host.dirty_sheets.insert(sheet_idx);
    // SUBTOTAL and the status bar's counts follow the hidden rows.
    host.mark_filter_readers_stale(sheet_idx);
    Ok(())
}

/// The same in a page that only shows the file: `sheets` are its own copies, and nothing is marked as changed.
pub fn filter_view(
    workbook: &WorkbookSlice,
    sheets: &mut [Option<ActiveWorksheet>],
    sheet_idx: usize,
    table_id: u32,
    col_id: u32,
    criteria: ColumnCriteria,
) -> Result<(), String> {
    let gone = || "This table is no longer in the workbook.".to_owned();
    let plan = {
        let sheet = sheets.get(sheet_idx).and_then(Option::as_ref);
        let sheet = sheet.ok_or_else(gone)?;
        let af = super::slicers::rows_of(live_table(sheet, table_id)?).ok_or_else(gone)?;
        let all = Some(AllSheetsRef::Sparse(sheets));
        plan_column_filter_on(&af, workbook, sheet, sheet_idx, all, col_id, criteria)?
    };
    let sheet = sheets
        .get_mut(sheet_idx)
        .and_then(Option::as_mut)
        .ok_or_else(gone)?;
    let filter_columns = plan.auto_filter.filter_columns.clone();
    commit_hidden_rows(sheet, plan);
    if let Some(table) = sheet.tables.iter_mut().find(|t| t.id == table_id) {
        table.filter_columns = filter_columns;
    }
    Ok(())
}

/// "Filter by Selected Cell's Value" in a table: its own filter, with the buttons switched on when they were off.
pub(super) fn filter_by_cell(
    host: &mut XlsxHost,
    sheet_idx: u32,
    at: usize,
    buttons: bool,
    (row, col): (u32, u32),
) -> Result<(), EditError> {
    let (id, col_id, criteria) = {
        let sheet = host.sheet(sheet_idx).map_err(sheet_err)?;
        let table = &sheet.tables[at];
        if !(table.first_data_row()..=table.last_data_row()).contains(&row) {
            return Err(refuse(
                "filter_refused",
                "Select a cell in the data below the header row to filter by its value.",
            ));
        }
        (
            table.id,
            col - table.range.start.col,
            super::filter::cell_criteria(host, sheet, sheet_idx, row, col),
        )
    };
    if !buttons {
        super::table_design::set_filter_button(host, sheet_idx, at, true)?;
    }
    apply_table_filter(host, sheet_idx, id, col_id, criteria)
}

/// Clear every column's criteria of a table; its buttons stay.
pub(super) fn clear(host: &mut XlsxHost, sheet_idx: u32, at: usize) -> Result<(), EditError> {
    let sheet = host.sheet_mut(sheet_idx).map_err(sheet_err)?;
    let table = &mut sheet.tables[at];
    if std::mem::take(&mut table.filter_columns).is_empty() {
        return Ok(());
    }
    table.part_edited = true;
    for row in table.first_data_row()..=table.last_data_row() {
        super::filter::set_row_hidden(sheet, row, false);
    }
    host.dirty_sheets.insert(sheet_idx);
    host.mark_filter_readers_stale(sheet_idx);
    Ok(())
}

/// Reapply a table's filter to what its cells hold now, then repeat its sort.
pub(super) fn reapply(host: &mut XlsxHost, sheet_idx: u32, at: usize) -> Result<(), EditError> {
    let (plan, id, start, sort) = {
        let sheet = host.sheet(sheet_idx).map_err(sheet_err)?;
        let table = &sheet.tables[at];
        let af = table.filter_model().ok_or_else(|| {
            refuse(
                "filter_refused",
                &format!("{} has no filter buttons.", table.display_name),
            )
        })?;
        let plan = super::filter::plan_reapply_on(
            &af,
            &host.workbook,
            sheet,
            sheet_idx as usize,
            Some(AllSheetsRef::Dense(&host.sheets)),
        );
        let sort = table
            .sort_state
            .as_ref()
            .and_then(|s| s.conditions.first())
            .map(|c| (c.range.start.col, !c.descending));
        (plan, table.id, table.range.start.col, sort)
    };
    commit_hidden_rows(host.sheet_mut(sheet_idx).map_err(sheet_err)?, plan);
    host.dirty_sheets.insert(sheet_idx);
    host.mark_filter_readers_stale(sheet_idx);
    match sort {
        Some((col, ascending)) if col >= start => {
            sort_table(host, sheet_idx, id, col - start, ascending)
        }
        _ => Ok(()),
    }
}

/// Sort a table by one of its columns. Only the table's data rows move (never the totals row, never a
/// neighbour of the table), and the sort is remembered in the table part.
pub fn sort_table(
    host: &mut XlsxHost,
    sheet_idx: u32,
    table_id: u32,
    col_id: u32,
    ascending: bool,
) -> Result<(), EditError> {
    let (at, range, col) = {
        let sheet = host.sheet(sheet_idx).map_err(sheet_err)?;
        let at = position(sheet, table_id)?;
        let table = &sheet.tables[at];
        if !table.header_row {
            return Err(refuse(
                "sort_no_data",
                &format!("{} has no header row to sort under.", table.display_name),
            ));
        }
        let width = table.range.end.col - table.range.start.col + 1;
        if col_id >= width {
            return Err(refuse(
                "sort_bad_column",
                &format!("Column {col_id} is outside {}.", table.display_name),
            ));
        }
        let range = CellRange {
            start: table.range.start,
            end: CellAddress {
                row: table.last_data_row(),
                col: table.range.end.col,
            },
        };
        (at, range, table.range.start.col + col_id)
    };
    let range_text = format_range(&range);
    sort_range(
        host,
        sheet_idx,
        &SortRequest {
            row: range.start.row,
            col,
            range: Some(&range_text),
            levels: vec![SortLevel { col, ascending }],
            ascending,
            header: Some(true),
        },
    )?;
    let data = CellRange {
        start: CellAddress {
            row: range.start.row + 1,
            col: range.start.col,
        },
        end: range.end,
    };
    let table = &mut host.sheet_mut(sheet_idx).map_err(sheet_err)?.tables[at];
    table.sort_state = Some(SortState {
        conditions: vec![SortCondition {
            range: CellRange {
                start: CellAddress {
                    row: data.start.row,
                    col,
                },
                end: CellAddress {
                    row: data.end.row,
                    col,
                },
            },
            descending: !ascending,
        }],
        range: data,
        raw_xml: None,
    });
    table.part_edited = true;
    host.dirty_sheets.insert(sheet_idx);
    host.all_formulas_stale = true;
    Ok(())
}

/// Give the table at (`row`, `col`) another built-in style, as picking one in the gallery does when the
/// active cell is in a table. The stripe and column options stay as they are.
pub fn set_table_style(
    host: &mut XlsxHost,
    sheet_idx: u32,
    row: u32,
    col: u32,
    style: &str,
) -> Result<(), EditError> {
    if parse_style_name(style).is_none() {
        return Err(refuse(
            "table_style",
            &format!("`{style}` is not a built-in table style."),
        ));
    }
    let sheet = host.sheet_mut(sheet_idx).map_err(sheet_err)?;
    let table = sheet
        .tables
        .iter_mut()
        .find(|t| !t.removed && t.contains(row, col))
        .ok_or_else(|| {
            refuse(
                "table_not_found",
                "Select a cell in the table you want to restyle.",
            )
        })?;
    table.style_name = Some(style.to_owned());
    table.part_edited = true;
    host.dirty_sheets.insert(sheet_idx);
    Ok(())
}

/// `applyTableFilter`, `sortTable` and `setTableStyle`.
pub fn register(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("applyTableFilter", "applyTableFilter").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let table = req_u32(args, "table")?;
            let col_id = req_u32(args, "colId")?;
            let criteria = criteria_from_args(args)?;
            apply_table_filter(h, sheet, table, col_id, criteria)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "applyTableFilter").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("sortTable", "sortTable").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let table = req_u32(args, "table")?;
            let col_id = req_u32(args, "colId")?;
            let ascending = opt_bool(args, "ascending", true)?;
            sort_table(h, sheet, table, col_id, ascending)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "sortTable").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("setTableStyle", "setTableStyle").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let row = req_u32(args, "row")?;
            let col = req_u32(args, "col")?;
            let style = args
                .get("style")
                .and_then(Value::as_str)
                .ok_or_else(|| refuse("bad_argument", "`style` must be a table style name."))?;
            set_table_style(h, sheet, row, col, style)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "setTableStyle").with_sheet(sheet))
        }),
    );
}
