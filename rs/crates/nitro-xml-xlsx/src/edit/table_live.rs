// SPDX-License-Identifier: MIT
//! Tables that follow the sheet they are on, as Excel's do: rows and columns inserted or deleted move, grow or shrink
//! them; an entry typed right under or right beside a table joins it; a formula in every cell of a column goes into
//! new rows too, and one typed in an empty column fills it; and a changed header renames the column in every formula.

use std::collections::{BTreeMap, BTreeSet};

use nitro_xml_opc::edit::{EditError, EditScope};

use crate::address::format_range;
use crate::formula_translate::translate_formula;
use crate::model::{
    ActiveWorksheet, CellAddress, CellRange, DumpCell, DumpCellValue, FilterColumn,
};
use crate::numfmt::CellValue;
use crate::table::Table;

use super::cells::{ensure_cell, get_cell, write_input, write_value};
use super::host::{XlsxHost, TABLES_PART};
use super::shift::{ranges_intersect, sheet_err, shift_range, Axis, AxisShift};
use super::tables::unique_headers;

/// Most rows a formula typed in an empty table column fills.
const FILL_ROWS_CAP: u32 = 200_000;

fn refuse(code: &'static str, message: String) -> EditError {
    EditError::refused(code, message)
}

pub(super) fn is_blank(cell: Option<&DumpCell>) -> bool {
    cell.is_none_or(|c| {
        c.formula.is_none()
            && c.spill_anchor().is_none()
            && match &c.value {
                DumpCellValue::Null => true,
                DumpCellValue::String(s) => s.is_empty(),
                _ => false,
            }
    })
}

/// A name for a new column that none of `taken` has: `Column1`, `Column2`, ...
pub(super) fn free_column_name(taken: &[String]) -> String {
    (1..)
        .map(|n| format!("Column{n}"))
        .find(|name| {
            !taken
                .iter()
                .any(|t| t.to_lowercase() == name.to_lowercase())
        })
        .expect("an unused column name exists")
}

pub(super) fn next_column_id(table: &Table) -> u32 {
    table
        .column_ids
        .iter()
        .filter(|id| **id < u32::MAX / 2)
        .max()
        .map_or(1, |id| id + 1)
}

/// The filter criteria after the columns `gone(offset)` says went, the others at `moved(offset)`.
pub(super) fn remap_filters(
    columns: &[FilterColumn],
    moved: impl Fn(u32) -> Option<u32>,
) -> Vec<FilterColumn> {
    columns
        .iter()
        .filter_map(|fc| {
            let mut next = fc.clone();
            next.col_id = moved(fc.col_id)?;
            Some(next)
        })
        .collect()
}

/// What inserted or deleted rows, columns or cells do to a sheet's tables. Made before anything moves, so a shift no
/// table can follow is refused with the sheet as it was. With a `band` (Insert / Delete Cells) only tables wholly in it
/// change; the caller refuses one it cuts.
pub(super) struct TableShift {
    tables: Vec<Table>,
    /// Header cells of new columns, where they are after the shift.
    headers: Vec<(u32, u32, String)>,
    /// New data rows (by table), and the row whose formulas they take, after the shift.
    rows: Vec<(usize, u32, u32, u32)>,
}

