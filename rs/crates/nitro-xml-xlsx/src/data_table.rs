// SPDX-License-Identifier: MIT
//! What-If Analysis data tables (`{=TABLE(row_input, col_input)}`, #1451).
//!
//! Excel stores a data table once, on the top-left cell of its result range:
//! `<f t="dataTable" ref="C4:G8" dt2D="1" dtr="1" r1="B20" r2="B21"/>`. The other result cells hold
//! values only. The layout around `ref` says what is calculated:
//!
//! - two inputs (`dt2D`): the formula sits above-left of `ref`, row input values in the row above,
//!   column input values in the column to the left; `r1` is the row input cell, `r2` the column one.
//! - one input down a column (`dtr="0"`): input values in the column to the left, one formula per
//!   result column in the row above; `r1` is the column input cell.
//! - one input across a row (`dtr="1"`): input values in the row above, one formula per result row in
//!   the column to the left; `r1` is the row input cell.
//!
//! Each result cell is the formula's value with the input cell(s) set to that cell's input values.

use crate::address::{format_address, format_range, parse_address, parse_range};
use crate::model::{CellAddress, CellRange};

/// One data table of a worksheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataTable {
    /// The result cells (`ref`).
    pub range: CellRange,
    /// The cell the row input values go into (`TABLE(row_input, ...)`).
    pub row_input: Option<CellAddress>,
    /// The cell the column input values go into (`TABLE(..., col_input)`).
    pub col_input: Option<CellAddress>,
    /// `del1` / `del2`: the input cell was deleted; Excel shows `#REF!` in the table.
    pub deleted: bool,
}

impl DataTable {
    /// The `<f>` Excel stores on the top-left result cell.
    pub fn f_xml(&self) -> String {
        let reference = format_range(&self.range);
        let addr = |a: &CellAddress| format_address(a);
        let del = if self.deleted { " del1=\"1\"" } else { "" };
        match (&self.row_input, &self.col_input) {
            (Some(r), Some(c)) => format!(
                "<f t=\"dataTable\" ref=\"{reference}\" dt2D=\"1\" dtr=\"1\" r1=\"{}\" r2=\"{}\"{del}/>",
                addr(r),
                addr(c)
            ),
            (Some(r), None) => format!(
                "<f t=\"dataTable\" ref=\"{reference}\" dt2D=\"0\" dtr=\"1\" r1=\"{}\"{del}/>",
                addr(r)
            ),
            (None, Some(c)) => format!(
                "<f t=\"dataTable\" ref=\"{reference}\" dt2D=\"0\" dtr=\"0\" r1=\"{}\"{del}/>",
                addr(c)
            ),
            (None, None) => format!("<f t=\"dataTable\" ref=\"{reference}\"{del}/>"),
        }
    }

    /// How the formula bar shows every cell of the table: `{=TABLE(B20,B21)}`.
    pub fn formula_text(&self) -> String {
        let a = |x: &Option<CellAddress>| x.as_ref().map(format_address).unwrap_or_default();
        format!("{{=TABLE({},{})}}", a(&self.row_input), a(&self.col_input))
    }

    /// The input cell(s) and, for result cell (`row`, `col`), the formula cell and the values' cells:
    /// `(formula, [(input cell, value cell)])`. `None` when the table has no room for its formula row or
    /// column (a `ref` on row 1 or column A) or no input cell.
    pub fn plan(
        &self,
        row: u32,
        col: u32,
    ) -> Option<(CellAddress, Vec<(CellAddress, CellAddress)>)> {
        let top = self.range.start.row.checked_sub(1)?;
        let left = self.range.start.col.checked_sub(1)?;
        let at = |row, col| CellAddress { row, col };
        match (&self.row_input, &self.col_input) {
            (Some(r), Some(c)) => {
                Some((at(top, left), vec![(*r, at(top, col)), (*c, at(row, left))]))
            }
            (Some(r), None) => Some((at(row, left), vec![(*r, at(top, col))])),
            (None, Some(c)) => Some((at(top, col), vec![(*c, at(row, left))])),
            (None, None) => None,
        }
    }

    /// For the editor's undo snapshots.
    pub fn to_json(&self) -> serde_json::Value {
        let a = |x: &Option<CellAddress>| x.as_ref().map(format_address);
        serde_json::json!({
            "ref": format_range(&self.range),
            "rowInput": a(&self.row_input),
            "colInput": a(&self.col_input),
            "deleted": self.deleted,
        })
    }

