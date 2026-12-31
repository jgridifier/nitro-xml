// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/write/sheet-data.ts; changes listed in PROVENANCE.md.
//! `<sheetData>` in row and column order. Dynamic-array formulas are written as
//! `t="array"` anchors with an XLDAPR `cm` index.

use std::collections::HashMap;
use std::io::Write;

use crate::address::{column_label, format_range};
use crate::formula_text::add_future_prefixes;
use crate::model::{ActiveWorksheet, CellAddress, CellRange, DumpCell, DumpCellValue, RowInfo};

use super::dynamic_array::needs_array_evaluation;
use super::shared_strings::{rich_string_xml, SharedStringTable};
use super::xml_out::{
    attr_bool, attr_f64, attr_u32, encode_escapes, escape_text, push_escaped_text, push_integer,
    push_number,
};

pub(super) const MAX_CELL_TEXT: usize = 32_767;

/// The `s` (or `style`) a model style id is written as. `xf_of[id]` is the `cellXfs` index that the
/// saved `styles.xml` holds for it: the id itself when the styles part is rewritten, or the first
/// source `xf` it came from when the part is kept as it was (the model folds duplicate `xf`s together).
pub(super) fn style_attr(style_id: Option<u32>, xf_of: &[u32]) -> Option<u32> {
    style_id
        .filter(|id| *id > 0)
        .and_then(|id| xf_of.get(id as usize).copied())
        .filter(|xf| *xf > 0)
}

pub(super) fn stored_error(code: &str) -> &str {
    if code == "#SPILL!" || code == "#CALC!" {
        "#VALUE!"
    } else {
        code
    }
}

/// Spill footprint per anchor `(row, col)`: the bottom-right corner of the cells that spilled from it.
pub(super) type Spills = HashMap<(u32, u32), CellAddress>;

pub(super) fn spill_extents(sheet: &ActiveWorksheet) -> Spills {
    let mut out: Spills = HashMap::new();
    for cell in &sheet.cells {
        let Some(anchor) = cell.spill_anchor() else {
            continue;
        };
        let corner = out.entry((anchor.row, anchor.col)).or_insert(CellAddress {
            row: anchor.row,
            col: anchor.col,
        });
        corner.row = corner.row.max(cell.row);
        corner.col = corner.col.max(cell.col);
    }
    out
}

/// `array`: the formula's text alone asks for it ([`needs_array_evaluation`]).
fn is_dynamic_formula(cell: &DumpCell, spills: &Spills, array: bool) -> bool {
    if cell.array_range().is_some() || cell.legacy_formula() == Some(true) {
        return false;
    }
    if cell.dynamic_array() == Some(true) || spills.contains_key(&(cell.row, cell.col)) {
        return true;
    }
    if let DumpCellValue::Error(code) = &cell.value {
        if &**code == "#SPILL!" {
            return true;
        }
    }
    array
}

/// What the text of a formula says about how it is stored.
#[derive(Clone, Copy)]
struct FormulaKind {
    /// [`needs_array_evaluation`].
    array: bool,
    /// Some function of it takes an `_xlfn.` prefix in the file.
    prefixed: bool,
}

impl FormulaKind {
    fn of(formula: &str) -> Self {
        Self {
            array: needs_array_evaluation(formula),
            prefixed: add_future_prefixes(formula) != formula,
        }
    }
}

/// [`FormulaKind`]s by formula shape. The formulas of a filled column differ only in their row numbers, and those do
/// not change the kind, so each shape is parsed once.
#[derive(Default)]
struct FormulaKinds {
    seen: HashMap<String, FormulaKind>,
    shape: String,
}

impl FormulaKinds {
    /// Shapes kept; formulas beyond them are parsed one by one.
    const MOST: usize = 4096;

    fn of(&mut self, formula: &str) -> FormulaKind {
        formula_shape(formula, &mut self.shape);
        if let Some(kind) = self.seen.get(&self.shape) {
            return *kind;
        }
        let kind = FormulaKind::of(formula);
        if self.seen.len() < Self::MOST {
            self.seen.insert(self.shape.clone(), kind);
        }
        kind
    }
}

