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

/// The qualifier for one sheet or a 3-D range (`parts` = first and last sheet) with `old` renamed to `new`. A 3-D
/// range is quoted as a whole, as Excel writes it (`'Jan:Dec 2026'!`, never `Jan:'Dec 2026'!`).
fn qualifier(parts: &[&str], old: &str, new: &str) -> String {
    let named: Vec<&str> = parts
        .iter()
        .map(|p| {
            if p.to_lowercase() == old.to_lowercase() {
                new
            } else {
                p
            }
        })
        .collect();
    if named.len() == 1 {
        return quote_sheet(named[0]);
    }
    if named.iter().all(|p| !quote_sheet(p).starts_with('\'')) {
        return named.join(":");
    }
    format!("'{}'", named.join(":").replace('\'', "''"))
}

/// `formula` with every `old!` / `'old'!` qualifier renamed to `new`; `None` when nothing matched.
pub fn rename_sheet_in_formula(formula: &str, old: &str, new: &str) -> Option<String> {
    rewrite_qualifier(formula, old, Some(new))
}

/// `formula` with every reference into the deleted sheet `old` (`Old!A1:B2`) replaced by `#REF!`.
pub fn delete_sheet_in_formula(formula: &str, old: &str) -> Option<String> {
    rewrite_qualifier(formula, old, None)
}

/// Skip the reference that follows a qualifier (`A1`, `$A$1:$B$2`, `A:A`, `1:3`).
fn ref_end(chars: &[char], mut i: usize) -> usize {
    while i < chars.len()
        && (chars[i].is_ascii_alphanumeric() || chars[i] == '$' || chars[i] == ':')
    {
        i += 1;
    }
    i
}