pub(super) fn plan_shift(
    sheet: &ActiveWorksheet,
    shift: &AxisShift,
    band: Option<(u32, u32)>,
) -> Result<TableShift, EditError> {
    let mut out = TableShift {
        tables: Vec::with_capacity(sheet.tables.len()),
        headers: Vec::new(),
        rows: Vec::new(),
    };
    for (index, table) in sheet.tables.iter().enumerate() {
        let across = match shift.axis {
            Axis::Row => (table.range.start.col, table.range.end.col),
            Axis::Col => (table.range.start.row, table.range.end.row),
        };
        if table.removed || band.is_some_and(|b| across.0 < b.0 || across.1 > b.1) {
            out.tables.push(table.clone());
            continue;
        }
        let mut next = table.clone();
        let Some(range) = shift_range(&table.range, shift) else {
            // Every row or column of it was deleted.
            next.removed = true;
            out.tables.push(next);
            continue;
        };
        if range == table.range {
            out.tables.push(next);
            continue;
        }
        next.range = range;
        next.part_edited = true;
        // The remembered sort names cells where they were.
        next.sort_state = None;
        let count = shift.count.unsigned_abs();
        let (at, last) = (shift.at, shift.at + count - 1);
        match (shift.axis, shift.count > 0) {
            (Axis::Row, true) => {
                let first = table.first_data_row();
                if shift.at > table.range.start.row {
                    // Between two rows of the table (or right above its totals): the new rows are data.
                    let from = if shift.at > first {
                        shift.at - 1
                    } else {
                        shift.at + count
                    };
                    out.rows.push((index, at, last, from));
                }
            }
            (Axis::Row, false) => {
                if table.header_row && (at..=last).contains(&table.range.start.row) {
                    return Err(refuse(
                        "table_header_row",
                        format!(
                            "{} needs its header row. Delete the whole table, or turn it into a range first.",
                            table.display_name
                        ),
                    ));
                }
                if table.totals_row && (at..=last).contains(&table.range.end.row) {
                    next.totals_row = false;
                }
                let rows = next.range.end.row - next.range.start.row + 1;
                if rows <= u32::from(next.header_row) + u32::from(next.totals_row) {
                    // Every data row went. As in Excel one empty row stays under the header, so the row that comes up
                    // there has to be empty (and a totals row would be it).
                    let below = last + 1;
                    let empty = (table.range.start.col..=table.range.end.col)
                        .all(|col| is_blank(get_cell(sheet, below, col)));
                    if next.totals_row || !next.header_row || !empty {
                        return Err(refuse(
                            "table_last_row",
                            format!(
                                "{} needs at least one row under its header. Delete the whole table, or clear the cells instead.",
                                table.display_name
                            ),
                        ));
                    }
                    next.range.end.row = next.range.start.row + 1;
                }
            }
            (Axis::Col, true) => {
                if shift.at > table.range.start.col {
                    let offset = shift.at - table.range.start.col;
                    for i in 0..count {
                        let name = free_column_name(&next.columns);
                        let place = ((offset + i) as usize).min(next.columns.len());
                        next.columns.insert(place, name.clone());
                        let id = next_column_id(&next);
                        next.column_ids.insert(place.min(next.column_ids.len()), id);
                        if next.header_row {
                            out.headers.push((next.range.start.row, at + i, name));
                        }
                    }
                    next.filter_columns = remap_filters(&table.filter_columns, |c| {
                        Some(if c >= offset { c + count } else { c })
                    });
                }
            }
            (Axis::Col, false) => {
                let start = table.range.start.col;
                let gone = |offset: u32| (at..=last).contains(&(start + offset));
                let kept = |i: &usize| !gone(*i as u32);
                next.columns = (0..table.columns.len())
                    .filter(kept)
                    .map(|i| table.columns[i].clone())
                    .collect();
                next.column_ids = (0..table.column_ids.len())
                    .filter(kept)
                    .map(|i| table.column_ids[i])
                    .collect();
                next.filter_columns = remap_filters(&table.filter_columns, |c| {
                    (!gone(c)).then(|| c - (0..c).filter(|o| gone(*o)).count() as u32)
                });
            }
        }
        out.tables.push(next);
    }
    Ok(out)
}

impl TableShift {
    /// Put the moved tables in place, once the cells have moved.
    pub(super) fn apply(self, host: &mut XlsxHost, sheet_index: u32) -> Result<(), EditError> {
        if self.tables.is_empty() {
            return Ok(());
        }
        host.sheet_mut(sheet_index).map_err(sheet_err)?.tables = self.tables;
        for (row, col, name) in self.headers {
            write_value(host, sheet_index, row, col, &CellValue::Text(name))?;
        }
        for (index, first, last, from) in self.rows {
            fill_rows(host, sheet_index, index, (first, last), from)?;
        }
        Ok(())
    }
}

/// The formula a new row takes in column `col`: the one at `from`, when it is the column's formula, that is when the
/// data row next to `from` holds the same one (or `from` is the only data row there is).
fn column_formula<'a>(
    sheet: &'a ActiveWorksheet,
    table: &Table,
    col: u32,
    from: u32,
    new: (u32, u32),
) -> Option<&'a str> {
    let formula = |row: u32| {
        get_cell(sheet, row, col)
            .filter(|c| c.array_range().is_none() && c.spill_anchor().is_none())
            .and_then(|c| c.formula.as_deref())
    };
    let own = formula(from)?;
    let data = table.first_data_row()..=table.last_data_row();
    let beside = [from.checked_sub(1), from.checked_add(1)]
        .into_iter()
        .flatten()
        .find(|row| data.contains(row) && !(new.0..=new.1).contains(row));
    match beside {
        Some(row) => {
            let other = formula(row)?;
            (translate_formula(own, row as i32 - from as i32, 0) == other).then_some(own)
        }
        None => Some(own),
    }
}