/// `formula` with every row number (one to six digits that end a word, as in `A12` or `$B$7`) written as `1`. Digits
/// that can be part of a function's name (`LOG10(`, `T.DIST.2T(`) or of a decimal stay.
fn formula_shape(formula: &str, shape: &mut String) {
    shape.clear();
    let bytes = formula.as_bytes();
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let word_goes_on = bytes.get(i).is_some_and(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b'_' | b'$' | b'\\' | b'.' | b'?' | b'(')
                || !b.is_ascii()
        });
        let decimal = start > 0 && bytes[start - 1] == b'.';
        if word_goes_on || decimal || i - start > 6 || bytes[start] == b'0' {
            continue;
        }
        shape.push_str(&formula[copied..start]);
        shape.push('1');
        copied = i;
    }
    shape.push_str(&formula[copied..]);
}

/// Everything the cells of one sheet are written with.
struct CellWriter<'s, 'x, 'a> {
    strings: &'s mut SharedStringTable<'x, 'a>,
    xf_of: &'s [u32],
    dynamic_cm: u32,
    dynamic_used: &'s mut bool,
    spills: Spills,
    /// `<f>` of the data tables, by their top-left result cell.
    tables: HashMap<(u32, u32), String>,
    kinds: FormulaKinds,
    /// Column letters by column.
    labels: Vec<String>,
}

/// `<v>` of a cell, before it is known whether the cell has one.
enum CellText<'a> {
    None,
    Number(f64),
    /// Written as it is.
    Raw(&'a str),
    Escaped(String),
    Id(usize),
    /// `<is>` in place of `<v>`.
    Inline(String),
}

impl<'a> CellWriter<'_, '_, 'a> {
    /// `row` is the cell's row number as the file writes it.
    fn cell(&mut self, out: &mut String, row: &str, cell: &'a DumpCell) {
        while self.labels.len() <= cell.col as usize {
            self.labels.push(column_label(self.labels.len() as u32));
        }
        let mut t: Option<&str> = None;
        let mut v = CellText::None;
        match &cell.value {
            DumpCellValue::Number(n) => {
                if n.is_finite() {
                    v = CellText::Number(*n);
                } else {
                    t = Some("e");
                    v = CellText::Raw("#NUM!");
                }
            }
            DumpCellValue::NumberRaw(raw) => v = CellText::Raw(raw),
            DumpCellValue::Bool(b) => {
                t = Some("b");
                v = CellText::Raw(if *b { "1" } else { "0" });
            }
            DumpCellValue::String(text) => {
                // A text of fewer bytes than the limit has fewer characters too.
                let long = text.len() > MAX_CELL_TEXT && text.chars().count() > MAX_CELL_TEXT;
                let cut: Option<String> = long.then(|| text.chars().take(MAX_CELL_TEXT).collect());
                let runs = cell.rich_text().map(Vec::as_slice);
                let shown = cut.as_deref().unwrap_or(text);
                if cell.formula.is_some() {
                    t = Some("str");
                    v = CellText::Escaped(escape_text(&encode_escapes(shown)));
                } else if self.strings.inline {
                    t = Some("inlineStr");
                    v = CellText::Inline(rich_string_xml(shown, runs));
                } else {
                    t = Some("s");
                    v = CellText::Id(if cut.is_none() && runs.is_none() {
                        self.strings.plain_id(text)
                    } else {
                        self.strings.id(shown, runs)
                    });
                }
            }
            DumpCellValue::Error(code) => {
                t = Some("e");
                v = CellText::Raw(stored_error(code));
            }
            DumpCellValue::Null => {}
        }
        let kind = cell.formula.as_deref().map(|f| self.kinds.of(f));
        let dynamic = kind.is_some_and(|k| is_dynamic_formula(cell, &self.spills, k.array));

        out.push_str("<c r=\"");
        out.push_str(&self.labels[cell.col as usize]);
        out.push_str(row);
        out.push('"');
        if let Some(s) = style_attr(cell.style_id, self.xf_of) {
            out.push_str(" s=\"");
            push_integer(out, u64::from(s));
            out.push('"');
        }
        if let Some(t) = t {
            out.push_str(" t=\"");
            out.push_str(t);
            out.push('"');
        }
        if dynamic {
            *self.dynamic_used = true;
            out.push_str(" cm=\"");
            push_integer(out, u64::from(self.dynamic_cm));
            out.push('"');
        }
        let open_end = out.len();
        out.push('>');

        if let (Some(formula), Some(kind)) = (&cell.formula, kind) {
            if dynamic {
                // Excel stores the whole spill range in `ref`; a one-cell `ref` would make the cached
                // spilled values constants that block the spill on the next recalculation.
                let start = CellAddress {
                    row: cell.row,
                    col: cell.col,
                };
                let end = self
                    .spills
                    .get(&(cell.row, cell.col))
                    .copied()
                    .unwrap_or(start);
                out.push_str("<f t=\"array\" ref=\"");
                out.push_str(&format_range(&CellRange { start, end }));
                out.push_str("\" aca=\"false\">");
            } else if let Some(range) = cell.array_range() {
                out.push_str("<f t=\"array\" ref=\"");
                out.push_str(&format_range(range));
                out.push_str("\">");
            } else {
                out.push_str("<f>");
            }
            if kind.prefixed {
                push_escaped_text(out, &add_future_prefixes(formula));
            } else {
                push_escaped_text(out, formula);
            }
            out.push_str("</f>");
        } else if !self.tables.is_empty() {
            // The data table (#1451) is stored on its top-left result cell.
            if let Some(table) = self.tables.get(&(cell.row, cell.col)) {
                out.push_str(table);
            }
        }
        match v {
            CellText::None => {}
            // An empty text result still has its `<v>`.
            CellText::Raw("") => {}
            CellText::Number(n) => {
                out.push_str("<v>");
                push_number(out, n);
                out.push_str("</v>");
            }
            CellText::Raw(text) => {
                out.push_str("<v>");
                out.push_str(text);
                out.push_str("</v>");
            }
            CellText::Escaped(text) => {
                out.push_str("<v>");
                out.push_str(&text);
                out.push_str("</v>");
            }
            CellText::Id(id) => {
                out.push_str("<v>");
                push_integer(out, id as u64);
                out.push_str("</v>");
            }
            CellText::Inline(body) => {
                out.push_str("<is>");
                out.push_str(&body);
                out.push_str("</is>");
            }
        }
        if out.len() == open_end + 1 {
            out.truncate(open_end);
            out.push_str("/>");
        } else {
            out.push_str("</c>");
        }
    }
}

