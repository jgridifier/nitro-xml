// SPDX-License-Identifier: MIT
//! What Excel says before it takes a formula somebody typed: a formula that cannot be read, or a call with too few or
//! too many arguments, is not entered; the editor stays open so it can be put right.

use super::formula_refs::complete_parens;
use super::signature::params;
use crate::formula::{normalize_function_name, parse_formula, FormulaAst};

const UNREADABLE: &str = "There's a problem with this formula.\n\nIf you didn't mean to type a formula, put an apostrophe (') before the first character.";
const TOO_FEW: &str = "You've entered too few arguments for this function.";
const TOO_MANY: &str = "You've entered too many arguments for this function.";

/// Why the typed `text` cannot be entered, in words for the person typing; `None` when it can.
pub fn entry_problem(text: &str) -> Option<&'static str> {
    // `=` alone is entered as text, as before.
    if !text.starts_with('=') || text.trim().len() < 2 {
        return None;
    }
    let closed = complete_parens(text);
    match parse_formula(closed.as_deref().unwrap_or(text)) {
        Ok(ast) => argument_problem(&ast),
        // Table references, array constants, spill and implicit intersection have forms this parser may not know: a
        // formula it cannot judge is let through rather than refused wrongly.
        Err(_) if text.contains(['[', '{', '#', '@']) => None,
        Err(_) => Some(UNREADABLE),
    }
}

fn argument_problem(ast: &FormulaAst) -> Option<&'static str> {
    match ast {
        FormulaAst::Unary { operand, .. } | FormulaAst::Percent { operand } => {
            argument_problem(operand)
        }
        FormulaAst::Binary { left, right, .. } => {
            argument_problem(left).or_else(|| argument_problem(right))
        }
        FormulaAst::Invoke { callee, args } => {
            argument_problem(callee).or_else(|| args.iter().find_map(argument_problem))
        }
        FormulaAst::Call { name, args, .. } => {
            count_problem(name, args).or_else(|| args.iter().find_map(argument_problem))
        }
        _ => None,
    }
}

fn count_problem(name: &str, args: &[FormulaAst]) -> Option<&'static str> {
    let name = normalize_function_name(name);
    let params = params(&name)?;
    // `SUM()` reads as one missing argument or none, depending on the parser: both are no argument.
    let given = match args {
        [FormulaAst::Missing] => 0,
        _ => args.len(),
    };
    let needed = params
        .iter()
        .filter(|p| !p.starts_with('[') && **p != "...")
        .count();
    if given < needed {
        return Some(TOO_FEW);
    }
    // The hint shows one form of INDEX; its other form takes a fourth argument.
    let open_ended = params.last() == Some(&"...") || name == "INDEX";
    (!open_ended && given > params.len()).then_some(TOO_MANY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_a_broken_formula_being_entered() {
        // Catches: `=1+`, a stray bracket or an open string entered as a dead cell instead of being sent back.
        for bad in ["=1+", "=A1)", "=SUM(A1:A3))", "=\"abc", "=*2", "=A1 B2 +"] {
            assert_eq!(entry_problem(bad), Some(UNREADABLE), "{bad}");
        }
    }

    #[test]
    fn catches_a_call_with_the_wrong_number_of_arguments_being_entered() {
        // Catches: `=SUBSTITUTE(B3:B4` entered with its other arguments missing (Excel refuses it).
        assert_eq!(entry_problem("=SUBSTITUTE(B3:B4"), Some(TOO_FEW));
        assert_eq!(entry_problem("=1+SUM(ROUND(A1))"), Some(TOO_FEW));
        assert_eq!(entry_problem("=SUM()"), Some(TOO_FEW));
        assert_eq!(entry_problem("=ABS(1,2)"), Some(TOO_MANY));
        assert_eq!(entry_problem("=TODAY(1)"), Some(TOO_MANY));
    }

    #[test]
    fn catches_a_good_formula_being_refused() {
        // Catches: a formula Excel takes being sent back: open brackets it closes, empty arguments, unknown names,
        // table references, spills, and text that only looks like a formula.
        for good in [
            "=SUM(A1:A3",
            "=IF(A1,,2)",
            "=INDEX(A1:C3,,2)",
            "=INDEX((A1:B2,C1:D2),1,1,2)",
            "=TODAY()",
            "=PI()",
            "=MYFUNC(1,2,3)",
            "=Sales[Amount]",
            "=SUM(Sales[[#This Row],[Q1]:[Q4]])",
            "=A1#",
            "=@A1:A3",
            "={1,2;3,4}",
            "='My Sheet'!A1*2%",
            "=LET(x,1,x+1)",
            "=LAMBDA(x,x+1)(2)",
            "=A1:A3 A2:C2",
            "=-A1^-2",
            "=\n SUM( A1 , 2 )",
            "=#REF!+1",
            "=TRUE",
            "=[1]Sheet1!A1",
            "=1:3",
            "=A:A",
            "=Sheet2!$B$2&\"x\"\"y\"",
            "=",
            "= ",
            "text",
            "-5",
        ] {
            assert_eq!(entry_problem(good), None, "{good}");
        }
    }
}
