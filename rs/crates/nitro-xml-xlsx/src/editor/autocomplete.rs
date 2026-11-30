// SPDX-License-Identifier: MIT
//! Function-name autocomplete for formula entry: the names Excel lists under `=SU`.

use crate::formula::function_names;

/// Most names listed at once, as in Excel's drop-down before it scrolls.
pub const MAX_SUGGESTIONS: usize = 8;

/// The identifier being typed just left of the caret, when it can start a function name:
/// a formula, outside a string literal, after `=`, an operator, `(`, `,` or space.
/// Returns its byte start.
pub fn token_start(text: &str, caret: usize) -> Option<usize> {
    if !text.starts_with('=') || caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let before = &text[..caret];
    if before.matches('"').count() % 2 == 1 {
        return None;
    }
    let start = before
        .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_'))
        .map_or(0, |i| i + 1);
    let token = &before[start..];
    let first = token.chars().next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    let prev = before[..start].chars().next_back()?;
    // `Sheet1!A1`, `A1:B2` and `$A$1` tokens are references, not function names.
    (!matches!(prev, '!' | ':' | '$' | '\'' | '[')).then_some(start)
}

/// Function names starting with the token left of the caret, alphabetical, case-insensitive.
/// Empty once the name is complete and followed by `(`.
pub fn suggest(text: &str, caret: usize) -> Vec<&'static str> {
    let Some(start) = token_start(text, caret) else {
        return Vec::new();
    };
    let token = text[start..caret].to_ascii_uppercase();
    function_names()
        .filter(|name| name.starts_with(&token))
        .take(MAX_SUGGESTIONS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_no_function_list_under_su() {
        let list = suggest("=su", 3);
        assert_eq!(&list[..3], ["SUBSTITUTE", "SUBTOTAL", "SUM"]);
        assert!(list.contains(&"SUMPRODUCT"));
        assert_eq!(suggest("=1+ROU", 6)[0], "ROUND");
        assert_eq!(suggest("=SUM(AV", 7)[0], "AVEDEV");
    }

    #[test]
    fn catches_list_opening_where_a_name_cannot_start() {
        assert!(suggest("SU", 2).is_empty(), "not a formula");
        assert!(suggest("=\"SU", 4).is_empty(), "inside a string");
        assert!(
            suggest("=Sheet1!SU", 10).is_empty(),
            "after a sheet qualifier"
        );
        assert!(
            suggest("=1SU", 4).is_empty(),
            "token starts with a digit run"
        );
        assert!(suggest("=", 1).is_empty());
        assert!(suggest("=SUM(", 5).is_empty(), "after the open paren");
    }
}
