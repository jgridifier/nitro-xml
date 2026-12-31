// SPDX-License-Identifier: MIT
//! Calculated fields of a PivotTable: a formula over the report's fields (`Profit/Sales`), worked out in every cell from
//! the sums of the fields there, totals included, as Excel does. So a margin on a total line is the total profit over the
//! total sales, never a sum of margins.
//!
//! A field is named as it is in the data; a name with spaces or signs in it stands in single quotes (`'Unit Price'*Units`).
//! Cells, ranges and defined names are not part of such a formula, as in Excel.

use std::collections::HashMap;

use crate::formula::fns::{evaluate_named, ErrorCode, GridHost, Scalar, Value};
use crate::formula::{parse_formula, FormulaAst};

/// A calculated field: its name and its formula, without `=`.
#[derive(Debug, Clone, PartialEq)]
pub struct CalcField {
    pub name: String,
    pub formula: String,
}

/// How deep calculated fields may name one another.
const MAX_DEPTH: usize = 16;

/// A formula with the fields it names, ready to be worked out.
#[derive(Debug, Clone)]
pub struct Compiled {
    ast: FormulaAst,
    /// The fields it names, as indexes into the names it was compiled with.
    pub uses: Vec<usize>,
}

/// What a formula names field `i` as while it is worked out.
fn local(i: usize) -> String {
    format!("_NXF.{i}")
}

fn plain(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '.')
}

