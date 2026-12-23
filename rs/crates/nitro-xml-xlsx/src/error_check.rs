// SPDX-License-Identifier: MIT
//! Error checking as Excel does it: the cells that carry a green triangle and why.
//!
//! Three rules are checked: a text cell that holds a number (Number Stored as Text), a formula that differs from
//! the pattern of the formulas next to it (Inconsistent Formula), and a formula that evaluates to an error value.
//! `<ignoredErrors>` of the sheet part says which cells a person told Excel to leave alone; it is read into
//! [`IgnoredError`] and honoured by [`check`], and written back by [`ignored_errors_xml`] once Ignore Error
//! changed it (an untouched sheet carries its element byte for byte).

use nitro_xml_opc::xml::Element;

use crate::address::format_range;
use crate::formula_translate::translate_formula;
use crate::model::{ActiveWorksheet, CellRange, DumpCell, DumpCellValue};
use crate::numfmt::{is_date_format, parse_cell_input, CellValue, FormatOptions};
use crate::sheet_props::parse_sqref;
use crate::xml_util::{att, bool_attr, x_children};

/// One check Excel can be told to ignore: the boolean attributes of `<ignoredError>`, in schema order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    EvalError,
    TwoDigitTextYear,
    NumberStoredAsText,
    /// Formula inconsistent with the formulas around it.
    Formula,
    FormulaRange,
    UnlockedFormula,
    EmptyCellReference,
    ListDataValidation,
    CalculatedColumn,
}

const RULES: [Rule; 9] = [
    Rule::EvalError,
    Rule::TwoDigitTextYear,
    Rule::NumberStoredAsText,
    Rule::Formula,
    Rule::FormulaRange,
    Rule::UnlockedFormula,
    Rule::EmptyCellReference,
    Rule::ListDataValidation,
    Rule::CalculatedColumn,
];

impl Rule {
    /// The attribute name in `<ignoredError>`.
    pub fn attr(self) -> &'static str {
        match self {
            Rule::EvalError => "evalError",
            Rule::TwoDigitTextYear => "twoDigitTextYear",
            Rule::NumberStoredAsText => "numberStoredAsText",
            Rule::Formula => "formula",
            Rule::FormulaRange => "formulaRange",
            Rule::UnlockedFormula => "unlockedFormula",
            Rule::EmptyCellReference => "emptyCellReference",
            Rule::ListDataValidation => "listDataValidation",
            Rule::CalculatedColumn => "calculatedColumn",
        }
    }

    fn bit(self) -> u16 {
        1 << (self as u16)
    }
}

/// One `<ignoredError sqref="…" rule="1"…/>`: the cells and the checks left off for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoredError {
    pub sqref: Vec<CellRange>,
    /// Bit per [`Rule`], in schema order.
    pub rules: u16,
}

impl IgnoredError {
    fn covers(&self, row: u32, col: u32) -> bool {
        self.sqref.iter().any(|r| {
            row >= r.start.row && row <= r.end.row && col >= r.start.col && col <= r.end.col
        })
    }
}

/// `<ignoredErrors>` of a sheet part. A rule value other than `1` / `true` is off, as in Excel.
pub fn read_ignored_errors(node: Option<&Element>) -> Vec<IgnoredError> {
    let Some(node) = node else {
        return Vec::new();
    };
    x_children(node, "ignoredError")
        .into_iter()
        .map(|e| IgnoredError {
            sqref: parse_sqref(att(Some(e), "sqref").unwrap_or("")),
            rules: RULES
                .iter()
                .filter(|r| bool_attr(Some(e), r.attr()) == Some(true))
                .fold(0, |bits, r| bits | r.bit()),
        })
        .collect()
}

/// The `<ignoredErrors>` element for `list` (empty text for none: the element is then left out).
pub fn ignored_errors_xml(list: &[IgnoredError]) -> String {
    if list.is_empty() {
        return String::new();
    }
    let mut out = String::from("<ignoredErrors>");
    for e in list {
        let sqref: Vec<String> = e.sqref.iter().map(format_range).collect();
        out.push_str(&format!("<ignoredError sqref=\"{}\"", sqref.join(" ")));
        for rule in RULES {
            if e.rules & rule.bit() != 0 {
                out.push_str(&format!(" {}=\"1\"", rule.attr()));
            }
        }
        out.push_str("/>");
    }
    out.push_str("</ignoredErrors>");
    out
}

