// SPDX-License-Identifier: MIT
//! Formulas > Evaluate Formula: a formula worked out one part at a time (#1466).
//!
//! The formula is kept as a tree. Each step takes the first part whose own parts are done (the underlined one in the
//! dialog), has the calculation engine work it out where the formula stands, and puts the answer in its place. Ranges
//! stay as they are written until the function that reads them is worked out, as in Excel, and so does a reference to an
//! empty cell, which is neither 0 nor "" until it is used.

use std::collections::HashSet;

use crate::model::{CellAddress, DefinedName, DumpCellValue};
use crate::names::{find_name, sheet_index, target_of_formula};

use super::ast::{
    ArrayConstant, BinaryOp, FormulaAst, RefKind, SheetPrefix, StructuredSpecial, UnaryOp,
};
use super::calc::{CalcCellSeed, CalcEngine, CellPos};
use super::parser::parse_formula;
use super::refs::format_ref_spec;

/// Functions that read whole ranges and give one value.
const TAKES_RANGES: &[&str] = &[
    "AGGREGATE",
    "AND",
    "AREAS",
    "AVEDEV",
    "AVERAGE",
    "AVERAGEA",
    "AVERAGEIF",
    "AVERAGEIFS",
    "COLUMN",
    "COLUMNS",
    "CONCAT",
    "CORREL",
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "COUNTIF",
    "COUNTIFS",
    "COVARIANCE.P",
    "COVARIANCE.S",
    "DAVERAGE",
    "DCOUNT",
    "DCOUNTA",
    "DEVSQ",
    "DGET",
    "DMAX",
    "DMIN",
    "DSUM",
    "FORECAST",
    "FORECAST.LINEAR",
    "FVSCHEDULE",
    "GEOMEAN",
    "HARMEAN",
    "HLOOKUP",
    "INDEX",
    "INTERCEPT",
    "IRR",
    "ISREF",
    "KURT",
    "LARGE",
    "LOOKUP",
    "MATCH",
    "MAX",
    "MAXA",
    "MAXIFS",
    "MDETERM",
    "MEDIAN",
    "MIN",
    "MINA",
    "MINIFS",
    "MIRR",
    "MODE",
    "MODE.SNGL",
    "NETWORKDAYS",
    "NETWORKDAYS.INTL",
    "NPV",
    "OFFSET",
    "OR",
    "PEARSON",
    "PERCENTILE",
    "PERCENTILE.EXC",
    "PERCENTILE.INC",
    "PERCENTRANK",
    "PRODUCT",
    "QUARTILE",
    "QUARTILE.EXC",
    "QUARTILE.INC",
    "RANK",
    "RANK.AVG",
    "RANK.EQ",
    "ROW",
    "ROWS",
    "RSQ",
    "SERIESSUM",
    "SKEW",
    "SLOPE",
    "SMALL",
    "STDEV",
    "STDEV.P",
    "STDEV.S",
    "STDEVA",
    "STDEVP",
    "STEYX",
    "SUBTOTAL",
    "SUM",
    "SUMIF",
    "SUMIFS",
    "SUMPRODUCT",
    "SUMSQ",
    "SUMX2MY2",
    "SUMX2PY2",
    "SUMXMY2",
    "TEXTJOIN",
    "TRIMMEAN",
    "VAR",
    "VAR.P",
    "VAR.S",
    "VARA",
    "VARP",
    "VLOOKUP",
    "WORKDAY",
    "WORKDAY.INTL",
    "XIRR",
    "XLOOKUP",
    "XMATCH",
    "XNPV",
    "XOR",
];