fn rewrite_qualifier(formula: &str, old: &str, new: Option<&str>) -> Option<String> {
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
            // A sheet name cannot hold `:`, so one in a quoted qualifier is a 3-D range (`'Jan:Dec 2026'!B3`).
            let parts: Vec<&str> = name.split(':').collect();
            if j < chars.len() && chars.get(j + 1) == Some(&'!') && parts.iter().any(|p| eq(p, old))
            {
                changed = true;
                match new {
                    Some(new) => out.push_str(&qualifier(&parts, old, new)),
                    None => {
                        out.push_str("#REF!");
                        i = ref_end(&chars, j + 2);
                        continue;
                    }
                }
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
            // A 3-D qualifier `First:Last!B3`: both ends are sheet names, and the pair is written as one.
            let mut last = None;
            if chars.get(j) == Some(&':') {
                let mut k = j + 1;
                if chars.get(k).is_some_and(|c| c.is_alphabetic() || *c == '_') {
                    while k < chars.len()
                        && (chars[k].is_alphanumeric() || chars[k] == '_' || chars[k] == '.')
                    {
                        k += 1;
                    }
                    if chars.get(k) == Some(&'!') {
                        last = Some((chars[j + 1..k].iter().collect::<String>(), k));
                    }
                }
            }
            if let Some((second, k)) = last {
                if eq(&word, old) || eq(&second, old) {
                    changed = true;
                    match new {
                        Some(new) => out.push_str(&qualifier(&[&word, &second], old, new)),
                        None => {
                            out.push_str("#REF!");
                            i = ref_end(&chars, k + 1);
                            continue;
                        }
                    }
                } else {
                    out.push_str(&word);
                    out.push(':');
                    out.push_str(&second);
                }
                i = k;
                continue;
            }
            if chars.get(j) == Some(&'!') && eq(&word, old) {
                changed = true;
                match new {
                    Some(new) => out.push_str(&quote_sheet(new)),
                    None => {
                        out.push_str("#REF!");
                        i = ref_end(&chars, j + 1);
                        continue;
                    }
                }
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

fn unescape(t: &str) -> String {
    t.replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn escape(t: &str) -> String {
    t.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn rename_chain(text: &str, renames: &[(String, String)]) -> Option<String> {
    let mut cur = unescape(text);
    let mut changed = false;
    for (old, new) in renames {
        if let Some(next) = rename_sheet_in_formula(&cur, old, new) {
            cur = next;
            changed = true;
        }
    }
    changed.then(|| escape(&cur))
}

/// Apply the session's renames, in order, to the formulas inside a chart part (`<c:f>…</c:f>`) or to
/// a worksheet's carried `<hyperlinks>` (`location="…"`). `None` when nothing referenced a renamed sheet.
pub fn rename_in_xml(xml: &str, renames: &[(String, String)]) -> Option<String> {
    if renames.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    let mut changed = false;
    while !rest.is_empty() {
        // Next target: an element text `<c:f>` or an attribute `location="`.
        let f = rest.find("<c:f>").map(|i| (i, "<c:f>", "</c:f>"));
        let l = rest.find(" location=\"").map(|i| (i, " location=\"", "\""));
        let Some((at, open, close)) = [f, l].into_iter().flatten().min_by_key(|t| t.0) else {
            break;
        };
        let body_start = at + open.len();
        let Some(len) = rest[body_start..].find(close) else {
            break;
        };
        out.push_str(&rest[..body_start]);
        let body = &rest[body_start..body_start + len];
        match rename_chain(body, renames) {
            Some(next) => {
                out.push_str(&next);
                changed = true;
            }
            None => out.push_str(body),
        }
        rest = &rest[body_start + len..];
    }
    out.push_str(rest);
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
    fn deleting_a_sheet_turns_its_references_into_ref_errors() {
        // Catches: formulas pointing at a deleted sheet silently reading another sheet or a stale value instead of #REF!.
        assert_eq!(
            delete_sheet_in_formula("SUM(Data!A1:B2)+'Data'!$C$3+Other!A1", "Data").as_deref(),
            Some("SUM(#REF!)+#REF!+Other!A1")
        );
        assert_eq!(delete_sheet_in_formula("Other!A1", "Data"), None);
    }

    #[test]
    fn rewrites_chart_formulas_and_hyperlink_locations() {
        // Catches: a renamed sheet leaving chart series and internal hyperlinks pointing at the old name.
        let renames = [("Sheet1".to_owned(), "My Data".to_owned())];
        let chart =
            "<c:ser><c:val><c:numRef><c:f>Sheet1!$B$2:$B$5</c:f></c:numRef></c:val></c:ser>";
        assert_eq!(
            rename_in_xml(chart, &renames).unwrap(),
            "<c:ser><c:val><c:numRef><c:f>'My Data'!$B$2:$B$5</c:f></c:numRef></c:val></c:ser>"
        );
        let links = "<hyperlinks><hyperlink ref=\"A1\" location=\"&apos;Sheet1&apos;!B2\" display=\"x\"/></hyperlinks>";
        assert_eq!(
            rename_in_xml(links, &renames).unwrap(),
            "<hyperlinks><hyperlink ref=\"A1\" location=\"'My Data'!B2\" display=\"x\"/></hyperlinks>"
        );
        assert!(rename_in_xml("<c:f>Other!A1</c:f>", &renames).is_none());
    }

    #[test]
    fn catches_3d_reference_renamed_into_an_invalid_qualifier() {
        // Catches: renaming the last sheet of `SUM(BU01:BU30!C3)` to `BU30 Asia` writing `BU01:'BU30 Asia'!C3`
        // (Excel rejects it; the engine gave #VALUE! on every consolidation cell), and renaming the first sheet of a
        // 3-D range leaving the old name in place.
        assert_eq!(
            rename_sheet_in_formula("SUM(North:South!C3)", "South", "South Asia").as_deref(),
            Some("SUM('North:South Asia'!C3)")
        );
        assert_eq!(
            rename_sheet_in_formula("SUM(North:South!C3)", "North", "Americas").as_deref(),
            Some("SUM(Americas:South!C3)")
        );
        assert_eq!(
            rename_sheet_in_formula("SUM('North:South Asia'!C3)", "South Asia", "Asia").as_deref(),
            Some("SUM(North:Asia!C3)")
        );
        // A name that reads as a cell (BU30) is quoted, and the 3-D pair with it.
        assert_eq!(
            rename_sheet_in_formula("SUM('Jan:Dec'!B2)+Jan!B2", "Jan", "BU01").as_deref(),
            Some("SUM('BU01:Dec'!B2)+'BU01'!B2")
        );
        assert_eq!(rename_sheet_in_formula("SUM(A:B!C3)", "C", "D"), None);
    }

    #[test]
    fn quotes_names_that_read_as_cells() {
        // Catches: a renamed sheet "A1" written unquoted, which Excel reads as a cell.
        assert_eq!(quote_sheet("A1"), "'A1'");
        assert_eq!(quote_sheet("Sales"), "Sales");
        assert_eq!(quote_sheet("Q1 2026"), "'Q1 2026'");
    }
}
