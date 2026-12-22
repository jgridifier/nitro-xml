// SPDX-License-Identifier: MIT
//! Data > Outline > Subtotal: `subtotal` puts a total row under each run of equal values in one column, a grand total
//! under them all, and groups the rows it totals (#1466). The totals are `SUBTOTAL` formulas, which leave out each other
//! and rows a filter hides, so a second pass with another column nests inside the first.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use crate::address::{column_label, format_range, MAX_ROW};
use crate::model::{ActiveWorksheet, CellRange, DumpCellValue, RowInfo};
use crate::numfmt::CellValue;
use crate::sheet_access::{get_cell, CellIndex};

use super::cells::{ensure_cell, host_mut, set_style_id, sheet_err, write_input, write_value};
use super::data_tools::{check_movable, refuse, shown};
use super::filter::{determine_region, opt_bool, opt_bool_opt, opt_str, req_u32};
use super::host::XlsxHost;
use super::shift::{shift_rows_many, Axis, AxisShift};
use super::sort::{detect_header, is_text_cell};
use super::style_patch::{apply_style_patch, StylePatch};

/// Excel's deepest outline level.
const MAX_LEVEL: f64 = 7.0;
/// Total rows one command adds. More means the data is not sorted by the column, and the answer would be no use.
const MAX_GROUPS: usize = 20_000;

/// The dialog's functions: the argument, `SUBTOTAL`'s number for it and the word on the total rows.
const FUNCTIONS: [(&str, u8, &str); 11] = [
    ("sum", 9, "Total"),
    ("count", 3, "Count"),
    ("average", 1, "Average"),
    ("max", 4, "Max"),
    ("min", 5, "Min"),
    ("product", 6, "Product"),
    ("countNumbers", 2, "Count"),
    ("stdDev", 7, "StdDev"),
    ("stdDevp", 8, "StdDevp"),
    ("var", 10, "Var"),
    ("varp", 11, "Varp"),
];

struct Area {
    range: CellRange,
    header: bool,
}

fn area_of(host: &XlsxHost, sheet_index: u32, args: &Value) -> Result<Area, EditError> {
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let (row, col) = (req_u32(args, "row")?, req_u32(args, "col")?);
    let in_table = |r: u32, c: u32| {
        let mut tables = sheet.tables.iter();
        tables.any(|t| !t.removed && t.contains(r, c))
    };
    let range = determine_region(&host.workbook, sheet, row, col, opt_str(args, "range")?)
        .ok_or_else(|| refuse("no_data", "There is no data here to add subtotals to."))?;
    if in_table(row, col) || in_table(range.start.row, range.start.col) {
        return Err(refuse(
            "subtotal_in_table",
            "Subtotals can't be added inside a table. Use its Total Row, or convert it to a range first.",
        ));
    }
    let header = match opt_bool_opt(args, "header")? {
        Some(h) => h,
        // Excel's Subtotal reads the first row as the labels; only a row that holds a number is data here.
        None => {
            let index = CellIndex::build(sheet);
            detect_header(sheet, &index, &range)
                || range.end.row > range.start.row
                    && (range.start.col..=range.end.col).all(|col| {
                        get_cell(sheet, &index, range.start.row, col).is_some_and(is_text_cell)
                    })
        }
    };
    Ok(Area { range, header })
}

/// `SUBTOTAL`'s function number when `row` is a total row of the range (one of its cells holds nothing but that call).
fn total_row(
    sheet: &ActiveWorksheet,
    index: &CellIndex,
    range: &CellRange,
    row: u32,
) -> Option<u8> {
    (range.start.col..=range.end.col).find_map(|col| {
        let formula = get_cell(sheet, index, row, col)?.formula.as_deref()?;
        let head = formula.get(..9)?;
        if !head.eq_ignore_ascii_case("SUBTOTAL(") {
            return None;
        }
        formula[9..].split(',').next()?.trim().parse().ok()
    })
}

/// What the Subtotal dialog opens with: the range, its columns, and the picks Excel starts from (a change in the first
/// column, the last column added up, or counted when it holds text).
pub fn subtotal_json(host: &XlsxHost, sheet_index: u32, args: &Value) -> Result<Value, EditError> {
    let area = area_of(host, sheet_index, args)?;
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let index = CellIndex::build(sheet);
    let range = &area.range;
    let columns: Vec<Value> = (range.start.col..=range.end.col)
        .map(|c| {
            let head = if area.header {
                shown(&host.workbook, sheet, &index, range.start.row, c)
            } else {
                String::new()
            };
            let label = column_label(c);
            json!({ "col": c, "label": label, "header": head })
        })
        .collect();
    let first = range.start.row + u32::from(area.header);
    let has = (first..=range.end.row).any(|r| total_row(sheet, &index, range, r).is_some());
    let last_is_text = (first..=range.end.row)
        .find_map(|r| {
            let value = &get_cell(sheet, &index, r, range.end.col)?.value;
            (!matches!(value, DumpCellValue::Null)).then_some(value)
        })
        .is_some_and(|v| matches!(v, DumpCellValue::String(_)));
    Ok(json!({
        "range": format_range(range),
        "header": area.header,
        "columns": columns,
        "function": if last_is_text { "count" } else { "sum" },
        "has": has,
    }))
}

