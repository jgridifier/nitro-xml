// SPDX-License-Identifier: MIT
//! Pick From Drop-down List (#1248): the entries Excel's AutoComplete offers for a cell. They are the distinct
//! text values of the column block touching the cell, above and below it, with numbers, dates, booleans, errors
//! and blanks left out, sorted without regard to case.

use std::collections::BTreeMap;

use crate::model::{ActiveWorksheet, DumpCellValue};

/// Most entries one list holds (the grid cannot show more than a column's worth anyway).
const MAX_ENTRIES: usize = 100_000;

/// The text of a cell that AutoComplete lists, `None` for blanks and every other kind of value.
fn text_of(value: &DumpCellValue) -> Option<&str> {
    match value {
        DumpCellValue::String(s) if !s.is_empty() => Some(s),
        _ => None,
    }
}

/// The distinct text values of the contiguous non-blank cells above and below `(row, col)`, plus the cell itself
/// when it holds text, sorted case-insensitively; a repeat in another case keeps its first spelling (top to bottom).
pub fn autocomplete_values(sheet: &ActiveWorksheet, row: u32, col: u32) -> Vec<String> {
    let in_column: BTreeMap<u32, &DumpCellValue> = sheet
        .cells
        .iter()
        .filter(|c| c.col == col && !matches!(c.value, DumpCellValue::Null))
        .map(|c| (c.row, &c.value))
        .collect();
    let mut rows: Vec<u32> = Vec::new();
    // Up from the cell above, then down from the cell below: each stops at the first blank.
    let mut at = row;
    while at > 0 && in_column.contains_key(&(at - 1)) {
        at -= 1;
        rows.push(at);
    }
    let mut at = row;
    while at < u32::MAX && in_column.contains_key(&(at + 1)) {
        at += 1;
        rows.push(at);
    }
    if in_column.contains_key(&row) {
        rows.push(row);
    }
    rows.sort_unstable();
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<String> = Vec::new();
    for r in rows {
        let Some(text) = in_column.get(&r).and_then(|v| text_of(v)) else {
            continue;
        };
        if out.len() < MAX_ENTRIES && seen.insert(text.to_lowercase()) {
            out.push(text.to_owned());
        }
    }
    out.sort_by_cached_key(|t| t.to_lowercase());
    out
}