/// Whether `rule` is turned off for the cell.
pub fn is_ignored(list: &[IgnoredError], rule: Rule, row: u32, col: u32) -> bool {
    list.iter()
        .any(|e| e.rules & rule.bit() != 0 && e.covers(row, col))
}

/// Leave `rule` off for each of `cells`. Cells already ignored are not added twice; the new ones join the entry that
/// holds exactly this rule, or start one.
pub fn ignore_cells(list: &mut Vec<IgnoredError>, rule: Rule, cells: &[(u32, u32)]) {
    for &(row, col) in cells {
        if is_ignored(list, rule, row, col) {
            continue;
        }
        let one = CellRange {
            start: crate::model::CellAddress { row, col },
            end: crate::model::CellAddress { row, col },
        };
        match list.iter_mut().find(|e| e.rules == rule.bit()) {
            Some(e) => e.sqref.push(one),
            None => list.push(IgnoredError {
                sqref: vec![one],
                rules: rule.bit(),
            }),
        }
    }
}

/// What is wrong with a flagged cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    NumberAsText,
    /// The formulas on both sides of the cell, in a row or a column, agree with each other and not with it. A fix
    /// exists for the side whose neighbour the formula should copy.
    Inconsistent {
        above: bool,
        left: bool,
    },
    /// The error value the formula evaluates to (`#DIV/0!`).
    Error(String),
}

/// A fix the smart tag offers; `id` is what the host sends back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub id: &'static str,
    pub label: &'static str,
}

impl Finding {
    pub fn rule(&self) -> Rule {
        match self {
            Finding::NumberAsText => Rule::NumberStoredAsText,
            Finding::Inconsistent { .. } => Rule::Formula,
            Finding::Error(_) => Rule::EvalError,
        }
    }

    /// The name Excel gives the error, the smart tag menu's heading.
    pub fn heading(&self) -> &'static str {
        match self {
            Finding::NumberAsText => "Number Stored as Text",
            Finding::Inconsistent { .. } => "Inconsistent Formula",
            Finding::Error(e) => match e.as_str() {
                "#DIV/0!" => "Divide by Zero Error",
                "#N/A" => "Value Not Available",
                "#NAME?" => "Invalid Name Error",
                "#REF!" => "Invalid Cell Reference Error",
                "#VALUE!" => "Error in Value",
                "#NUM!" => "Number Error",
                "#NULL!" => "Null Error",
                "#SPILL!" => "Spill Error",
                "#CALC!" => "Calculation Error",
                _ => "Error in Formula",
            },
        }
    }

    /// One sentence on why the cell is flagged, for the hover tip.
    pub fn detail(&self) -> &'static str {
        match self {
            Finding::NumberAsText => {
                "The number in this cell is formatted as text or preceded by an apostrophe."
            }
            Finding::Inconsistent { .. } => {
                "The formula in this cell differs from the formulas in this area of the spreadsheet."
            }
            Finding::Error(e) => match e.as_str() {
                "#DIV/0!" => "The formula or function used is dividing by zero or empty cells.",
                "#N/A" => "A value is not available to the formula or function.",
                "#NAME?" => "The formula contains a name that is not recognized.",
                "#REF!" => "The formula refers to a cell that is not valid.",
                "#VALUE!" => "A value in the formula is of the wrong data type.",
                "#NUM!" => "A number in the formula is not valid.",
                "#NULL!" => "The formula refers to two ranges that do not intersect.",
                "#SPILL!" => "The formula's results cannot spill: something is in the way.",
                "#CALC!" => "The formula could not be calculated.",
                _ => "The formula evaluates to an error.",
            },
        }
    }

    /// Fixes in menu order.
    pub fn fixes(&self) -> Vec<Fix> {
        match self {
            Finding::NumberAsText => vec![Fix {
                id: "convertToNumber",
                label: "Convert to Number",
            }],
            Finding::Inconsistent { above, left } => {
                let mut fixes = Vec::new();
                if *above {
                    fixes.push(Fix {
                        id: "copyFormulaAbove",
                        label: "Copy Formula from Above",
                    });
                }
                if *left {
                    fixes.push(Fix {
                        id: "copyFormulaLeft",
                        label: "Copy Formula from Left",
                    });
                }
                fixes
            }
            Finding::Error(_) => Vec::new(),
        }
    }
}