/// `name` as a formula writes it.
pub fn quoted(name: &str) -> String {
    if plain(name) {
        name.to_owned()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// The parts of a formula: text as it is, and the fields it names.
enum Part {
    Text(String),
    Field(usize),
    /// A quoted name that is no field.
    Unknown(String),
}

/// The length in bytes of `name` at the start of `text`, whatever its case, when no more of a name follows.
fn starts_with(text: &str, name: &str) -> Option<usize> {
    let mut rest = text.chars();
    let mut len = 0;
    for want in name.chars() {
        let c = rest.next()?;
        if !c.to_lowercase().eq(want.to_lowercase()) {
            return None;
        }
        len += c.len_utf8();
    }
    let ends_in_word = name
        .chars()
        .last()
        .is_some_and(|c| c.is_alphanumeric() || c == '_');
    let more = text[len..].chars().next();
    if ends_in_word && more.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
        return None;
    }
    Some(len)
}

fn split(formula: &str, names: &[String]) -> Vec<Part> {
    // The longest name first: `Sales Tax` is not the field `Sales`.
    let mut by_length: Vec<usize> = (0..names.len()).filter(|i| !names[*i].is_empty()).collect();
    by_length.sort_by_key(|i| std::cmp::Reverse(names[*i].len()));
    let mut out = Vec::new();
    let mut text = String::new();
    let mut at = 0;
    let mut in_word = false;
    while let Some(c) = formula[at..].chars().next() {
        let rest = &formula[at..];
        if c == '"' {
            // A text: up to its closing quote, a doubled one being part of it.
            let mut end = at + 1;
            while let Some(i) = formula[end..].find('"') {
                end += i + 1;
                if !formula[end..].starts_with('"') {
                    break;
                }
                end += 1;
            }
            let end = if end == at + 1 { formula.len() } else { end };
            text.push_str(&formula[at..end]);
            at = end;
            in_word = false;
            continue;
        }
        if c == '\'' {
            let mut name = String::new();
            let mut i = at + 1;
            let mut closed = false;
            while let Some(c) = formula[i..].chars().next() {
                i += c.len_utf8();
                if c == '\'' {
                    if formula[i..].starts_with('\'') {
                        i += 1;
                    } else {
                        closed = true;
                        break;
                    }
                }
                name.push(c);
            }
            if closed {
                let hit = names
                    .iter()
                    .position(|n| n.to_lowercase() == name.to_lowercase());
                out.push(Part::Text(std::mem::take(&mut text)));
                out.push(hit.map_or(Part::Unknown(name), Part::Field));
                at = i;
                in_word = false;
                continue;
            }
        }
        if !in_word {
            let hit = by_length.iter().find_map(|i| {
                let len = starts_with(rest, &names[*i])?;
                // `Max(` is the function, whatever the fields are called.
                let called = formula[at + len..].trim_start().starts_with('(') && plain(&names[*i]);
                (!called).then_some((*i, len))
            });
            if let Some((i, len)) = hit {
                out.push(Part::Text(std::mem::take(&mut text)));
                out.push(Part::Field(i));
                at += len;
                continue;
            }
        }
        in_word = c.is_alphanumeric() || c == '_' || c == '.';
        text.push(c);
        at += c.len_utf8();
    }
    out.push(Part::Text(text));
    out
}

/// Whether `ast` holds something a calculated field can't: a cell, a table, a name that is no field.
fn stray(ast: &FormulaAst) -> Option<String> {
    let any = |all: &[FormulaAst]| all.iter().find_map(stray);
    match ast {
        FormulaAst::Ref { .. } | FormulaAst::Structured { .. } => Some(
            "A calculated field can't use cells or ranges. Name the PivotTable's fields.".into(),
        ),
        FormulaAst::Name { prefix: None, name } if name.starts_with("_NXF.") => None,
        FormulaAst::Name { name, .. } => Some(format!(
            "There is no field called {name}. Names with spaces go in single quotes."
        )),
        FormulaAst::Unary { operand, .. } | FormulaAst::Percent { operand } => stray(operand),
        FormulaAst::Binary { left, right, .. } => stray(left).or_else(|| stray(right)),
        FormulaAst::Call { name, args, .. } => {
            if crate::formula::fns::get_function(name).is_none() {
                return Some(format!("There is no function called {name}."));
            }
            any(args)
        }
        FormulaAst::Invoke { callee, args } => stray(callee).or_else(|| any(args)),
        _ => None,
    }
}

/// Read a formula over the fields `names`. The error is a sentence for a person.
pub fn compile(formula: &str, names: &[String]) -> Result<Compiled, String> {
    let formula = formula.trim().trim_start_matches('=');
    if formula.trim().is_empty() {
        return Err("Type a formula, for example Profit/Sales.".to_owned());
    }
    let mut uses = Vec::new();
    let mut text = String::new();
    for part in split(formula, names) {
        match part {
            Part::Text(t) => text.push_str(&t),
            Part::Field(i) => {
                if !uses.contains(&i) {
                    uses.push(i);
                }
                text.push_str(&local(i));
            }
            Part::Unknown(name) => return Err(format!("There is no field called {name}.")),
        }
    }
    let ast = parse_formula(&text).map_err(|_| {
        "There's a problem with this formula. Check its signs and brackets.".to_owned()
    })?;
    match stray(&ast) {
        Some(why) => Err(why),
        None => Ok(Compiled { ast, uses }),
    }
}

/// `formula` with its fields named as `names` has them, quoted where they need it.
pub fn tidy(formula: &str, names: &[String]) -> String {
    renamed(formula, names, names)
}

/// `formula` over `was`, written for the same fields called `now`.
pub fn renamed(formula: &str, was: &[String], now: &[String]) -> String {
    split(formula.trim().trim_start_matches('='), was)
        .into_iter()
        .map(|part| match part {
            Part::Text(t) => t,
            Part::Field(i) => quoted(&now[i]),
            Part::Unknown(name) => quoted(&name),
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The calculated fields of a cache, compiled, by field index; a formula that can't be read is `#NAME?` in every cell.
pub struct Calculator {
    host: GridHost,
    fields: HashMap<usize, Option<Compiled>>,
}

impl Calculator {
    /// `calcs` are the calculated fields, the first of them at index `first` of `names`.
    pub fn new(names: &[String], first: usize, calcs: &[CalcField]) -> Self {
        Self {
            host: GridHost::new(&[]),
            fields: calcs
                .iter()
                .enumerate()
                .map(|(i, c)| (first + i, compile(&c.formula, names).ok()))
                .collect(),
        }
    }

    /// The columns of the data that the calculated field `f` adds up, those of the fields it names included.
    pub fn columns(&self, f: usize) -> Vec<usize> {
        let mut out = Vec::new();
        self.collect(f, 0, &mut out);
        out
    }

    fn collect(&self, f: usize, depth: usize, out: &mut Vec<usize>) {
        let Some(calc) = self.fields.get(&f) else {
            if !out.contains(&f) {
                out.push(f);
            }
            return;
        };
        if depth < MAX_DEPTH {
            for used in calc.iter().flat_map(|c| &c.uses) {
                self.collect(*used, depth + 1, out);
            }
        }
    }

    /// Whether the calculated field `f` comes back to itself.
    pub fn circular(&self, f: usize) -> bool {
        fn walk(all: &Calculator, at: usize, goal: usize, depth: usize) -> bool {
            depth < MAX_DEPTH * 4
                && all.fields.get(&at).into_iter().flatten().any(|c| {
                    c.uses
                        .iter()
                        .any(|u| *u == goal || walk(all, *u, goal, depth + 1))
                })
        }
        walk(self, f, f, 0)
    }

    /// The number of the calculated field `f`, where `sum` gives the sum of a column of the data.
    pub fn value(
        &self,
        f: usize,
        sum: &dyn Fn(usize) -> Result<f64, &'static str>,
    ) -> Result<f64, &'static str> {
        self.at_depth(f, sum, 0)
    }

    fn at_depth(
        &self,
        f: usize,
        sum: &dyn Fn(usize) -> Result<f64, &'static str>,
        depth: usize,
    ) -> Result<f64, &'static str> {
        let Some(calc) = self.fields.get(&f) else {
            return sum(f);
        };
        let calc = calc.as_ref().ok_or("#NAME?")?;
        if depth >= MAX_DEPTH {
            return Err("#REF!");
        }
        let mut scope = HashMap::with_capacity(calc.uses.len());
        for used in &calc.uses {
            // An error in a field is one the formula may catch (IFERROR).
            let value = match self.at_depth(*used, sum, depth + 1) {
                Ok(n) => Value::number(n),
                Err(e) => Value::error(ErrorCode::parse(e).unwrap_or(ErrorCode::Value)),
            };
            scope.insert(local(*used), value);
        }
        match evaluate_named(&calc.ast, &self.host, &scope) {
            Scalar::Number(n) if n.is_finite() => Ok(n),
            Scalar::Number(_) => Err("#NUM!"),
            Scalar::Bool(b) => Ok(f64::from(u8::from(b))),
            Scalar::Blank => Ok(0.0),
            Scalar::Text(_) => Err("#VALUE!"),
            Scalar::Error(e) => Err(e.as_excel()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Vec<String> {
        [
            "Sales",
            "Sales Tax",
            "Units",
            "Q1/Q2",
            "Max",
            "Margin",
            "Double",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    fn work(formula: &str) -> Result<f64, &'static str> {
        let calcs = [
            CalcField {
                name: "Margin".into(),
                formula: "Sales/Units".into(),
            },
            CalcField {
                name: "Double".into(),
                formula: formula.into(),
            },
        ];
        let all = Calculator::new(&names(), 5, &calcs);
        all.value(6, &|f| {
            if f == 3 {
                Err("#N/A")
            } else {
                Ok([100.0, 8.0, 4.0, 0.0, 7.0][f])
            }
        })
    }

    #[test]
    fn catches_a_field_name_read_as_another_or_as_a_function() {
        assert_eq!(work("Sales Tax/units"), Ok(2.0));
        assert_eq!(work("'Sales Tax' + Sales"), Ok(108.0));
        assert_eq!(work("=MAX(Sales, Max)*2"), Ok(200.0));
        assert_eq!(work("Margin*2"), Ok(50.0));
        assert_eq!(work("Sales*10%"), Ok(10.0));
        assert_eq!(work("IF(Sales>50,1,\"Sales\")"), Ok(1.0));
        assert_eq!(work("Sales/0"), Err("#DIV/0!"));
        assert_eq!(work("IFERROR('Q1/Q2',3)"), Ok(3.0));
        assert_eq!(work("'Q1/Q2'+1"), Err("#N/A"));
        assert_eq!(tidy("= sales tax * UNITS", &names()), "'Sales Tax' * Units");
    }

    #[test]
    fn catches_a_formula_that_reads_the_sheet_or_goes_round() {
        for (formula, word) in [
            ("A1*2", "cells"),
            ("Sales*Price", "Price"),
            ("'No such'*2", "No such"),
            ("Sales*", "problem"),
            ("", "Type"),
            ("NOPE(Sales)", "NOPE"),
        ] {
            let why = compile(formula, &names()).expect_err(formula);
            assert!(why.contains(word), "{formula}: {why}");
        }
        let calcs = [
            CalcField {
                name: "Margin".into(),
                formula: "Double+1".into(),
            },
            CalcField {
                name: "Double".into(),
                formula: "Margin*2".into(),
            },
        ];
        let all = Calculator::new(&names(), 5, &calcs);
        assert!(all.circular(5) && all.circular(6));
        assert!(all.value(5, &|_| Ok(1.0)).is_err());
    }
}