fn row_open(out: &mut String, row: u32, info: Option<&RowInfo>, xf_of: &[u32]) {
    out.push_str(" r=\"");
    push_integer(out, u64::from(row) + 1);
    out.push('"');
    let Some(info) = info else { return };
    let s = style_attr(info.style_id, xf_of);
    for attr in [
        attr_u32("s", s),
        attr_bool("customFormat", s.map(|_| true)),
        attr_f64("ht", info.height),
        attr_bool("hidden", info.hidden.filter(|v| *v)),
        attr_bool("customHeight", info.custom_height.filter(|v| *v)),
        attr_f64("outlineLevel", info.outline_level.filter(|v| *v != 0.0)),
        attr_bool("collapsed", info.collapsed.filter(|v| *v)),
    ] {
        out.push_str(&attr);
    }
}

/// Bytes of rows collected before they are written on.
const ROWS_CHUNK: usize = 64 * 1024;

/// The cells in row and column order; of two at one address the later one counts. `None` when they are in that order
/// already, as they are in a sheet that was read from a file.
fn sorted_cells(cells: &[DumpCell]) -> Option<Vec<u32>> {
    let place = |c: &DumpCell| (c.row, c.col);
    if cells.windows(2).all(|w| place(&w[0]) < place(&w[1])) {
        return None;
    }
    let mut order: Vec<u32> = (0..cells.len() as u32).collect();
    // By index within one address, so the last of each run is the one to keep.
    order.sort_unstable_by_key(|&i| (place(&cells[i as usize]), i));
    let mut kept: Vec<u32> = Vec::with_capacity(order.len());
    for i in order {
        match kept.last_mut() {
            Some(last) if place(&cells[*last as usize]) == place(&cells[i as usize]) => *last = i,
            _ => kept.push(i),
        }
    }
    Some(kept)
}