/// The text a Number Stored as Text cell holds as a number, with the format Excel gives the typed text (a
/// percentage, a currency), or `None` when it is not one. Dates and times are not numbers here.
pub fn text_as_number(value: &DumpCellValue) -> Option<(f64, Option<String>)> {
    let DumpCellValue::String(s) = value else {
        return None;
    };
    let lead = s.trim_start().chars().next()?;
    if lead.is_alphabetic() || !s.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    let parsed = parse_cell_input(s, &FormatOptions::default());
    if parsed.formula.is_some() {
        return None;
    }
    match parsed.value {
        CellValue::Number(n) if !parsed.num_fmt.as_deref().is_some_and(is_date_format) => {
            Some((n, parsed.num_fmt))
        }
        _ => None,
    }
}

/// A formula with spacing and case taken out, to compare two that mean the same.
fn normalized(formula: &str) -> String {
    let mut out = String::with_capacity(formula.len());
    let mut in_string = false;
    for c in formula.chars() {
        if c == '"' {
            in_string = !in_string;
        }
        if in_string {
            out.push(c);
        } else if !c.is_whitespace() {
            out.push(c.to_ascii_uppercase());
        }
    }
    out
}

/// Whether `from` (a formula at `(r1, c1)`) is, in relative terms, the formula `to` at `(r2, c2)`: Excel's
/// comparison in R1C1 form.
fn same_pattern(from: &str, at: (u32, u32), to: &str, there: (u32, u32)) -> bool {
    let moved = translate_formula(
        from,
        there.0 as i32 - at.0 as i32,
        there.1 as i32 - at.1 as i32,
    );
    normalized(&moved) == normalized(to)
}

/// [`check`] for a cell of `sheet`, read through `get`. A PivotTable's cells are the report's own: a year among its
/// labels is text by design, and none of the fixes could be made there.
pub fn check_sheet<'a>(
    sheet: &ActiveWorksheet,
    get: &dyn Fn(u32, u32) -> Option<&'a DumpCell>,
    row: u32,
    col: u32,
) -> Option<Finding> {
    let found = check(&sheet.ignored_errors, get, row, col)?;
    let in_report = sheet
        .pivot_tables
        .iter()
        .any(|p| p.contains(row, col) || p.contains_page_area(row, col));
    (!in_report).then_some(found)
}

/// Why a cell is flagged, or `None`. `get` reads the sheet's cells; `ignored` is the sheet's `<ignoredErrors>`.
pub fn check<'a>(
    ignored: &[IgnoredError],
    get: &dyn Fn(u32, u32) -> Option<&'a DumpCell>,
    row: u32,
    col: u32,
) -> Option<Finding> {
    let cell = get(row, col)?;
    let finding = match &cell.formula {
        None => text_as_number(&cell.value).map(|_| Finding::NumberAsText),
        Some(formula) => match &cell.value {
            DumpCellValue::Error(e) => Some(Finding::Error(e.to_string())),
            _ => inconsistent(get, formula, row, col),
        },
    }?;
    (!is_ignored(ignored, finding.rule(), row, col)).then_some(finding)
}

fn inconsistent<'a>(
    get: &dyn Fn(u32, u32) -> Option<&'a DumpCell>,
    formula: &str,
    row: u32,
    col: u32,
) -> Option<Finding> {
    let formula_at = |r: i64, c: i64| -> Option<&'a str> {
        let (r, c) = (u32::try_from(r).ok()?, u32::try_from(c).ok()?);
        get(r, c)?.formula.as_deref()
    };
    let (r, c) = (i64::from(row), i64::from(col));
    // One axis: the formulas on both sides agree with each other (R1C1) and this one does not agree with them.
    let odd_one = |before: (i64, i64), after: (i64, i64)| -> bool {
        let (Some(b), Some(a)) = (formula_at(before.0, before.1), formula_at(after.0, after.1))
        else {
            return false;
        };
        let at = |p: (i64, i64)| (p.0 as u32, p.1 as u32);
        same_pattern(b, at(before), a, at(after))
            && !same_pattern(b, at(before), formula, (row, col))
    };
    let above = odd_one((r - 1, c), (r + 1, c));
    let left = odd_one((r, c - 1), (r, c + 1));
    (above || left).then_some(Finding::Inconsistent { above, left })
}