/// Give the new data rows `first..=last` of a table what every row of it has: the look of the row `from`, and its
/// formula in a column that is one formula from top to bottom. A cell that already holds something keeps it.
pub(super) fn fill_rows(
    host: &mut XlsxHost,
    sheet_index: u32,
    table_index: usize,
    (first, last): (u32, u32),
    from: u32,
) -> Result<(), EditError> {
    host.sheet_mut(sheet_index)
        .map_err(sheet_err)?
        .ensure_cell_pos();
    let (columns, plan) = {
        let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
        let table = &sheet.tables[table_index];
        let columns = table.range.start.col..=table.range.end.col;
        let plan: Vec<(Option<u32>, Option<String>)> = columns
            .clone()
            .map(|col| {
                (
                    get_cell(sheet, from, col)
                        .and_then(|c| c.style_id)
                        .filter(|id| *id != 0),
                    column_formula(sheet, table, col, from, (first, last)).map(str::to_owned),
                )
            })
            .collect();
        (columns, plan)
    };
    for row in first..=last {
        for (col, (style, formula)) in columns.clone().zip(&plan) {
            let blank = {
                let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
                is_blank(get_cell(sheet, row, col))
            };
            if let Some(formula) = formula.as_ref().filter(|_| blank) {
                let moved = translate_formula(formula, row as i32 - from as i32, 0);
                write_input(host, sheet_index, row, col, &format!("={moved}"))?;
            }
            if let Some(style) = style {
                let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
                let plain = get_cell(sheet, row, col)
                    .and_then(|c| c.style_id)
                    .is_none_or(|id| id == 0);
                if plain {
                    super::cells::set_style_id(ensure_cell(sheet, row, col), *style);
                    host.mark_touched(sheet_index, row, col);
                }
            }
        }
    }
    Ok(())
}

/// A table about to take in the row under it or the column beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Growth {
    pub sheet: u32,
    pub table: usize,
    pub axis: Axis,
    /// The cells the table takes in.
    pub area: CellRange,
}

impl Growth {
    /// What undo has to put back: the cells taken in and the sheet's tables.
    pub fn scopes(&self) -> Vec<EditScope> {
        vec![
            EditScope::Cells {
                sheet: self.sheet,
                ranges: vec![format_range(&self.area)],
            },
            EditScope::Parts {
                sheet: self.sheet,
                parts: vec![TABLES_PART.to_owned()],
            },
        ]
    }
}

/// Whether what was just entered in `entry` (one cell, or a pasted block) makes a table grow, as in Excel: right under
/// its last row (with no totals row) or right beside its last column, with nothing else in the cells it would take in.
pub fn growth_for(host: &XlsxHost, sheet_index: u32, entry: &CellRange) -> Option<Growth> {
    let sheet = host.sheet(sheet_index).ok()?;
    if sheet.tables.is_empty() {
        return None;
    }
    let (first, last) = (entry.start, entry.end);
    let (index, axis, area) = sheet.tables.iter().enumerate().find_map(|(i, t)| {
        if t.removed {
            return None;
        }
        let r = &t.range;
        let area = |start: (u32, u32), end: (u32, u32)| CellRange {
            start: CellAddress {
                row: start.0,
                col: start.1,
            },
            end: CellAddress {
                row: end.0,
                col: end.1,
            },
        };
        if !t.totals_row
            && first.row == r.end.row + 1
            && first.col >= r.start.col
            && last.col <= r.end.col
        {
            let rows = area((first.row, r.start.col), (last.row, r.end.col));
            return Some((i, Axis::Row, rows));
        }
        (first.col == r.end.col + 1 && first.row >= r.start.row && last.row <= t.last_data_row())
            .then(|| {
                let columns = area((r.start.row, first.col), (r.end.row, last.col));
                (i, Axis::Col, columns)
            })
    })?;
    let cells =
        u64::from(area.end.row - area.start.row + 1) * u64::from(area.end.col - area.start.col + 1);
    if cells > u64::from(FILL_ROWS_CAP) {
        return None;
    }
    let mut entered = false;
    for row in area.start.row..=area.end.row {
        for col in area.start.col..=area.end.col {
            if !is_blank(get_cell(sheet, row, col)) {
                if !point_in(entry, row, col) {
                    return None;
                }
                entered = true;
            }
        }
    }
    (entered && free_for_table(sheet, index, &area)).then_some(Growth {
        sheet: sheet_index,
        table: index,
        axis,
        area,
    })
}