/// Functions whose arguments are single values, so a cell among them is worked out first. For any other function a
/// reference is left for the function, which may need the cell itself (`ROW(A1)`, `SUM(A1)`).
const TAKES_VALUES: &[&str] = &[
    "ABS",
    "CEILING",
    "CHAR",
    "CHOOSE",
    "CODE",
    "DATE",
    "DATEDIF",
    "DATEVALUE",
    "DAY",
    "DAYS",
    "EDATE",
    "EOMONTH",
    "EVEN",
    "EXACT",
    "EXP",
    "FACT",
    "FIND",
    "FIXED",
    "FLOOR",
    "FV",
    "HOUR",
    "IF",
    "IFERROR",
    "IFNA",
    "IFS",
    "INT",
    "IPMT",
    "LEFT",
    "LEN",
    "LN",
    "LOG",
    "LOG10",
    "LOWER",
    "MID",
    "MINUTE",
    "MOD",
    "MONTH",
    "MROUND",
    "NOT",
    "NPER",
    "ODD",
    "PMT",
    "POWER",
    "PPMT",
    "PROPER",
    "PV",
    "RATE",
    "REPLACE",
    "REPT",
    "RIGHT",
    "ROUND",
    "ROUNDDOWN",
    "ROUNDUP",
    "SEARCH",
    "SECOND",
    "SIGN",
    "SLN",
    "SQRT",
    "SUBSTITUTE",
    "SWITCH",
    "TEXT",
    "TIME",
    "TRIM",
    "TRUNC",
    "UPPER",
    "VALUE",
    "WEEKDAY",
    "WEEKNUM",
    "YEAR",
    "YEARFRAC",
];

/// Functions that give an array however they are called.
const GIVES_ARRAY: &[&str] = &[
    "CHOOSECOLS",
    "CHOOSEROWS",
    "DROP",
    "EXPAND",
    "FILTER",
    "FREQUENCY",
    "HSTACK",
    "LINEST",
    "LOGEST",
    "MINVERSE",
    "MMULT",
    "MUNIT",
    "RANDARRAY",
    "SEQUENCE",
    "SORT",
    "SORTBY",
    "TAKE",
    "TEXTSPLIT",
    "TOCOL",
    "TOROW",
    "TRANSPOSE",
    "TREND",
    "UNIQUE",
    "VSTACK",
    "WRAPCOLS",
    "WRAPROWS",
];

/// Functions that give names to values inside themselves: their parts mean nothing on their own.
const OWN_NAMES: &[&str] = &[
    "BYCOL",
    "BYROW",
    "LAMBDA",
    "LET",
    "MAKEARRAY",
    "MAP",
    "REDUCE",
    "SCAN",
];

/// The formula as the dialog shows it: `part` is worked out next and is underlined; empty once `done`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub before: String,
    pub part: String,
    pub after: String,
    pub done: bool,
}

pub struct Evaluation {
    engine: CalcEngine,
    sheets: Vec<String>,
    names: Vec<DefinedName>,
    sheet: u32,
    at: CellAddress,
    whole: FormulaAst,
    now: FormulaAst,
    /// References to empty cells that were looked at; they stay as written.
    empty: HashSet<String>,
}

impl Evaluation {
    /// `engine` must hold the workbook with its graph built (`editor::link_graph`). `None` when the formula can't be read.
    pub fn new(
        mut engine: CalcEngine,
        sheets: Vec<String>,
        names: Vec<DefinedName>,
        sheet: u32,
        at: CellAddress,
        formula: &str,
    ) -> Option<Self> {
        let whole = parse_formula(formula.strip_prefix('=').unwrap_or(formula)).ok()?;
        // Values the file left out and formulas that build their references are settled once, before the graph changes.
        engine.recalculate_from(&[]);
        Some(Self {
            engine,
            sheets,
            names,
            sheet,
            at,
            now: whole.clone(),
            whole,
            empty: HashSet::new(),
        })
    }

    pub fn restart(&mut self) {
        self.now = self.whole.clone();
        self.empty.clear();
    }

    pub fn shown(&self) -> Shown {
        let next = self.next_part();
        let mut p = Printer {
            out: String::new(),
            mark: next.clone(),
            span: None,
        };
        p.node(&self.now, &mut Vec::new());
        let (from, to) = p.span.unwrap_or((p.out.len(), p.out.len()));
        Shown {
            before: p.out[..from].to_owned(),
            part: p.out[from..to].to_owned(),
            after: p.out[to..].to_owned(),
            done: next.is_none(),
        }
    }

    /// Work out the underlined part.
    pub fn step(&mut self) {
        let Some(path) = self.next_part() else {
            return;
        };
        let part = node_at(&self.now, &path);
        let text = text_of(part);
        if self.is_empty_cell(part) {
            self.empty.insert(text);
            // `=A1` alone is 0, as in the cell.
            if path.is_empty() {
                self.now = FormulaAst::Number { value: 0.0 };
            }
            return;
        }
        let answer = literal(self.value_of(&text));
        *node_at_mut(&mut self.now, &path) = answer;
    }

