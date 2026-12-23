// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/edit/input-text.ts
// (formulaBarText / cellInputText / numberInputText); changes listed in PROVENANCE.md.
//! Formula-bar text: what the user would type to recreate the cell.

use crate::model::{ActiveWorksheet, DumpCell, DumpCellValue, WorkbookSlice};
use crate::numfmt::{format_value, is_date_format, parse_cell_input, CellValue, FormatOptions};
use crate::styles::style_at;

/// The re-typeable content of a cell (formulas keep their leading `=`).
pub fn cell_input_text(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    row: u32,
    col: u32,
) -> String {
    let cell = sheet.find_cell_pos(row, col).map(|i| &sheet.cells[i]);
    // A cell formatted as Text takes whatever is typed as text, so its content needs no apostrophe: it showed
    // `'00123`, and F2 then Enter stored the apostrophe.
    if let Some(c) = cell.filter(|c| {
        c.formula.is_none()
            && matches!(c.value, DumpCellValue::String(_))
            && style_at(&workbook.styles, c.style_id).num_fmt == "@"
    }) {
        let text = plain_text(c);
        return if text.starts_with('\'') {
            format!("'{text}")
        } else {
            text
        };
    }
    formula_bar_text(workbook, cell)
}

/// Input texts of `range` as rows (the internal clipboard of a copy, so formulas survive a paste).
/// `None` when the range holds more than `cap` cells.
pub fn cell_inputs_block(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    range: &crate::model::CellRange,
    cap: u64,
) -> Option<Vec<Vec<String>>> {
    let rows = (range.end.row - range.start.row) as u64 + 1;
    let cols = (range.end.col - range.start.col) as u64 + 1;
    if rows * cols > cap {
        return None;
    }
    let index = crate::sheet_access::CellIndex::build(sheet);
    Some(
        (range.start.row..=range.end.row)
            .map(|r| {
                (range.start.col..=range.end.col)
                    .map(|c| formula_bar_text(workbook, index.get(sheet, r, c)))
                    .collect()
            })
            .collect(),
    )
}

pub(crate) fn formula_bar_text(workbook: &WorkbookSlice, cell: Option<&DumpCell>) -> String {
    let Some(cell) = cell else {
        return String::new();
    };
    if let Some(formula) = &cell.formula {
        return format!("={formula}");
    }
    match &cell.value {
        DumpCellValue::Null => String::new(),
        DumpCellValue::Bool(true) => "TRUE".into(),
        DumpCellValue::Bool(false) => "FALSE".into(),
        DumpCellValue::Error(e) => e.to_string(),
        DumpCellValue::Number(n) => {
            let style = style_at(&workbook.styles, cell.style_id);
            number_input_text(*n, &style.num_fmt, workbook.date1904)
        }
        DumpCellValue::NumberRaw(s) => {
            // Raw `<v>` text preserved for large-integer JSON parity; a producer that wrote
            // `16.0` (or `2.50`) would otherwise seed the editor with a fraction Excel never
            // shows, so F2-append rewrites the stored value (#599). Normalise through the
            // same path as `Number` when the text parses; keep unparseable text verbatim.
            match s.trim().parse::<f64>() {
                Ok(n) if n.is_finite() => {
                    let style = style_at(&workbook.styles, cell.style_id);
                    number_input_text(n, &style.num_fmt, workbook.date1904)
                }
                _ => s.to_string(),
            }
        }
        DumpCellValue::String(_) => quote_literal(workbook.date1904, &plain_text(cell)),
    }
}

/// A text cell's characters, its rich text runs joined.
fn plain_text(cell: &DumpCell) -> String {
    match cell.rich_text() {
        Some(runs) if !runs.is_empty() => runs.iter().map(|r| r.text.as_str()).collect(),
        _ => string_value(&cell.value),
    }
}

fn string_value(value: &DumpCellValue) -> String {
    match value {
        DumpCellValue::String(s) => s.to_string(),
        _ => String::new(),
    }
}

/// Prefix text Excel would parse as a number, date, boolean, or formula.
fn quote_literal(date1904: bool, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let parsed = parse_cell_input(
        text,
        &FormatOptions {
            date1904,
            ..FormatOptions::default()
        },
    );
    let literal =
        parsed.formula.is_none() && matches!(&parsed.value, CellValue::Text(t) if t == text);
    if literal {
        text.to_owned()
    } else {
        format!("'{text}")
    }
}