/// Whether the table at `index` may take in `area`: no other table, merged cell, PivotTable, data table or sheet filter is there.
pub(super) fn free_for_table(sheet: &ActiveWorksheet, index: usize, area: &CellRange) -> bool {
    let others = sheet
        .tables
        .iter()
        .enumerate()
        .any(|(i, t)| i != index && !t.removed && ranges_intersect(&t.range, area));
    !others
        && !sheet.merges.iter().any(|m| ranges_intersect(m, area))
        && !sheet
            .data_tables
            .iter()
            .any(|t| ranges_intersect(&t.range, area))
        && !sheet
            .auto_filter
            .as_ref()
            .is_some_and(|af| ranges_intersect(&af.range, area))
        && crate::pivot::refuse_pivot_range(sheet, area).is_ok()
}

/// Grow the table (see [`growth_for`]): rows take the look and the formulas of the row above them, columns a name.
pub fn grow(host: &mut XlsxHost, growth: &Growth) -> Result<(), EditError> {
    let area = &growth.area;
    let mut last_row = None;
    {
        let sheet = host.sheet_mut(growth.sheet).map_err(sheet_err)?;
        let table = sheet
            .tables
            .get_mut(growth.table)
            .ok_or_else(|| sheet_err("the table is gone".into()))?;
        table.part_edited = true;
        table.sort_state = None;
        match growth.axis {
            Axis::Row => {
                last_row = Some(table.range.end.row);
                table.range.end.row = area.end.row;
            }
            Axis::Col => {
                for _ in area.start.col..=area.end.col {
                    let id = next_column_id(table);
                    let name = free_column_name(&table.columns);
                    table.columns.push(name);
                    table.column_ids.push(id);
                }
                table.range.end.col = area.end.col;
            }
        }
    }
    if let Some(from) = last_row {
        let rows = (area.start.row, area.end.row);
        fill_rows(host, growth.sheet, growth.table, rows, from)?;
    }
    // `[@Price]` typed before the cell was in the table is spelled out now that it is.
    let sheet = host.sheet(growth.sheet).map_err(sheet_err)?;
    let name = sheet.tables[growth.table].display_name.clone();
    let mut spelled = Vec::new();
    for row in area.start.row..=area.end.row {
        for col in area.start.col..=area.end.col {
            if let Some(next) = get_cell(sheet, row, col)
                .and_then(|c| c.formula.as_deref())
                .and_then(|f| super::table_refs::canonical(f, Some(&name)))
            {
                spelled.push((row, col, next));
            }
        }
    }
    let sheet = host.sheet_mut(growth.sheet).map_err(sheet_err)?;
    for (row, col, next) in spelled {
        ensure_cell(sheet, row, col).formula = Some(next);
    }
    // A new column with nothing in its header cell gets a name there.
    if let Some(plan) = plan_headers(host, growth.sheet) {
        plan.apply(host)?;
    }
    host.dirty_sheets.insert(growth.sheet);
    Ok(())
}

/// The cells a formula just typed at (`row`, `col`) fills: the rest of its table column, when it is the only entry there.
pub fn column_fill_at(host: &XlsxHost, sheet_index: u32, row: u32, col: u32) -> Option<CellRange> {
    let sheet = host.sheet(sheet_index).ok()?;
    let table = crate::table::table_at(sheet, row, col)?;
    let cell = get_cell(sheet, row, col)?;
    if cell.formula.is_none() || cell.array_range().is_some() {
        return None;
    }
    let (first, last) = (table.first_data_row(), table.last_data_row());
    if !(first..=last).contains(&row) || last == first || last - first >= FILL_ROWS_CAP {
        return None;
    }
    let alone = (first..=last).all(|r| r == row || is_blank(get_cell(sheet, r, col)));
    alone.then_some(CellRange {
        start: CellAddress { row: first, col },
        end: CellAddress { row: last, col },
    })
}

