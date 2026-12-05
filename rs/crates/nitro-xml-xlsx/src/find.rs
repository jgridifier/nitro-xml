// SPDX-License-Identifier: MIT
//! Find and Replace over a workbook, the way Excel's dialog does it: within one sheet or the whole
//! workbook, by rows or by columns, looking at displayed values or at formulas, with Match case and
//! Match entire cell contents. Hidden rows and columns are searched (Excel does too); hidden sheets are not.
//!
//! The scan runs here, in the engine, over the cell lists, so a 100k-cell sheet never touches the DOM.
//! A replacement is computed per cell as the new *input text* (what the user would type), so a formula
//! stays a formula and a number the dialog changed is parsed again by the normal cell-input path.

use crate::editor::input_text::formula_bar_text;
use crate::model::{ActiveWorksheet, SheetState, WorkbookSlice};
use crate::sheet_access::CellIndex;
use crate::view::cell_view::{cell_view, CellViewOptions};
use crate::view::sheets_ref::AllSheetsRef;

/// Which sheets a search covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindScope {
    /// One sheet, by index.
    Sheet(usize),
    /// Every visible sheet, in workbook order.
    Workbook,
}

/// What to look at in each cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookIn {
    /// The text the grid shows (formula results, number formats applied).
    Values,
    /// The text the formula bar shows (`=SUM(A1:A3)` for a formula, the typed text for a constant).
    Formulas,
}