    fn value_of(&mut self, text: &str) -> DumpCellValue {
        let (sheet, row, col) = (self.sheet, self.at.row, self.at.col);
        self.engine.sync_input(
            sheet,
            CalcCellSeed {
                row,
                col,
                value: DumpCellValue::Null,
                formula: Some(text.to_owned()),
                spill_anchor: None,
                legacy: false,
                array_range: None,
            },
        );
        self.engine.recalculate_from(&[CellPos { sheet, row, col }]);
        self.engine.value_at(sheet, row, col)
    }

    fn is_empty_cell(&self, node: &FormulaAst) -> bool {
        let FormulaAst::Ref {
            prefix,
            reference: Some(spec),
            spill: false,
        } = node
        else {
            return false;
        };
        let sheet = match prefix {
            None => Some(self.sheet),
            Some(p) if p.book.is_none() && p.sheet2.is_none() => {
                sheet_index(&self.sheets, &p.sheet)
            }
            Some(_) => None,
        };
        spec.kind == RefKind::Cell
            && sheet.is_some_and(|s| {
                matches!(
                    self.engine
                        .value_at(s, spec.start.row as u32, spec.start.col as u32),
                    DumpCellValue::Null
                )
            })
    }

    /// A name for one cell or one value, not for a range or a formula that gives one.
    fn single_name(&self, prefix: Option<&SheetPrefix>, name: &str) -> bool {
        let scope = match prefix {
            Some(p) => sheet_index(&self.sheets, &p.sheet),
            None => Some(self.sheet),
        };
        let Some(found) = find_name(&self.names, name, scope) else {
            // TRUE and FALSE aside, an unknown name is #NAME?, one value.
            return true;
        };
        match target_of_formula(&self.sheets, &found.formula) {
            Some(t) => t.range.start == t.range.end,
            None => matches!(
                parse_formula(&found.formula),
                Ok(FormulaAst::Number { .. }
                    | FormulaAst::String { .. }
                    | FormulaAst::Boolean { .. })
            ),
        }
    }

    fn next_part(&self) -> Option<Vec<usize>> {
        let mut path = Vec::new();
        if let Some(found) = self.first(&self.now, &mut path) {
            return Some(found);
        }
        // A formula that gives a whole array is worked out in one go.
        (!is_literal(&self.now)).then(Vec::new)
    }

    /// Path of the first part of `node` that can be worked out now; `None` when there is nothing left to do in it, or
    /// it has to wait for the function around it.
    fn first(&self, node: &FormulaAst, path: &mut Vec<usize>) -> Option<Vec<usize>> {
        if is_literal(node) || self.gives_array(node) {
            return None;
        }
        let child = |i: usize, path: &mut Vec<usize>| {
            path.push(i);
            let found = self.first(child_of(node, i), path);
            path.pop();
            found
        };
        let inner = match node {
            FormulaAst::Missing => return None,
            FormulaAst::Ref { .. } if self.empty.contains(&text_of(node)) => return None,
            FormulaAst::Unary { .. } | FormulaAst::Percent { .. } => child(0, path),
            FormulaAst::Binary { .. } => child(0, path).or_else(|| child(1, path)),
            FormulaAst::Call { name, args, .. } => {
                let name = name.to_ascii_uppercase();
                let waits = |i: usize| {
                    matches!(
                        args[i],
                        FormulaAst::Ref { .. }
                            | FormulaAst::Name { .. }
                            | FormulaAst::Structured { .. }
                    ) && !TAKES_VALUES.contains(&name.as_str())
                };
                let mut order: Vec<usize> = match name.as_str() {
                    n if OWN_NAMES.contains(&n) => Vec::new(),
                    // Only the branch that is taken is worked out.
                    "IF" => {
                        let branch = args.first().and_then(truth).map(|yes| 2 - usize::from(yes));
                        std::iter::once(0).chain(branch).collect()
                    }
                    "IFERROR" | "IFNA" | "IFS" | "SWITCH" | "CHOOSE" => vec![0],
                    _ => (0..args.len()).collect(),
                };
                order.retain(|&i| i < args.len() && !waits(i));
                order.into_iter().find_map(|i| child(i, path))
            }
            _ => None,
        };
        inner.or_else(|| Some(path.clone()))
    }