/// `<sheetData>` for one worksheet.
pub fn write_sheet_data<'a>(
    out: &mut dyn Write,
    strings: &mut SharedStringTable<'_, 'a>,
    xf_of: &[u32],
    dynamic_cm: u32,
    dynamic_used: &mut bool,
    sheet: &'a ActiveWorksheet,
) -> std::io::Result<()> {
    let order = sorted_cells(&sheet.cells);
    let count = order.as_ref().map_or(sheet.cells.len(), Vec::len);
    let nth = |i: usize| match &order {
        Some(order) => &sheet.cells[order[i] as usize],
        None => &sheet.cells[i],
    };
    let mut writer = CellWriter {
        strings,
        xf_of,
        dynamic_cm,
        dynamic_used,
        spills: spill_extents(sheet),
        tables: sheet
            .data_tables
            .iter()
            .map(|t| ((t.range.start.row, t.range.start.col), t.f_xml()))
            .collect(),
        kinds: FormulaKinds::default(),
        labels: Vec::new(),
    };
    let mut infos = sheet.row_info.iter().peekable();
    let mut text = String::with_capacity(ROWS_CHUNK + ROWS_CHUNK / 4);
    text.push_str("<sheetData");
    let opened = text.len();
    text.push('>');
    let mut any = false;
    let mut row_name = String::new();
    let mut at = 0;
    loop {
        let cells_row = (at < count).then(|| nth(at).row);
        let info_row = infos.peek().map(|(row, _)| **row);
        let row = match (cells_row, info_row) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => break,
        };
        let info = infos.next_if(|(at, _)| **at == row).map(|(_, info)| info);
        any = true;
        text.push_str("<row");
        row_open(&mut text, row, info, xf_of);
        if cells_row != Some(row) {
            text.push_str("/>");
        } else {
            text.push('>');
            row_name.clear();
            push_integer(&mut row_name, u64::from(row) + 1);
            while at < count && nth(at).row == row {
                writer.cell(&mut text, &row_name, nth(at));
                at += 1;
                if text.len() >= ROWS_CHUNK {
                    out.write_all(text.as_bytes())?;
                    text.clear();
                }
            }
            text.push_str("</row>");
        }
    }
    if any {
        text.push_str("</sheetData>");
    } else {
        text.truncate(opened);
        text.push_str("/>");
    }
    out.write_all(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::{formula_shape, sorted_cells, FormulaKind, FormulaKinds};
    use crate::model::{DumpCell, DumpCellValue};

    fn shape(formula: &str) -> String {
        let mut out = String::new();
        formula_shape(formula, &mut out);
        out
    }

    #[test]
    fn formulas_of_one_shape_are_stored_alike_and_others_are_kept_apart() {
        // Catches: a function whose name holds digits (`T.DIST.2T`) taken for another formula's shape, so it loses its
        // `_xlfn.` prefix and Excel shows #NAME?; or a range formula saved without its array flag (or the reverse).
        assert_eq!(shape("SUM($B$12:C900)*A7"), "SUM($B$1:C1)*A1");
        for kept in [
            "LOG10(1.25)",
            "T.DIST.2T(",
            "R1C",
            "A0",
            "A1234567",
            "_x5.y",
        ] {
            assert_eq!(shape(kept), kept);
        }
        let formulas = [
            "C2*D2",
            "C31*D31",
            "SUM(A1:A5)",
            "SUM(A1:A900)",
            "A1:A5*2",
            "A7:A9*2",
            "T.DIST.2T(1,2)",
            "T.DIST(1,2,TRUE)",
            "LOG10(5)",
            "SEQUENCE(3)",
            "SEQUENCE(12)",
            "IF(A2>5,\"x9\",B4)",
            "XLOOKUP(A1,B1:B9,C1:C9)",
            "STDEV.S(A1:A4)",
            "Tax2024*2",
            "'Q1 2026'!A1+1",
        ];
        let mut kinds = FormulaKinds::default();
        for formula in formulas.iter().chain(&formulas) {
            let (seen, own) = (kinds.of(formula), FormulaKind::of(formula));
            assert_eq!(
                (seen.array, seen.prefixed),
                (own.array, own.prefixed),
                "{formula}"
            );
        }
    }

    #[test]
    fn cells_out_of_order_are_sorted_and_the_last_of_a_pair_wins() {
        // Catches: a cell typed left of the ones already in its row being written after them (Excel repairs the file),
        // or the old value of a cell stored twice being the one saved.
        let cell = |row, col, n| DumpCell::plain(row, col, DumpCellValue::Number(n));
        let in_order = [cell(0, 0, 1.0), cell(0, 2, 2.0), cell(1, 0, 3.0)];
        assert_eq!(sorted_cells(&in_order), None);
        let mixed = [
            cell(1, 0, 1.0),
            cell(0, 2, 2.0),
            cell(0, 0, 3.0),
            cell(0, 2, 4.0),
        ];
        assert_eq!(sorted_cells(&mixed), Some(vec![2, 3, 0]));
    }
}