fn number_input_text(value: f64, num_fmt: &str, date1904: bool) -> String {
    if is_date_format(num_fmt) {
        let whole = value.floor();
        let has_time = value != whole;
        let has_date = whole != 0.0 || !has_time;
        let format = if has_date {
            if has_time {
                "m/d/yyyy h:mm:ss AM/PM"
            } else {
                "m/d/yyyy"
            }
        } else {
            "h:mm:ss AM/PM"
        };
        return format_value(
            &CellValue::Number(value),
            format,
            &FormatOptions {
                date1904,
                ..FormatOptions::default()
            },
        )
        .text;
    }
    if is_percent_format(num_fmt) {
        return format!("{}%", plain_number(value * 100.0));
    }
    plain_number(value)
}

fn is_percent_format(num_fmt: &str) -> bool {
    let mut out = String::new();
    let mut chars = num_fmt.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            for n in chars.by_ref() {
                if n == '"' {
                    break;
                }
            }
            continue;
        }
        if c == '\\' {
            chars.next();
            continue;
        }
        out.push(c);
    }
    out.contains('%')
}

/// Excel shows 15 significant digits in the formula bar (`Number(n.toPrecision(15))`).
fn plain_number(n: f64) -> String {
    if !n.is_finite() {
        return "0".into();
    }
    let rounded = round_sig(n, 15);
    if !rounded.is_finite() {
        return "0".into();
    }
    let mut buf = ryu::Buffer::new();
    let text = buf.format_finite(rounded);
    // ryu always prints a fraction (`16.0`); Excel edits the stored `16`.
    text.strip_suffix(".0").unwrap_or(text).to_owned()
}

fn round_sig(n: f64, digits: i32) -> f64 {
    let abs = n.abs();
    if abs == 0.0 {
        return 0.0;
    }
    let exp = abs.log10().floor() as i32;
    let scale = 10f64.powi(digits - 1 - exp);
    if !scale.is_finite() || scale == 0.0 {
        return n;
    }
    (n * scale).round() / scale
}

#[cfg(test)]
mod tests {
    use super::plain_number;
    use super::{formula_bar_text, DumpCell, DumpCellValue, WorkbookSlice};
    use crate::workbook::{default_cell_style, default_theme};

    fn book() -> WorkbookSlice {
        WorkbookSlice {
            format: "xlsx".into(),
            date1904: false,
            active_sheet: 0,
            sheets: vec![],
            defined_names: vec![],
            theme: default_theme(),
            styles: vec![default_cell_style()],
            named_styles: vec![],
            xf_map: vec![0],
            palette: None,
            dxfs: vec![],
            shared_strings: vec![],
            warnings: vec![],
            full_calc_on_load: None,
            structure_locked: None,
            calc_mode: None,
            iterate: None,
            workbook_password_hash: None,
            workbook_modern_hash: None,
            active_worksheet: None,
            charts_follow_cells: false,
        }
    }

    fn cell(value: DumpCellValue) -> DumpCell {
        DumpCell {
            row: 0,
            col: 0,
            value,
            type_tag: None,
            formula: None,
            style_id: None,
            ext: None,
        }
    }

    fn seed(value: DumpCellValue) -> String {
        let book = book();
        let c = cell(value);
        formula_bar_text(&book, Some(&c))
    }

    #[test]
    fn plain_number_has_no_trailing_point_zero() {
        // Catches: F2 seeding `16.0` so typing `9` stored 16.09 instead of 169 (#599).
        assert_eq!(plain_number(16.0), "16");
        assert_eq!(plain_number(-20.0), "-20");
        assert_eq!(plain_number(0.0), "0");
        assert_eq!(plain_number(2.5), "2.5");
        assert_eq!(plain_number(0.1 + 0.2), "0.3");
    }

    #[test]
    fn raw_number_seed_is_normalised_like_a_loaded_number() {
        // Catches: a raw `<v>` of `16.0` (or `2.50`) seeding the editor verbatim, so F2-append
        // rewrote the stored value (16 + 9 -> 16.09 instead of 169) (#599).
        assert_eq!(seed(DumpCellValue::NumberRaw("16.0".into())), "16");
        assert_eq!(seed(DumpCellValue::NumberRaw("2.50".into())), "2.5");
        assert_eq!(seed(DumpCellValue::NumberRaw("16".into())), "16");
        assert_eq!(seed(DumpCellValue::NumberRaw("-20.0".into())), "-20");
        assert_eq!(seed(DumpCellValue::Number(16.0)), "16");
        assert_eq!(seed(DumpCellValue::Number(2.5)), "2.5");
    }

    #[test]
    fn unparseable_raw_number_seed_is_kept_verbatim() {
        // Catches: normalising a non-numeric raw value into something else instead of
        // leaving the preserved text alone (#599).
        assert_eq!(seed(DumpCellValue::NumberRaw("abc".into())), "abc");
        assert_eq!(seed(DumpCellValue::NumberRaw("".into())), "");
    }
}