    fn gives_array(&self, node: &FormulaAst) -> bool {
        match node {
            FormulaAst::Ref {
                reference, spill, ..
            } => *spill || reference.is_none_or(|r| r.kind != RefKind::Cell),
            FormulaAst::Name { prefix, name } => !self.single_name(prefix.as_ref(), name),
            FormulaAst::Structured { reference, .. } => {
                reference.specials != [StructuredSpecial::ThisRow]
                    || reference.column.is_none()
                    || reference.column2.is_some()
            }
            FormulaAst::Array { .. } => true,
            FormulaAst::Unary { operand, .. } | FormulaAst::Percent { operand } => {
                self.gives_array(operand)
            }
            FormulaAst::Binary { op, left, right } => {
                matches!(op, BinaryOp::Range | BinaryOp::Intersect | BinaryOp::Union)
                    || self.gives_array(left)
                    || self.gives_array(right)
            }
            FormulaAst::Call { name, args, .. } => {
                let name = name.to_ascii_uppercase();
                GIVES_ARRAY.contains(&name.as_str())
                    || (!TAKES_RANGES.contains(&name.as_str())
                        && !OWN_NAMES.contains(&name.as_str())
                        && args.iter().any(|a| self.gives_array(a)))
            }
            _ => false,
        }
    }
}

fn truth(node: &FormulaAst) -> Option<bool> {
    match node {
        FormulaAst::Boolean { value } => Some(*value),
        FormulaAst::Number { value } => Some(*value != 0.0),
        _ => None,
    }
}

fn is_literal(node: &FormulaAst) -> bool {
    match node {
        FormulaAst::Number { .. }
        | FormulaAst::String { .. }
        | FormulaAst::Boolean { .. }
        | FormulaAst::Error { .. } => true,
        FormulaAst::Unary {
            op: UnaryOp::Minus,
            operand,
        } => matches!(**operand, FormulaAst::Number { .. }),
        _ => false,
    }
}

fn literal(value: DumpCellValue) -> FormulaAst {
    match value {
        DumpCellValue::Null => FormulaAst::Number { value: 0.0 },
        DumpCellValue::Number(value) => FormulaAst::Number { value },
        DumpCellValue::NumberRaw(raw) => FormulaAst::Number {
            value: raw.parse().unwrap_or(0.0),
        },
        DumpCellValue::Bool(value) => FormulaAst::Boolean { value },
        DumpCellValue::String(s) => FormulaAst::String {
            value: s.to_string(),
        },
        DumpCellValue::Error(code) => FormulaAst::Error {
            code: code.to_string(),
        },
    }
}

fn child_of(node: &FormulaAst, i: usize) -> &FormulaAst {
    match node {
        FormulaAst::Unary { operand, .. } | FormulaAst::Percent { operand } => operand,
        FormulaAst::Binary { left, right, .. } => {
            if i == 0 {
                left
            } else {
                right
            }
        }
        FormulaAst::Call { args, .. } => &args[i],
        _ => node,
    }
}

fn node_at<'a>(node: &'a FormulaAst, path: &[usize]) -> &'a FormulaAst {
    path.iter().fold(node, |n, &i| child_of(n, i))
}

fn node_at_mut<'a>(node: &'a mut FormulaAst, path: &[usize]) -> &'a mut FormulaAst {
    path.iter().fold(node, |n, &i| match n {
        FormulaAst::Unary { operand, .. } | FormulaAst::Percent { operand } => operand,
        FormulaAst::Binary { left, right, .. } => {
            if i == 0 {
                left
            } else {
                right
            }
        }
        FormulaAst::Call { args, .. } => &mut args[i],
        other => other,
    })
}

fn text_of(node: &FormulaAst) -> String {
    let mut p = Printer {
        out: String::new(),
        mark: None,
        span: None,
    };
    p.node(node, &mut Vec::new());
    p.out
}

/// How tightly an operator holds its sides; a looser one inside a tighter one needs parentheses.
fn level(node: &FormulaAst) -> u8 {
    match node {
        FormulaAst::Binary { op, .. } => match op {
            BinaryOp::Eq
            | BinaryOp::Ne
            | BinaryOp::Lt
            | BinaryOp::Gt
            | BinaryOp::Le
            | BinaryOp::Ge => 1,
            BinaryOp::Concat => 2,
            BinaryOp::Add | BinaryOp::Sub => 3,
            BinaryOp::Mul | BinaryOp::Div => 4,
            BinaryOp::Pow => 5,
            // Printed with parentheses of its own.
            BinaryOp::Union => 9,
            BinaryOp::Range | BinaryOp::Intersect => 8,
        },
        _ => 9,
    }
}