/// The formula text the cell should take from its neighbour on the `above` (else left) side, moved to the cell.
pub fn formula_from_neighbour<'a>(
    get: &dyn Fn(u32, u32) -> Option<&'a DumpCell>,
    row: u32,
    col: u32,
    above: bool,
) -> Option<String> {
    let (nr, nc) = if above {
        (row.checked_sub(1)?, col)
    } else {
        (row, col.checked_sub(1)?)
    };
    let formula = get(nr, nc)?.formula.as_deref()?;
    Some(translate_formula(
        formula,
        row as i32 - nr as i32,
        col as i32 - nc as i32,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(row: u32, col: u32, s: &str) -> DumpCell {
        DumpCell::plain(row, col, DumpCellValue::String(s.into()))
    }

    fn formula(row: u32, col: u32, f: &str) -> DumpCell {
        let mut c = DumpCell::plain(row, col, DumpCellValue::Number(0.0));
        c.formula = Some(f.to_owned());
        c
    }

    fn found(cells: &[DumpCell], ignored: &[IgnoredError], row: u32, col: u32) -> Option<Finding> {
        let get = |r: u32, c: u32| cells.iter().find(|x| x.row == r && x.col == c);
        check(ignored, &get, row, col)
    }

    #[test]
    fn catches_text_numbers_missed_and_words_or_dates_flagged() {
        // Catches: number-as-text flagging words and dates, or missing `'123`, "12.5", " 7 " and "10%".
        let cells = [
            text(0, 0, "123"),
            text(1, 0, "12.5"),
            text(2, 0, " 7 "),
            text(3, 0, "10%"),
            text(4, 0, "abc"),
            text(5, 0, "2026-03-12"),
            text(6, 0, "1/2/2026"),
            text(7, 0, "=1+1"),
            text(8, 0, "A1"),
            text(9, 0, ""),
        ];
        let flagged: Vec<bool> = (0..10)
            .map(|r| found(&cells, &[], r, 0) == Some(Finding::NumberAsText))
            .collect();
        assert_eq!(
            flagged,
            [true, true, true, true, false, false, false, false, false, false]
        );
    }

    #[test]
    fn catches_a_formula_flagged_without_agreeing_neighbours_on_both_sides() {
        // Catches: Inconsistent Formula flagged on a formula whose neighbours disagree with each other, or that
        // has one neighbour only (Excel needs adjacent formulas on both sides that agree in R1C1 form).
        let col = |r: u32, f: &str| formula(r, 1, f);
        let agree = [col(0, "A1*2"), col(1, "A2+1"), col(2, "A3*2")];
        assert_eq!(
            found(&agree, &[], 1, 1),
            Some(Finding::Inconsistent {
                above: true,
                left: false
            })
        );
        let disagree = [col(0, "A1*2"), col(1, "A2+1"), col(2, "A3*3")];
        assert_eq!(found(&disagree, &[], 1, 1), None);
        let one_sided = [col(0, "A1*2"), col(1, "A2+1")];
        assert_eq!(found(&one_sided, &[], 1, 1), None);
        let fine = [col(0, "A1*2"), col(1, "A2*2"), col(2, "A3*2")];
        assert_eq!(found(&fine, &[], 1, 1), None);
    }

    #[test]
    fn catches_an_ignored_rule_hiding_the_wrong_cells_or_other_rules() {
        // Catches: Ignore Error hiding a different rule on the cell, or a neighbouring cell.
        let cells = [text(0, 0, "5"), text(1, 0, "6")];
        let mut ignored = Vec::new();
        ignore_cells(&mut ignored, Rule::NumberStoredAsText, &[(0, 0)]);
        assert_eq!(found(&cells, &ignored, 0, 0), None);
        assert_eq!(found(&cells, &ignored, 1, 0), Some(Finding::NumberAsText));
        let mut other = Vec::new();
        ignore_cells(&mut other, Rule::EvalError, &[(0, 0)]);
        assert_eq!(found(&cells, &other, 0, 0), Some(Finding::NumberAsText));
    }
}
