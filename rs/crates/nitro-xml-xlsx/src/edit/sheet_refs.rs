// SPDX-License-Identifier: MIT
//! Rewrite sheet-name qualifiers in formula text when a sheet is renamed (#684).
//!
//! Lexical, not a full parse: string literals are skipped and only a qualifier that is exactly
//! the old sheet name (`Old!A1`, `'Old'!A1`, `Old:Other!A1` first half) is replaced.

fn plain_ident(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let start = |c: char| c.is_alphabetic() || c == '_';
    start(first) && chars.all(|c| start(c) || c.is_ascii_digit() || c == '.')
}

fn looks_like_cell(name: &str) -> bool {
    let letters = name.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    let rest = &name[letters..];
    (1..=3).contains(&letters) && !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
}

/// Qualifier text for `name`, quoted when Excel needs it.
pub fn quote_sheet(name: &str) -> String {
    let upper = name.to_ascii_uppercase();
    if plain_ident(name) && !looks_like_cell(name) && upper != "TRUE" && upper != "FALSE" {
        name.to_owned()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// `formula` with every `old!` / `'old'!` qualifier renamed to `new`; `None` when nothing matched.
pub fn rename_sheet_in_formula(formula: &str, old: &str, new: &str) -> Option<String> {
    let chars: Vec<char> = formula.chars().collect();
    let eq = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    let mut out = String::with_capacity(formula.len() + 8);
    let mut changed = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            // String literal: copy through, `""` escapes a quote.
            out.push(c);
            i += 1;
            while i < chars.len() {
                out.push(chars[i]);
                if chars[i] == '"' {
                    if chars.get(i + 1) == Some(&'"') {
                        out.push('"');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if c == '\'' {
            let mut j = i + 1;
            let mut name = String::new();
            while j < chars.len() {
                if chars[j] == '\'' {
                    if chars.get(j + 1) == Some(&'\'') {
                        name.push('\'');
                        j += 2;
                        continue;
                    }
                    break;
                }
                name.push(chars[j]);
                j += 1;
            }
            if j < chars.len() && chars.get(j + 1) == Some(&'!') && eq(&name, old) {
                out.push_str(&quote_sheet(new));
                changed = true;
            } else {
                out.extend(&chars[i..=j.min(chars.len() - 1)]);
            }
            i = j + 1;
            continue;
        }
        let prev_ident = i > 0 && {
            let p = chars[i - 1];
            p.is_alphanumeric() || p == '_' || p == '.' || p == '\'' || p == '!'
        };
        if !prev_ident && (c.is_alphabetic() || c == '_') {
            let mut j = i;
            while j < chars.len()
                && (chars[j].is_alphanumeric() || chars[j] == '_' || chars[j] == '.')
            {
                j += 1;
            }
            let word: String = chars[i..j].iter().collect();
            if chars.get(j) == Some(&'!') && eq(&word, old) {
                out.push_str(&quote_sheet(new));
                changed = true;
            } else {
                out.push_str(&word);
            }
            i = j;
            continue;
        }
        out.push(c);
        i += 1;
    }
    changed.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_plain_and_quoted_qualifiers_only() {
        // Catches: renaming a sheet leaving formulas that point at its old name (#REF! on reload).
        assert_eq!(
            rename_sheet_in_formula("SUM(Data!A1:A3)+'Data'!B1", "Data", "My Data").as_deref(),
            Some("SUM('My Data'!A1:A3)+'My Data'!B1")
        );
        // Text literals, longer names and unrelated names are left alone.
        assert_eq!(
            rename_sheet_in_formula("\"Data!A1\"&MyData!A1&Data2!A1", "Data", "X"),
            None
        );
        assert_eq!(
            rename_sheet_in_formula("'it''s'!A1", "it's", "plain").as_deref(),
            Some("plain!A1")
        );
    }

    #[test]
    fn quotes_names_that_read_as_cells() {
        // Catches: a renamed sheet "A1" written unquoted, which Excel reads as a cell.
        assert_eq!(quote_sheet("A1"), "'A1'");
        assert_eq!(quote_sheet("Sales"), "Sales");
        assert_eq!(quote_sheet("Q1 2026"), "'Q1 2026'");
    }
}