#[derive(Debug, Clone)]
pub struct FindSpec {
    pub query: String,
    pub scope: FindScope,
    pub look_in: LookIn,
    pub by_columns: bool,
    pub match_case: bool,
    pub match_entire: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindHit {
    pub sheet: u32,
    pub row: u32,
    pub col: u32,
    /// The text that matched (display text in Values mode, formula-bar text in Formulas mode).
    pub text: String,
    pub is_formula: bool,
    /// The formula as the formula bar shows it (`=A1+1`), for a formula cell.
    pub formula: Option<String>,
}

fn fold(c: char, match_case: bool) -> char {
    if match_case {
        return c;
    }
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

fn folded(s: &str, match_case: bool) -> Vec<char> {
    s.chars().map(|c| fold(c, match_case)).collect()
}

/// Start offsets (in chars) of every non-overlapping occurrence of `needle` in `hay`.
fn occurrences(hay: &[char], needle: &[char]) -> Vec<usize> {
    let mut out = Vec::new();
    if needle.is_empty() || hay.len() < needle.len() {
        return out;
    }
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if hay[i..i + needle.len()] == *needle {
            out.push(i);
            i += needle.len();
        } else {
            i += 1;
        }
    }
    out
}

/// Whether `text` matches the query under the spec's Match case / Match entire cell contents.
pub fn text_matches(text: &str, spec: &FindSpec) -> bool {
    let needle = folded(&spec.query, spec.match_case);
    let hay = folded(text, spec.match_case);
    if spec.match_entire {
        hay == needle
    } else {
        !occurrences(&hay, &needle).is_empty()
    }
}

/// `text` with every match replaced by `with`, and how many replacements that took.
/// `None` when `text` has no match.
pub fn replace_text(text: &str, spec: &FindSpec, with: &str) -> Option<(String, usize)> {
    let needle = folded(&spec.query, spec.match_case);
    let hay = folded(text, spec.match_case);
    if spec.match_entire {
        return (hay == needle).then(|| (with.to_owned(), 1));
    }
    let at = occurrences(&hay, &needle);
    if at.is_empty() {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for &s in &at {
        out.extend(&chars[from..s]);
        out.push_str(with);
        from = s + needle.len();
    }
    out.extend(&chars[from..]);
    Some((out, at.len()))
}

fn scan_sheet(
    workbook: &WorkbookSlice,
    sheets: AllSheetsRef,
    index: usize,
    sheet: &ActiveWorksheet,
    spec: &FindSpec,
    needle: &[char],
    out: &mut Vec<FindHit>,
) {
    let cell_index = CellIndex::build(sheet);
    for cell in &sheet.cells {
        let text = match spec.look_in {
            LookIn::Formulas => formula_bar_text(workbook, Some(cell)),
            LookIn::Values => {
                let opts = CellViewOptions {
                    sheet_index: Some(index),
                    all_sheets: Some(sheets),
                    ..CellViewOptions::default()
                };
                cell_view(workbook, sheet, &cell_index, cell.row, cell.col, opts).text
            }
        };
        if text.is_empty() {
            continue;
        }
        let hay = folded(&text, spec.match_case);
        let hit = if spec.match_entire {
            hay == needle
        } else {
            !occurrences(&hay, needle).is_empty()
        };
        if hit {
            out.push(FindHit {
                sheet: index as u32,
                row: cell.row,
                col: cell.col,
                text,
                is_formula: cell.formula.is_some(),
                formula: cell.formula.as_ref().map(|f| format!("={f}")),
            });
        }
    }
}

/// Every cell that matches, in Excel's search order (sheet by sheet; row by row or column by column).
/// An empty query matches nothing.
pub fn find_cells(workbook: &WorkbookSlice, sheets: AllSheetsRef, spec: &FindSpec) -> Vec<FindHit> {
    let mut out = Vec::new();
    if spec.query.is_empty() {
        return out;
    }
    let needle = folded(&spec.query, spec.match_case);
    let range = match spec.scope {
        FindScope::Sheet(i) => i..i + 1,
        FindScope::Workbook => 0..workbook.sheets.len(),
    };
    for index in range {
        let visible = workbook
            .sheets
            .get(index)
            .is_some_and(|s| s.state == SheetState::Visible);
        // A sheet asked for by index is searched even when hidden: the caller meant it.
        if !visible && !matches!(spec.scope, FindScope::Sheet(_)) {
            continue;
        }
        if let Some(sheet) = sheets.get(index) {
            scan_sheet(workbook, sheets, index, sheet, spec, &needle, &mut out);
        }
    }
    if spec.by_columns {
        out.sort_by_key(|h| (h.sheet, h.col, h.row));
    } else {
        out.sort_by_key(|h| (h.sheet, h.row, h.col));
    }
    out
}

/// The hit that follows (`forward`) or precedes `from` in search order, wrapping at the ends.
/// `from` need not be a hit. `None` when there are no hits.
pub fn step_from<'a>(
    hits: &'a [FindHit],
    from: (u32, u32, u32),
    by_columns: bool,
    forward: bool,
) -> Option<&'a FindHit> {
    let key = |h: &FindHit| {
        if by_columns {
            (h.sheet, h.col, h.row)
        } else {
            (h.sheet, h.row, h.col)
        }
    };
    let at = if by_columns {
        (from.0, from.2, from.1)
    } else {
        from
    };
    if forward {
        hits.iter().find(|h| key(h) > at).or_else(|| hits.first())
    } else {
        hits.iter()
            .rev()
            .find(|h| key(h) < at)
            .or_else(|| hits.last())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(q: &str) -> FindSpec {
        FindSpec {
            query: q.into(),
            scope: FindScope::Workbook,
            look_in: LookIn::Values,
            by_columns: false,
            match_case: false,
            match_entire: false,
        }
    }

    #[test]
    fn replace_keeps_the_rest_of_the_cell_and_counts_every_occurrence() {
        // Catches: a case-insensitive replace shifting offsets (folding changed the length) or stopping at the first occurrence.
        let (t, n) = replace_text("Foo bar FOO", &spec("foo"), "x").unwrap();
        assert_eq!((t.as_str(), n), ("x bar x", 2));
        let mut s = spec("foo");
        s.match_case = true;
        assert_eq!(replace_text("Foo", &s, "x"), None);
        s.match_case = false;
        s.match_entire = true;
        assert_eq!(replace_text("foo bar", &s, "x"), None);
        assert_eq!(replace_text("FOO", &s, "x"), Some(("x".into(), 1)));
    }

    #[test]
    fn step_wraps_and_follows_the_search_order() {
        // Catches: Find Next on the last hit staying put, or by-columns order walking rows.
        let h = |r, c| FindHit {
            sheet: 0,
            row: r,
            col: c,
            text: String::new(),
            is_formula: false,
            formula: None,
        };
        let mut hits = vec![h(0, 1), h(1, 0)];
        assert_eq!(step_from(&hits, (0, 0, 1), false, true), Some(&hits[1]));
        assert_eq!(step_from(&hits, (0, 1, 0), false, true), Some(&hits[0]));
        assert_eq!(step_from(&hits, (0, 0, 1), false, false), Some(&hits[1]));
        hits.sort_by_key(|x| (x.sheet, x.col, x.row));
        assert_eq!(hits[0].col, 0);
        assert_eq!(step_from(&hits, (0, 1, 0), true, true), Some(&hits[1]));
    }
}