/// Fill `area` (see [`column_fill_at`]) with the formula at `row`.
pub fn fill_column(
    host: &mut XlsxHost,
    sheet_index: u32,
    area: &CellRange,
    row: u32,
) -> Result<(), EditError> {
    let col = area.start.col;
    let (formula, style) = {
        let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
        let cell = get_cell(sheet, row, col);
        (
            cell.and_then(|c| c.formula.clone())
                .ok_or_else(|| sheet_err(format!("no formula in {}", format_range(area))))?,
            cell.and_then(|c| c.style_id).filter(|id| *id != 0),
        )
    };
    host.begin_value_batch();
    for r in (area.start.row..=area.end.row).filter(|r| *r != row) {
        let moved = translate_formula(&formula, r as i32 - row as i32, 0);
        write_input(host, sheet_index, r, col, &format!("={moved}"))?;
        if let Some(style) = style {
            let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
            let cell = ensure_cell(sheet, r, col);
            if cell.style_id.is_none_or(|id| id == 0) {
                super::cells::set_style_id(cell, style);
            }
        }
    }
    host.end_value_batch();
    Ok(())
}

/// The column names `table`'s header cells give it now, when they are not the ones it has: their text, made unique,
/// `Column1` for an empty one.
fn header_names(host: &XlsxHost, sheet: &ActiveWorksheet, table: &Table) -> Option<Vec<String>> {
    if !table.header_row {
        return None;
    }
    let row = table.range.start.row;
    let width = (table.range.end.col - table.range.start.col + 1) as usize;
    let at = |i: usize| table.range.start.col + i as u32;
    // A table part may write a line break in a name as `_x000a_`.
    let plain = |s: &str| s.replace("_x000a_", "\n").replace("\r\n", "\n");
    let same = table.columns.len() == width
        && table.columns.iter().enumerate().all(|(i, name)| {
            get_cell(sheet, row, at(i)).is_some_and(|c| {
                matches!(&c.value, DumpCellValue::String(s) if **s == **name || plain(s) == plain(name))
            })
        });
    if same {
        return None;
    }
    let mut texts: Vec<String> = (0..width)
        .map(|i| super::tables::cell_text(host, sheet, row, at(i)))
        .collect();
    for i in 0..width {
        if texts[i].trim().is_empty() {
            // A new column already has its name; a cleared header takes the first `ColumnN` that is free.
            let own = table.columns.get(i).filter(|n| {
                n.strip_prefix("Column")
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
            });
            texts[i] = own.cloned().unwrap_or_else(|| free_column_name(&texts));
        }
    }
    Some(unique_headers(&texts))
}

/// The column names of a sheet's tables brought in line with their header cells: what an entry in a header row means for
/// the tables and for every formula that names one of their columns.
#[derive(Debug, Default)]
pub struct HeaderSync {
    sheet: u32,
    /// Tables by position, with their new column names.
    tables: Vec<(usize, Vec<String>)>,
    /// Header cells a table cannot have (empty, a number, a repeat), with the name the column gets.
    cells: Vec<(u32, u32, String)>,
    formulas: Vec<(u32, u32, u32, String)>,
    /// Defined names by position, with their new formula.
    names: Vec<(usize, String)>,
}

/// A table with renamed columns: its name, its cells, and each old name with the new one.
type Renamed<'a> = (&'a str, &'a CellRange, Vec<(String, String)>);