/// Take the total rows out of the range and ungroup the rows they totalled. The range ends that much higher.
fn remove_totals(
    host: &mut XlsxHost,
    sheet_index: u32,
    range: &mut CellRange,
) -> Result<(), EditError> {
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let index = CellIndex::build(sheet);
    let rows: Vec<u32> = (range.start.row..=range.end.row)
        .filter(|r| total_row(sheet, &index, range, *r).is_some())
        .collect();
    if rows.is_empty() {
        return Ok(());
    }
    let shifts: Vec<AxisShift> = rows
        .iter()
        .rev()
        .map(|&at| AxisShift {
            axis: Axis::Row,
            at,
            count: -1,
        })
        .collect();
    shift_rows_many(host, sheet_index, &shifts)?;
    range.end.row = range.end.row.saturating_sub(rows.len() as u32);
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    // The row after the last total can hold the mark of a closed group.
    for row in range.start.row..=range.end.row + 1 {
        set_level(sheet, row, 0.0);
    }
    Ok(())
}

/// Put `row` at an outline level, shown.
fn set_level(sheet: &mut ActiveWorksheet, row: u32, level: f64) {
    if level == 0.0 && !sheet.row_info.contains_key(&row) {
        return;
    }
    let info = sheet.row_info.entry(row).or_default();
    // Only a group's own closing is undone: a row hidden by hand has no level.
    if info.outline_level.is_some() {
        info.hidden = None;
    }
    info.collapsed = None;
    info.outline_level = (level > 0.0).then_some(level);
    if *info == RowInfo::default() {
        sheet.row_info.remove(&row);
    }
}

/// One total row to add: before which row (as numbered before anything is added), over which rows, and its label.
struct Total {
    at: u32,
    from: u32,
    to: u32,
    label: String,
    grand: bool,
}

struct Ask {
    group_by: u32,
    columns: Vec<u32>,
    function: (&'static str, u8, &'static str),
}

fn ask_of(range: &CellRange, args: &Value) -> Result<Ask, EditError> {
    let in_range = |v: &Value| {
        v.as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|c| (range.start.col..=range.end.col).contains(c))
            .ok_or_else(|| refuse("bad_argument", "A column to total is outside the range."))
    };
    let group_by = match args.get("groupBy") {
        None | Some(Value::Null) => range.start.col,
        Some(v) => in_range(v)?,
    };
    let columns: Vec<u32> = match args.get("columns") {
        Some(Value::Array(list)) => list.iter().map(in_range).collect::<Result<_, _>>()?,
        _ => return Err(refuse("bad_argument", "`columns` must be an array.")),
    };
    if columns.is_empty() {
        return Err(refuse(
            "no_columns",
            "Select at least one column to add a subtotal to.",
        ));
    }
    if columns.contains(&group_by) {
        return Err(refuse(
            "subtotal_own_column",
            "The column that splits the groups holds their names, so it can't take a subtotal too. Pick another column (Count gives the same number in any filled one).",
        ));
    }
    let name = opt_str(args, "function")?.unwrap_or("sum");
    let function = FUNCTIONS
        .into_iter()
        .find(|f| f.0 == name)
        .ok_or_else(|| refuse("bad_argument", "That function is not one Subtotal has."))?;
    Ok(Ask {
        group_by,
        columns,
        function,
    })
}

/// The total rows to add, top to bottom. A run ends where the value changes, or at a total row already there.
fn plan(
    host: &XlsxHost,
    sheet_index: u32,
    range: &CellRange,
    first: u32,
    ask: &Ask,
) -> Result<Vec<Total>, EditError> {
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let index = CellIndex::build(sheet);
    let (_, number, word) = ask.function;
    let mut out: Vec<Total> = Vec::new();
    let mut open: Option<(u32, String)> = None;
    let mut close = |open: &mut Option<(u32, String)>, end: u32| {
        if let Some((from, name)) = open.take() {
            out.push(Total {
                at: end + 1,
                from,
                to: end,
                label: format!("{name} {word}").trim().to_owned(),
                grand: false,
            });
        }
    };
    let mut same_grand = false;
    for row in first..=range.end.row {
        if let Some(used) = total_row(sheet, &index, range, row) {
            close(&mut open, row - 1);
            // The last total row of a range that has been through this is its grand total.
            same_grand = row == range.end.row && used == number;
            continue;
        }
        let name = shown(&host.workbook, sheet, &index, row, ask.group_by);
        let goes_on = open
            .as_ref()
            .is_some_and(|(_, now)| now.to_lowercase() == name.to_lowercase());
        if !goes_on {
            close(&mut open, row.saturating_sub(1));
            open = Some((row, name));
        }
    }
    close(&mut open, range.end.row);
    if out.len() > MAX_GROUPS {
        return Err(refuse(
            "subtotal_too_many",
            "That column changes on almost every row, so there would be more than 20,000 subtotals. Sort by it first, or pick another column.",
        ));
    }
    if !same_grand {
        out.push(Total {
            at: range.end.row + 1,
            from: first,
            to: range.end.row,
            label: format!("Grand {word}"),
            grand: true,
        });
    }
    if range.end.row as usize + out.len() > MAX_ROW as usize {
        return Err(super::shift::pushed_off());
    }
    Ok(out)
}

