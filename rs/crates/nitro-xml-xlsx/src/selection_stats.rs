// SPDX-License-Identifier: MIT
//! The status bar's Average, Count, Numerical Count, Min, Max and Sum of a selection, from the cells' values (not the
//! text they show, which rounds, and writes a negative as `($500.00)` or a share as `15%`).

use serde_json::{json, Value};

use crate::address::parse_range;
use crate::model::{ActiveWorksheet, CellRange, DumpCellValue, WorkbookSlice};
use crate::numfmt::{format_value, CellValue, FormatOptions};
use crate::sheet_access::CellIndex;
use crate::styles::style_at;
use crate::view::cell_view::effective_style_id;

fn number_of(v: &DumpCellValue) -> Option<f64> {
    match v {
        DumpCellValue::Number(n) => Some(*n),
        DumpCellValue::NumberRaw(t) => t.parse().ok(),
        _ => None,
    }
}

/// Stats of `refs` (`A1:C4`, several separated by commas) as the status bar shows them, or `None` when fewer than two of
/// its cells hold something. As in Excel, hidden rows are left out, a cell in two ranges counts in each, only the count
/// is known when a cell holds an error, and the numbers wear the format of the first number in the selection.
pub fn selection_stats(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    refs: &str,
) -> Result<Option<Value>, String> {
    let ranges = refs
        .split(',')
        .map(|r| parse_range(r).ok_or_else(|| format!("invalid range {r}")))
        .collect::<Result<Vec<CellRange>, _>>()?;
    let hidden_cols: Vec<(u32, u32)> = sheet
        .columns
        .iter()
        .filter(|c| c.hidden == Some(true))
        .map(|c| (c.min, c.max))
        .collect();
    let (mut count, mut numbers, mut sum) = (0usize, 0usize, 0.0f64);
    let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut error = false;
    // The first number, reading along the rows of the first range that has one.
    let mut first: Option<(usize, u32, u32)> = None;
    for cell in &sheet.cells {
        let times = ranges
            .iter()
            .filter(|r| {
                (r.start.row..=r.end.row).contains(&cell.row)
                    && (r.start.col..=r.end.col).contains(&cell.col)
            })
            .count();
        if times == 0
            || matches!(cell.value, DumpCellValue::Null)
            || sheet.row_info.get(&cell.row).and_then(|r| r.hidden) == Some(true)
            || hidden_cols
                .iter()
                .any(|&(a, b)| (a..=b).contains(&cell.col))
        {
            continue;
        }
        count += times;
        error |= matches!(cell.value, DumpCellValue::Error(_));
        if let Some(n) = number_of(&cell.value) {
            numbers += times;
            sum += n * times as f64;
            min = min.min(n);
            max = max.max(n);
            let range = ranges
                .iter()
                .position(|r| {
                    (r.start.row..=r.end.row).contains(&cell.row)
                        && (r.start.col..=r.end.col).contains(&cell.col)
                })
                .unwrap_or(0);
            let at = (range, cell.row, cell.col);
            if first.is_none_or(|f| at < f) {
                first = Some(at);
            }
        }
    }
    if count < 2 {
        return Ok(None);
    }
    let mut out = json!({ "count": count.to_string() });
    let Some((_, row, col)) = first.filter(|_| !error) else {
        return Ok(Some(out));
    };
    let index = CellIndex::build(sheet);
    let style = style_at(
        &workbook.styles,
        Some(effective_style_id(sheet, &index, row, col)),
    );
    let format = &style.num_fmt;
    let options = FormatOptions {
        date1904: workbook.date1904,
        ..FormatOptions::default()
    };
    let shown = |n: f64| {
        format_value(&CellValue::Number(n), format, &options)
            .text
            .trim()
            .to_owned()
    };
    out["numerical-count"] = numbers.to_string().into();
    out["average"] = shown(sum / numbers as f64).into();
    out["minimum"] = shown(min).into();
    out["maximum"] = shown(max).into();
    out["sum"] = shown(sum).into();
    Ok(Some(out))
}