/// What the header cells of `sheet_index` ask for; `None` when every table already names its columns by them.
pub fn plan_headers(host: &XlsxHost, sheet_index: u32) -> Option<HeaderSync> {
    let sheet = host.sheet(sheet_index).ok()?;
    let mut out = HeaderSync {
        sheet: sheet_index,
        ..HeaderSync::default()
    };
    let mut renamed: Vec<Renamed<'_>> = Vec::new();
    for (index, table) in sheet.tables.iter().enumerate().filter(|(_, t)| !t.removed) {
        let Some(names) = header_names(host, sheet, table) else {
            continue;
        };
        let row = table.range.start.row;
        for (offset, name) in names.iter().enumerate() {
            let col = table.range.start.col + offset as u32;
            let reads = get_cell(sheet, row, col)
                .is_some_and(|c| matches!(&c.value, DumpCellValue::String(s) if **s == **name));
            if !reads {
                out.cells.push((row, col, name.clone()));
            }
        }
        let pairs: Vec<(String, String)> = table
            .columns
            .iter()
            .zip(&names)
            .filter(|(old, new)| old != new)
            .map(|(old, new)| (old.clone(), new.clone()))
            .collect();
        if !pairs.is_empty() {
            renamed.push((&table.display_name, &table.range, pairs));
        }
        out.tables.push((index, names));
    }
    if out.tables.is_empty() {
        return None;
    }
    let rewrite = |formula: &str, at: Option<(u32, u32, u32)>| -> Option<String> {
        let mut text: Option<String> = None;
        for (table, range, pairs) in &renamed {
            let home = at.is_some_and(|(s, r, c)| s == sheet_index && point_in(range, r, c));
            let next = super::table_refs::rename_columns(
                text.as_deref().unwrap_or(formula),
                table,
                pairs,
                home,
            );
            text = next.or(text);
        }
        text
    };
    if !renamed.is_empty() {
        for (index, sheet) in host.sheets.iter().enumerate() {
            for cell in &sheet.cells {
                if let Some(next) = cell
                    .formula
                    .as_deref()
                    .and_then(|f| rewrite(f, Some((index as u32, cell.row, cell.col))))
                {
                    out.formulas.push((index as u32, cell.row, cell.col, next));
                }
            }
        }
        for (index, name) in host.workbook.defined_names.iter().enumerate() {
            if let Some(next) = rewrite(&name.formula, None) {
                out.names.push((index, next));
            }
        }
    }
    Some(out)
}

impl HeaderSync {
    /// What undo has to put back.
    pub fn scopes(&self) -> Vec<EditScope> {
        if !self.names.is_empty() {
            return vec![EditScope::Workbook];
        }
        // Runs down a column are one range: a snapshot is taken range by range.
        let mut runs: BTreeMap<(u32, u32), Vec<(u32, u32)>> = BTreeMap::new();
        let cells = self
            .cells
            .iter()
            .map(|(row, col, _)| (self.sheet, *col, *row))
            .chain(
                self.formulas
                    .iter()
                    .map(|(sheet, row, col, _)| (*sheet, *col, *row)),
            )
            .collect::<BTreeSet<_>>();
        for (sheet, col, row) in cells {
            let column = runs.entry((sheet, col)).or_default();
            match column.last_mut() {
                Some((_, end)) if *end + 1 == row => *end = row,
                _ => column.push((row, row)),
            }
        }
        let mut cells: BTreeMap<u32, Vec<String>> = BTreeMap::new();
        for ((sheet, col), rows) in runs {
            cells
                .entry(sheet)
                .or_default()
                .extend(rows.iter().map(|&(start, end)| {
                    format_range(&CellRange {
                        start: CellAddress { row: start, col },
                        end: CellAddress { row: end, col },
                    })
                }));
        }
        let mut out = vec![EditScope::Parts {
            sheet: self.sheet,
            parts: vec![TABLES_PART.to_owned()],
        }];
        out.extend(
            cells
                .into_iter()
                .map(|(sheet, ranges)| EditScope::Cells { sheet, ranges }),
        );
        out
    }

    pub fn apply(self, host: &mut XlsxHost) -> Result<(), EditError> {
        let sheet = host.sheet_mut(self.sheet).map_err(sheet_err)?;
        for (index, names) in self.tables {
            let table = &mut sheet.tables[index];
            while table.column_ids.len() < names.len() {
                let id = next_column_id(table);
                table.column_ids.push(id);
            }
            table.columns = names;
            table.part_edited = true;
        }
        for (row, col, name) in self.cells {
            write_value(host, self.sheet, row, col, &CellValue::Text(name))?;
        }
        for (at, row, col, formula) in self.formulas {
            let sheet = host.sheet_mut(at).map_err(sheet_err)?;
            if let Some(i) = sheet.find_cell_pos(row, col) {
                sheet.cells[i].formula = Some(formula);
                host.mark_touched(at, row, col);
                host.dirty_sheets.insert(at);
            }
        }
        for (index, formula) in self.names {
            host.workbook.defined_names[index].formula = formula;
            host.workbook_dirty = true;
        }
        host.dirty_sheets.insert(self.sheet);
        Ok(())
    }
}

fn point_in(range: &CellRange, row: u32, col: u32) -> bool {
    (range.start.row..=range.end.row).contains(&row)
        && (range.start.col..=range.end.col).contains(&col)
}
