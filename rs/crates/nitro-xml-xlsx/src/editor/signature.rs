// SPDX-License-Identifier: MIT
//! Argument tooltip for formula entry: Excel's `SUM(number1, [number2], ...)` hint with the
//! argument under the caret highlighted.

/// Excel's canonical argument lists. Functions absent here get no tooltip rather than a guess.
/// Functions whose optional arguments come in bracketed groups (IFS, SWITCH, SUMIFS, COUNTIFS,
/// ...) are left out until the tooltip can render a group as one highlight.
const SIGNATURES: &[(&str, &str)] = &[
    ("ABS", "number"),
    ("AND", "logical1, [logical2], ..."),
    ("AVERAGE", "number1, [number2], ..."),
    ("AVERAGEIF", "range, criteria, [average_range]"),
    ("CEILING", "number, significance"),
    ("CHOOSE", "index_num, value1, [value2], ..."),
    ("COLUMN", "[reference]"),
    ("CONCAT", "text1, [text2], ..."),
    ("CONCATENATE", "text1, [text2], ..."),
    ("COUNT", "value1, [value2], ..."),
    ("COUNTA", "value1, [value2], ..."),
    ("COUNTBLANK", "range"),
    ("COUNTIF", "range, criteria"),
    ("DATE", "year, month, day"),
    ("DATEDIF", "start_date, end_date, unit"),
    ("DAY", "serial_number"),
    ("EDATE", "start_date, months"),
    ("EOMONTH", "start_date, months"),
    ("EXACT", "text1, text2"),
    ("EXP", "number"),
    ("FIND", "find_text, within_text, [start_num]"),
    ("FLOOR", "number, significance"),
    (
        "HLOOKUP",
        "lookup_value, table_array, row_index_num, [range_lookup]",
    ),
    ("HOUR", "serial_number"),
    ("IF", "logical_test, [value_if_true], [value_if_false]"),
    ("IFERROR", "value, value_if_error"),
    ("IFNA", "value, value_if_na"),
    ("INDEX", "array, row_num, [column_num]"),
    ("INDIRECT", "ref_text, [a1]"),
    ("INT", "number"),
    ("ISBLANK", "value"),
    ("ISERROR", "value"),
    ("ISNUMBER", "value"),
    ("ISTEXT", "value"),
    ("LARGE", "array, k"),
    ("LEFT", "text, [num_chars]"),
    ("LEN", "text"),
    ("LN", "number"),
    ("LOG", "number, [base]"),
    ("LOWER", "text"),
    ("MATCH", "lookup_value, lookup_array, [match_type]"),
    ("MAX", "number1, [number2], ..."),
    ("MEDIAN", "number1, [number2], ..."),
    ("MID", "text, start_num, num_chars"),
    ("MIN", "number1, [number2], ..."),
    ("MINUTE", "serial_number"),
    ("MOD", "number, divisor"),
    ("MONTH", "serial_number"),
    ("NETWORKDAYS", "start_date, end_date, [holidays]"),
    ("NOT", "logical"),
    ("NOW", ""),
    ("OFFSET", "reference, rows, cols, [height], [width]"),
    ("OR", "logical1, [logical2], ..."),
    ("PI", ""),
    ("PMT", "rate, nper, pv, [fv], [type]"),
    ("POWER", "number, power"),
    ("PROPER", "text"),
    ("RAND", ""),
    ("RANDBETWEEN", "bottom, top"),
    ("REPLACE", "old_text, start_num, num_chars, new_text"),
    ("REPT", "text, number_times"),
    ("RIGHT", "text, [num_chars]"),
    ("ROUND", "number, num_digits"),
    ("ROUNDDOWN", "number, num_digits"),
    ("ROUNDUP", "number, num_digits"),
    ("ROW", "[reference]"),
    ("SEARCH", "find_text, within_text, [start_num]"),
    ("SECOND", "serial_number"),
    ("SMALL", "array, k"),
    ("SQRT", "number"),
    ("SUBSTITUTE", "text, old_text, new_text, [instance_num]"),
    ("SUM", "number1, [number2], ..."),
    ("SUMIF", "range, criteria, [sum_range]"),
    ("SUMPRODUCT", "array1, [array2], ..."),
    ("TEXT", "value, format_text"),
    ("TEXTJOIN", "delimiter, ignore_empty, text1, [text2], ..."),
    ("TODAY", ""),
    ("TRIM", "text"),
    ("TRUNC", "number, [num_digits]"),
    ("UPPER", "text"),
    ("VALUE", "text"),
    (
        "VLOOKUP",
        "lookup_value, table_array, col_index_num, [range_lookup]",
    ),
    ("WEEKDAY", "serial_number, [return_type]"),
    (
        "XLOOKUP",
        "lookup_value, lookup_array, return_array, [if_not_found], [match_mode], [search_mode]",
    ),
    ("YEAR", "serial_number"),
];

/// The tooltip for the call the caret is inside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgTooltip {
    /// Upper-case function name.
    pub name: String,
    /// Argument labels in order; a trailing `...` marks a repeating tail.
    pub params: Vec<&'static str>,
    /// Index into `params` to highlight; `None` when past the end of a fixed-arity function.
    pub current: Option<usize>,
}

/// Argument labels for `name` (upper-case), `Some(vec![])` for a no-argument function.
pub fn params(name: &str) -> Option<Vec<&'static str>> {
    let (_, sig) = SIGNATURES.iter().find(|(n, _)| *n == name)?;
    Some(if sig.is_empty() {
        Vec::new()
    } else {
        sig.split(", ").collect()
    })
}