    pub fn from_json(v: &serde_json::Value) -> Option<Self> {
        let a = |k: &str| v.get(k).and_then(|x| x.as_str()).and_then(parse_address);
        Some(Self {
            range: v
                .get("ref")
                .and_then(|x| x.as_str())
                .and_then(parse_range)?,
            row_input: a("rowInput"),
            col_input: a("colInput"),
            deleted: v.get("deleted").and_then(|x| x.as_bool()).unwrap_or(false),
        })
    }

    pub fn contains(&self, row: u32, col: u32) -> bool {
        row >= self.range.start.row
            && row <= self.range.end.row
            && col >= self.range.start.col
            && col <= self.range.end.col
    }
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = tag[from..].find(name) {
        let at = from + i;
        let before = tag[..at].chars().last();
        let rest = &tag[at + name.len()..];
        if before.is_some_and(char::is_whitespace) && rest.starts_with("=\"") {
            let value = &rest[2..];
            return value.find('"').map(|end| &value[..end]);
        }
        from = at + name.len();
    }
    None
}

fn flag(tag: &str, name: &str) -> bool {
    matches!(attr(tag, name), Some("1" | "true"))
}

/// Every data table in a worksheet part, read from the `<f t="dataTable">` elements of its cells.
pub fn scan_worksheet(xml: &str) -> Vec<DataTable> {
    let mut out = Vec::new();
    if !xml.contains("dataTable") {
        return out;
    }
    let mut from = 0;
    while let Some(i) = xml[from..].find("t=\"dataTable\"") {
        let at = from + i;
        from = at + 13;
        let Some(open) = xml[..at].rfind('<') else {
            continue;
        };
        let Some(close) = xml[at..].find('>') else {
            continue;
        };
        let tag = &xml[open..at + close + 1];
        // `<f ...>` or a prefixed `<x:f ...>`.
        let name = tag[1..]
            .split(|c: char| c.is_whitespace())
            .next()
            .unwrap_or("");
        if name != "f" && !name.ends_with(":f") {
            continue;
        }
        let Some(range) = attr(tag, "ref").and_then(parse_range) else {
            continue;
        };
        let r1 = attr(tag, "r1").and_then(parse_address);
        let r2 = attr(tag, "r2").and_then(parse_address);
        let (row_input, col_input) = if flag(tag, "dt2D") {
            (r1, r2)
        } else if flag(tag, "dtr") {
            (r1, None)
        } else {
            (None, r1)
        };
        out.push(DataTable {
            range,
            row_input,
            col_input,
            deleted: flag(tag, "del1") || flag(tag, "del2"),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_data_table_attributes_read_into_the_wrong_inputs() {
        // Catches: a 2-D table's r1 / r2 swapped (row input values substituted into the column input cell), a
        // one-input table read as the wrong orientation, or the `<f>` written back differently than Excel wrote it.
        let xml = r#"<sheetData><row r="4"><c r="C4"><f t="dataTable" ref="C4:G8" dt2D="1" dtr="1" r1="B20" r2="B21"/><v>1</v></c></row>
<row r="9"><c r="B9"><f t="dataTable" ref="B9:B12" dt2D="0" dtr="0" r1="A1"/></c><c r="E9"><x:f t="dataTable" ref="E9:H9" dtr="1" r1="A2"/></c></row></sheetData>"#;
        let tables = scan_worksheet(xml);
        assert_eq!(tables.len(), 3);
        assert_eq!(format_range(&tables[0].range), "C4:G8");
        assert_eq!(
            tables[0].row_input.as_ref().map(format_address).as_deref(),
            Some("B20")
        );
        assert_eq!(
            tables[0].col_input.as_ref().map(format_address).as_deref(),
            Some("B21")
        );
        assert_eq!(tables[1].row_input, None);
        assert_eq!(
            tables[1].col_input.as_ref().map(format_address).as_deref(),
            Some("A1")
        );
        assert_eq!(
            tables[2].row_input.as_ref().map(format_address).as_deref(),
            Some("A2")
        );
        assert_eq!(
            tables[0].f_xml(),
            r#"<f t="dataTable" ref="C4:G8" dt2D="1" dtr="1" r1="B20" r2="B21"/>"#
        );
        assert_eq!(tables[0].formula_text(), "{=TABLE(B20,B21)}");
        // Result D6 of the 2-D table: corner formula B3, growth from D3, WACC from B6.
        let (formula, inputs) = tables[0].plan(5, 3).expect("plan");
        assert_eq!(format_address(&formula), "B3");
        assert_eq!(format_address(&inputs[0].1), "D3");
        assert_eq!(format_address(&inputs[1].1), "B6");
    }
}