fn subtotal(host: &mut XlsxHost, sheet_index: u32, args: &Value) -> Result<(), EditError> {
    let Area { mut range, header } = area_of(host, sheet_index, args)?;
    check_movable(host.sheet(sheet_index).map_err(sheet_err)?, &range)?;
    let remove_only = opt_bool(args, "remove", false)?;
    if remove_only || opt_bool_opt(args, "replace")?.unwrap_or(true) {
        remove_totals(host, sheet_index, &mut range)?;
        host.dirty_sheets.insert(sheet_index);
    }
    if remove_only {
        return Ok(());
    }
    let first = range.start.row + u32::from(header);
    if first > range.end.row {
        return Err(refuse(
            "no_data",
            "There is no data here to add subtotals to.",
        ));
    }
    let ask = ask_of(&range, args)?;
    let totals = plan(host, sheet_index, &range, first, &ask)?;

    // The rows that are totalled go one level deeper than they were; the first time that is level 2, under the
    // group totals at 1 and the grand total at none.
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    let level = |sheet: &ActiveWorksheet, row: u32| {
        let info = sheet.row_info.get(&row);
        info.and_then(|i| i.outline_level).unwrap_or(0.0)
    };
    let deepest = (first..=range.end.row)
        .map(|r| level(sheet, r))
        .fold(0.0, f64::max);
    let detail = if deepest == 0.0 { 2.0 } else { deepest + 1.0 };
    if detail > MAX_LEVEL {
        return Err(refuse(
            "outline_too_deep",
            "An outline can't go deeper than eight levels.",
        ));
    }
    for t in totals.iter().filter(|t| !t.grand) {
        for row in t.from..=t.to {
            set_level(sheet, row, detail);
        }
    }

    // The format of each total cell is that of the data above it.
    let index = CellIndex::build(sheet);
    let styles: Vec<Vec<Option<u32>>> = totals
        .iter()
        .map(|t| {
            (range.start.col..=range.end.col)
                .map(|c| get_cell(sheet, &index, t.to, c).and_then(|c| c.style_id))
                .collect()
        })
        .collect();
    let shifts: Vec<AxisShift> = totals
        .iter()
        .rev()
        .map(|t| AxisShift {
            axis: Axis::Row,
            at: t.at,
            count: 1,
        })
        .collect();
    shift_rows_many(host, sheet_index, &shifts)?;

    // Where a row went: down by the total rows added at or above it.
    let moved = |row: u32| row + totals.partition_point(|t| t.at <= row) as u32;
    host.begin_value_batch();
    let ran = (|| -> Result<(), EditError> {
        for (n, t) in totals.iter().enumerate() {
            let row = t.at + n as u32;
            for (i, style) in styles[n].iter().enumerate() {
                if let Some(style) = *style {
                    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
                    set_style_id(ensure_cell(sheet, row, range.start.col + i as u32), style);
                }
            }
            write_value(
                host,
                sheet_index,
                row,
                ask.group_by,
                &CellValue::Text(t.label.clone()),
            )?;
            embolden(host, sheet_index, row, ask.group_by)?;
            for &col in &ask.columns {
                let c = column_label(col);
                let (from, to) = (moved(t.from) + 1, moved(t.to) + 1);
                let formula = format!("=SUBTOTAL({},{c}{from}:{c}{to})", ask.function.1);
                write_input(host, sheet_index, row, col, &formula)?;
            }
            if !t.grand {
                let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
                set_level(sheet, row, detail - 1.0);
            }
        }
        Ok(())
    })();
    host.end_value_batch();
    host.dirty_sheets.insert(sheet_index);
    ran
}

fn embolden(host: &mut XlsxHost, sheet_index: u32, row: u32, col: u32) -> Result<(), EditError> {
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    let style = ensure_cell(sheet, row, col).style_id;
    let bold = StylePatch {
        font: json!({ "bold": true }).as_object().cloned(),
        ..StylePatch::default()
    };
    let next = apply_style_patch(
        &mut host.workbook.styles,
        &mut host.style_cache,
        style,
        &bold,
    );
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    set_style_id(ensure_cell(sheet, row, col), next);
    host.styles_dirty = true;
    Ok(())
}

pub fn register_subtotal_command(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("subtotal", "Subtotal").with_runner(|host, args| {
            let sheet = req_u32(args, "sheet")?;
            subtotal(host_mut(host)?, sheet, args)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "subtotal")
                .with_sheet(sheet)
                .structural())
        }),
    );
}