struct Printer {
    out: String,
    /// The node to report the place of.
    mark: Option<Vec<usize>>,
    span: Option<(usize, usize)>,
}

impl Printer {
    fn node(&mut self, node: &FormulaAst, path: &mut Vec<usize>) {
        let from = self.out.len();
        match node {
            FormulaAst::Number { value } => {
                self.out.push_str(&super::calc::number_to_text(*value));
            }
            FormulaAst::String { value } => self.string(value),
            FormulaAst::Boolean { value } => {
                self.out.push_str(if *value { "TRUE" } else { "FALSE" });
            }
            FormulaAst::Error { code } => self.out.push_str(code),
            FormulaAst::Ref {
                prefix,
                reference,
                spill,
            } => {
                self.prefix(prefix.as_ref());
                match reference {
                    Some(spec) => self.out.push_str(&format_ref_spec(spec)),
                    None => self.out.push_str("#REF!"),
                }
                if *spill {
                    self.out.push('#');
                }
            }
            FormulaAst::Name { prefix, name } => {
                self.prefix(prefix.as_ref());
                self.out.push_str(name);
            }
            FormulaAst::Structured { text, .. } => self.out.push_str(text),
            FormulaAst::Array { rows } => {
                self.out.push('{');
                for (r, row) in rows.iter().enumerate() {
                    if r > 0 {
                        self.out.push(';');
                    }
                    for (c, v) in row.iter().enumerate() {
                        if c > 0 {
                            self.out.push(',');
                        }
                        match v {
                            ArrayConstant::Number(n) => {
                                self.out.push_str(&super::calc::number_to_text(*n));
                            }
                            ArrayConstant::String(s) => self.string(s),
                            ArrayConstant::Bool(b) => {
                                self.out.push_str(if *b { "TRUE" } else { "FALSE" });
                            }
                            ArrayConstant::Error(code) => self.out.push_str(code),
                        }
                    }
                }
                self.out.push('}');
            }
            FormulaAst::Unary { op, operand } => {
                self.out.push_str(op.as_str());
                self.child(operand, 0, level(operand) < 8, path);
            }
            FormulaAst::Percent { operand } => {
                self.child(operand, 0, level(operand) < 8, path);
                self.out.push('%');
            }
            FormulaAst::Binary { op, left, right } => {
                let own = level(node);
                let union = *op == BinaryOp::Union;
                if union {
                    self.out.push('(');
                }
                self.child(left, 0, !union && level(left) < own, path);
                self.out.push_str(op.as_str());
                self.child(
                    right,
                    1,
                    !union && level(right) <= own && level(right) < 8,
                    path,
                );
                if union {
                    self.out.push(')');
                }
            }
            FormulaAst::Call { raw_name, args, .. } => {
                self.out.push_str(raw_name);
                self.args(args, path);
            }
            FormulaAst::Invoke { callee, args } => {
                self.node(callee, &mut Vec::new());
                self.args(args, path);
            }
            FormulaAst::Missing => {}
        }
        if self.mark.as_deref() == Some(path.as_slice()) && self.span.is_none() {
            self.span = Some((from, self.out.len()));
        }
    }

    fn child(&mut self, node: &FormulaAst, i: usize, wrap: bool, path: &mut Vec<usize>) {
        if wrap {
            self.out.push('(');
        }
        path.push(i);
        self.node(node, path);
        path.pop();
        if wrap {
            self.out.push(')');
        }
    }

    fn args(&mut self, args: &[FormulaAst], path: &mut Vec<usize>) {
        self.out.push('(');
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                self.out.push(',');
            }
            self.child(arg, i, false, path);
        }
        self.out.push(')');
    }

    fn string(&mut self, text: &str) {
        self.out.push('"');
        self.out.push_str(&text.replace('"', "\"\""));
        self.out.push('"');
    }

    fn prefix(&mut self, prefix: Option<&SheetPrefix>) {
        if let Some(p) = prefix {
            self.out.push_str(&p.text);
        }
    }
}