/// The innermost open function call left of `caret` in a formula and the zero-based index of
/// the argument the caret is in. String literals, quoted sheet names and `{}` array constants
/// are skipped, and parentheses that do not follow a name only group.
pub fn open_call(text: &str, caret: usize) -> Option<(String, usize)> {
    if !text.starts_with('=') || caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    struct Frame {
        name: Option<String>,
        arg: usize,
    }
    let before = &text[..caret];
    let mut stack: Vec<Frame> = Vec::new();
    let (mut in_str, mut in_quote, mut braces) = (false, false, 0usize);
    for (i, c) in before.char_indices().skip(1) {
        if in_str {
            in_str = c != '"';
        } else if in_quote {
            in_quote = c != '\'';
        } else {
            match c {
                '"' => in_str = true,
                '\'' => in_quote = true,
                '{' => braces += 1,
                '}' => braces = braces.saturating_sub(1),
                '(' => {
                    let head = &before[..i];
                    let start = head
                        .rfind(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '.' || ch == '_'))
                        .map_or(0, |p| p + 1);
                    let tok = &head[start..];
                    let is_name = tok.chars().next().is_some_and(|f| f.is_ascii_alphabetic())
                        && !matches!(
                            head[..start].chars().next_back(),
                            Some('!' | ':' | '$' | '\'' | '[')
                        );
                    stack.push(Frame {
                        name: is_name.then(|| tok.to_ascii_uppercase()),
                        arg: 0,
                    });
                }
                ')' => {
                    stack.pop();
                }
                ',' if braces == 0 => {
                    if let Some(top) = stack.last_mut() {
                        top.arg += 1;
                    }
                }
                _ => {}
            }
        }
    }
    if in_str || in_quote {
        return None;
    }
    // Commas inside a grouping paren belong to the group; the enclosing call keeps its count.
    stack
        .into_iter()
        .rev()
        .find_map(|f| f.name.map(|n| (n, f.arg)))
}

/// Tooltip for the caret position, `None` outside a call or for a function without a signature.
pub fn tooltip(text: &str, caret: usize) -> Option<ArgTooltip> {
    let (name, arg) = open_call(text, caret)?;
    let params = params(&name)?;
    let current = if arg < params.len() && params[arg] != "..." {
        Some(arg)
    } else if params.last() == Some(&"...") {
        // Past the listed arguments of a variadic function Excel keeps the last named one lit.
        Some(params.len() - 2)
    } else {
        None
    };
    Some(ArgTooltip {
        name,
        params,
        current,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formula::function_names;

    #[test]
    fn catches_signature_for_a_name_the_registry_lacks() {
        // Catches: a typo'd or unimplemented name in the table offering a tooltip for a function that does not exist.
        let known: Vec<_> = function_names().collect();
        for (name, _) in SIGNATURES {
            assert!(known.contains(name), "{name} is not a registered function");
        }
    }

    #[test]
    fn catches_commas_and_parens_in_strings_moving_the_argument() {
        // Catches: a `,` or `)` inside a string literal or quoted sheet name being counted as syntax.
        assert_eq!(open_call("=IF(A1,\"a,)\",", 13), Some(("IF".into(), 2)));
        assert_eq!(open_call("=IF('a,b)'!A1,", 14), Some(("IF".into(), 1)));
        assert_eq!(open_call("=IF(\"\"\"(\",", 10), Some(("IF".into(), 1)));
        assert_eq!(open_call("=\"SUM(", 6), None);
    }

    #[test]
    fn catches_outer_function_shown_for_nested_call() {
        // Catches: the tooltip staying on the outer call while the caret is inside a nested one, and not returning after the inner call closes.
        assert_eq!(open_call("=SUM(1,IF(", 10), Some(("IF".into(), 0)));
        assert_eq!(open_call("=SUM(1,IF(A,B,", 14), Some(("IF".into(), 2)));
        assert_eq!(open_call("=SUM(1,IF(A,B,C)", 16), Some(("SUM".into(), 1)));
        assert_eq!(open_call("=SUM(1,IF(A,B,C))", 17), None);
    }

    #[test]
    fn catches_grouping_parens_and_array_constants_counting_commas() {
        // Catches: commas inside `(1+2)` grouping or `{1,2}` constants advancing the enclosing call's argument.
        assert_eq!(open_call("=SUM((1+2),", 11), Some(("SUM".into(), 1)));
        assert_eq!(open_call("=SUM((1,", 8), Some(("SUM".into(), 0)));
        assert_eq!(
            open_call("=INDEX({1,2;3,4},", 17),
            Some(("INDEX".into(), 1))
        );
        assert_eq!(open_call("=(1+2)", 6), None);
        assert_eq!(open_call("=Sheet1!A1+(", 12), None);
        assert_eq!(open_call("SUM(", 4), None, "not a formula");
    }

    #[test]
    fn catches_variadic_highlight_running_off_the_end() {
        // Catches: the highlight vanishing (or hitting the `...` marker) on the third argument of SUM, and a fixed-arity call highlighting a phantom argument.
        let t = tooltip("=SUM(1,2,3,", 11).unwrap();
        assert_eq!(t.current, Some(1));
        assert_eq!(t.params, ["number1", "[number2]", "..."]);
        assert_eq!(tooltip("=ROUND(1,2,3", 12).unwrap().current, None);
        assert_eq!(tooltip("=TODAY(", 7).unwrap().params.len(), 0);
        assert!(tooltip("=NOSUCHFN(", 10).is_none());
    }
}
