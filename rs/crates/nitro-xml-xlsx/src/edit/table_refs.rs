// SPDX-License-Identifier: MIT
//! Structured references (`Sales[Price]`, `[@Price]`) as text: renaming a table or a column in every formula that
//! names it, and writing a reference the way a workbook file must hold it.

use crate::formula::{
    parse_structured, tokenize, StructuredRef, StructuredSpecial, Token, TokenKind, TokenValue,
};
use crate::model::{CellAddress, CellRange};
use crate::table::Table;

/// Characters a column name escapes with `'` inside a structured reference.
const ESCAPED: &[char] = &['[', ']', '#', '\'', '@'];

fn escape_column(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ESCAPED.contains(&ch) {
            out.push('\'');
        }
        out.push(ch);
    }
    out
}

/// The reference as a file stores it: always with its table's name, `[#This Row]` for `@`.
pub fn structured_text(table: &str, reference: &StructuredRef) -> String {
    let columns = match (&reference.column, &reference.column2) {
        (Some(a), Some(b)) => Some(format!("[{}]:[{}]", escape_column(a), escape_column(b))),
        (Some(a), None) => Some(format!("[{}]", escape_column(a))),
        _ => None,
    };
    let specials: Vec<&str> = reference
        .specials
        .iter()
        .map(|s| match s {
            StructuredSpecial::All => "[#All]",
            StructuredSpecial::Data => "[#Data]",
            StructuredSpecial::Headers => "[#Headers]",
            StructuredSpecial::Totals => "[#Totals]",
            StructuredSpecial::ThisRow => "[#This Row]",
        })
        .collect();
    match (specials.len(), columns) {
        (0, None) => format!("{table}[]"),
        (0, Some(columns)) if reference.column2.is_none() => format!("{table}{columns}"),
        (1, None) => format!("{table}{}", specials[0]),
        (_, None) => format!("{table}[{}]", specials.join(",")),
        (0, Some(columns)) => format!("{table}[{columns}]"),
        (_, Some(columns)) => format!("{table}[{},{columns}]", specials.join(",")),
    }
}

/// What one reference becomes: from the table it names and the reference itself to the new text.
type Change<'a> = dyn Fn(Option<&str>, Option<&StructuredRef>) -> Option<String> + 'a;

/// `formula` with `change` run on every structured reference and every table name standing alone. `change` gets the
/// table named (`None` for `[@Price]`) and the reference (`None` for a bare name) and answers the new text, or `None`
/// to leave the token as it is. The result is `None` when nothing changed or the formula cannot be read.
fn map_tables(formula: &str, change: &Change<'_>) -> Option<String> {
    let tokens = tokenize(formula).ok()?;
    let mut out = String::with_capacity(formula.len());
    let mut changed = false;
    for token in &tokens {
        let next = match token.kind {
            TokenKind::Structured => {
                let table = table_of(token);
                parse_structured(&token.text, table.unwrap_or(""))
                    .ok()
                    .and_then(|r| change(table, Some(&r)))
            }
            // A name a sheet or another workbook qualifies is a defined name, never a table.
            TokenKind::Name if token.prefix.is_none() => change(Some(&token.text), None),
            _ => None,
        };
        match next.filter(|text| *text != token.text) {
            Some(text) => {
                out.push_str(&text);
                changed = true;
            }
            None => out.push_str(&token.text),
        }
    }
    changed.then_some(out)
}

fn table_of(token: &Token) -> Option<&str> {
    match &token.value {
        Some(TokenValue::Text(name)) if !name.is_empty() => Some(name),
        _ => None,
    }
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// `formula` with the table `old` named `new`.
pub fn rename_table(formula: &str, old: &str, new: &str) -> Option<String> {
    if !contains_ignoring_case(formula, old) {
        return None;
    }
    map_tables(formula, &|table, reference| {
        let table = table?;
        if !same(table, old) {
            return None;
        }
        Some(match reference {
            Some(r) => structured_text(new, r),
            None => new.to_owned(),
        })
    })
}

/// `formula` with columns of the table `table` renamed (`renames`: old name, new name). `home` says the formula stands
/// in that table, so a reference with no table name is the table's too.
pub fn rename_columns(
    formula: &str,
    table: &str,
    renames: &[(String, String)],
    home: bool,
) -> Option<String> {
    if !formula.contains('[') {
        return None;
    }
    let renamed = |name: &Option<String>| -> Option<String> {
        let name = name.as_deref()?;
        renames
            .iter()
            .find(|(old, _)| same(old, name))
            .map(|(_, new)| new.clone())
    };
    map_tables(formula, &|named, reference| {
        let reference = reference?;
        let ours = match named {
            Some(name) => same(name, table),
            None => home,
        };
        if !ours {
            return None;
        }
        let (first, second) = (renamed(&reference.column), renamed(&reference.column2));
        if first.is_none() && second.is_none() {
            return None;
        }
        let mut next = reference.clone();
        next.column = first.or(next.column);
        next.column2 = second.or(next.column2);
        Some(structured_text(table, &next))
    })
}

/// A typed formula the way a file holds it: `[@Price]` and `Sales[@Price]` become `Sales[[#This Row],[Price]]`, the only
/// form Excel reads back. `home` is the table the cell stands in. `None` when there is nothing to change.
pub fn canonical(formula: &str, home: Option<&str>) -> Option<String> {
    if !formula.contains('[') {
        return None;
    }
    map_tables(formula, &|named, reference| {
        let reference = reference?;
        let table = named.or(home)?;
        let short = named.is_none() || reference.specials.contains(&StructuredSpecial::ThisRow);
        short.then(|| structured_text(table, reference))
    })
}

/// A column name inside `[@...]`: bare when it is one plain word, else in brackets of its own (`[@[Unit cost]]`).
fn after_at(name: &str) -> String {
    if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        name.to_owned()
    } else {
        format!("[{}]", escape_column(name))
    }
}

/// A formula as Excel shows it in the formula bar and while it is edited: `[@Price]` for this row, and no table name
/// inside the table itself (`home`). `None` when it is shown as stored, which is also the answer when the short form
/// would not be read back as the same formula.
pub fn shown(formula: &str, home: Option<&str>) -> Option<String> {
    if !formula.contains('[') {
        return None;
    }
    let short = map_tables(formula, &|named, reference| {
        let (table, reference) = (named?, reference?);
        let own = home.is_some_and(|h| same(h, table));
        let name = if own { "" } else { table };
        let (first, second) = (reference.column.as_deref(), reference.column2.as_deref());
        match reference.specials[..] {
            [StructuredSpecial::ThisRow] => Some(match (first, second) {
                (Some(a), Some(b)) => {
                    format!("{name}[@[{}]:[{}]]", escape_column(a), escape_column(b))
                }
                (Some(a), None) => format!("{name}[@{}]", after_at(a)),
                _ => format!("{name}[@]"),
            }),
            [] if own => match (first, second) {
                (Some(a), Some(b)) => {
                    Some(format!("[[{}]:[{}]]", escape_column(a), escape_column(b)))
                }
                (Some(a), None) => Some(format!("[{}]", escape_column(a))),
                _ => None,
            },
            _ => None,
        }
    })?;
    same(
        canonical(&short, home).as_deref().unwrap_or(&short),
        formula,
    )
    .then_some(short)
}

/// `formula` with every reference to `table` written as cells (`$C$3:$C$9`; `$C3` for this row), which is what the
/// table's formulas become when it turns into a range. `prefix` is the sheet to name (`Data!`, empty on the table's
/// own), `row` the row the formula stands in, and `home` says it stands in the table.
pub fn to_cells(
    formula: &str,
    table: &Table,
    prefix: &str,
    row: u32,
    home: bool,
) -> Option<String> {
    if !formula.contains('[') && !contains_ignoring_case(formula, &table.display_name) {
        return None;
    }
    map_tables(formula, &|named, reference| {
        let mine = match named {
            Some(name) => same(name, &table.display_name),
            None => home,
        };
        mine.then(|| {
            cells_of(reference, table, row)
                .map_or_else(|| "#REF!".to_owned(), |cells| format!("{prefix}{cells}"))
        })
    })
}

/// The cells a reference to `table` names; `None` when there are none (no total row, a row outside the data).
fn cells_of(reference: Option<&StructuredRef>, table: &Table, row: u32) -> Option<String> {
    let place = |name: &str| {
        table
            .columns
            .iter()
            .position(|c| same(c, name))
            .map(|i| table.range.start.col + i as u32)
    };
    let first = reference.and_then(|r| r.column.as_deref());
    let second = reference.and_then(|r| r.column2.as_deref());
    let (c1, c2) = match (first, second) {
        (Some(a), Some(b)) => (place(a)?, place(b)?),
        (Some(a), None) => (place(a)?, place(a)?),
        _ => (table.range.start.col, table.range.end.col),
    };
    let data = (table.first_data_row(), table.last_data_row());
    let specials = reference.map_or(&[][..], |r| &r.specials[..]);
    let label = |c: u32| crate::address::column_label(c);
    if specials.contains(&StructuredSpecial::ThisRow) {
        if !(data.0..=data.1).contains(&row) {
            return None;
        }
        let row = row + 1;
        return Some(if c1 == c2 {
            format!("${}{row}", label(c1))
        } else {
            format!("${}{row}:${}{row}", label(c1), label(c2))
        });
    }
    let rows = specials
        .iter()
        .map(|special| match special {
            StructuredSpecial::All => Some((table.range.start.row, table.range.end.row)),
            StructuredSpecial::Headers => table
                .header_row
                .then_some((table.range.start.row, table.range.start.row)),
            StructuredSpecial::Totals => table
                .totals_row
                .then_some((table.range.end.row, table.range.end.row)),
            _ => Some(data),
        })
        .collect::<Option<Vec<_>>>()?;
    let top = rows.iter().map(|r| r.0).min().unwrap_or(data.0);
    let bottom = rows.iter().map(|r| r.1).max().unwrap_or(data.1);
    Some(crate::names::absolute_ref(&CellRange {
        start: CellAddress { row: top, col: c1 },
        end: CellAddress {
            row: bottom,
            col: c2,
        },
    }))
}

fn contains_ignoring_case(text: &str, needle: &str) -> bool {
    if needle.is_ascii() {
        let needle = needle.as_bytes();
        !needle.is_empty()
            && text
                .as_bytes()
                .windows(needle.len())
                .any(|w| w.eq_ignore_ascii_case(needle))
    } else {
        text.to_lowercase().contains(&needle.to_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_short_row_references_saved_as_typed() {
        // Catches: `=[@Price]*2` saved as typed, which Excel calls a damaged workbook.
        assert_eq!(
            canonical("[@Price]*[@[Unit cost]]", Some("Sales")).as_deref(),
            Some("Sales[[#This Row],[Price]]*Sales[[#This Row],[Unit cost]]")
        );
        assert_eq!(
            canonical("SUM(Sales[@Price],Other[@[A]:[B]])", Some("Sales")).as_deref(),
            Some("SUM(Sales[[#This Row],[Price]],Other[[#This Row],[A]:[B]])")
        );
        // Already as a file holds it, or no table to name.
        assert_eq!(canonical("SUM(Sales[Price])", Some("Sales")), None);
        assert_eq!(canonical("[@Price]", None), None);
        assert_eq!(canonical("[1]Data!A1", Some("Sales")), None);
    }

    #[test]
    fn a_table_formula_is_shown_as_excel_shows_it() {
        // Catches: `Sales[[#This Row],[Price]]` in the formula bar where Excel shows `[@Price]`, and a short form that is
        // not read back as the same formula.
        let show = |f: &str, home: Option<&str>| {
            let text = shown(f, home).unwrap_or_else(|| f.to_owned());
            let stored = canonical(&text, home).unwrap_or_else(|| text.clone());
            assert!(same(&stored, f), "{text} is read back as {stored}");
            text
        };
        let row = "Sales[[#This Row],[Price]]*Sales[[#This Row],[Unit cost]]";
        assert_eq!(show(row, Some("Sales")), "[@Price]*[@[Unit cost]]");
        assert_eq!(show(row, None), "Sales[@Price]*Sales[@[Unit cost]]");
        let odd = "SUM(Sales[[#This Row],[Q1]:[Q4]])-Sales[[#This Row],[Fee '[USD']]]";
        assert_eq!(
            show(odd, Some("sales")),
            odd.replace("Sales[[#This Row],[Q1]:[Q4]]", "[@[Q1]:[Q4]]")
                .replace("Sales[[#This Row],[Fee '[USD']]]", "[@[Fee '[USD']]]")
        );
        assert_eq!(
            show("SUM(Sales[Price])/SUM(Other[Price])", Some("Sales")),
            "SUM([Price])/SUM(Other[Price])"
        );
        let total = "SUM(Sales[[#Totals],[Price]])+[1]Data!A1+LEN(\"Sales[Price]\")";
        assert_eq!(show(total, Some("Sales")), total);
    }

    #[test]
    fn catches_a_renamed_table_or_column_leaving_formulas_behind() {
        // Catches: formulas keeping the old name of a renamed table or column (#NAME? / #REF!), or text and other tables
        // that only look alike being rewritten.
        assert_eq!(
            rename_table(
                "SUM(sales[Price])+ROWS(Sales)+SalesTax+LEN(\"Sales\")",
                "Sales",
                "Deals"
            )
            .as_deref(),
            Some("SUM(Deals[Price])+ROWS(Deals)+SalesTax+LEN(\"Sales\")")
        );
        assert_eq!(rename_table("SalesTax*2", "Sales", "Deals"), None);
        let to = [("Price".to_owned(), "Unit [USD]".to_owned())];
        assert_eq!(
            rename_columns("SUM(Sales[Price])+Other[Price]", "Sales", &to, false).as_deref(),
            Some("SUM(Sales[Unit '[USD']])+Other[Price]")
        );
        assert_eq!(
            rename_columns("[@Price]*Sales[[#Totals],[Price]]", "Sales", &to, true).as_deref(),
            Some("Sales[[#This Row],[Unit '[USD']]]*Sales[[#Totals],[Unit '[USD']]]")
        );
        assert_eq!(rename_columns("[@Price]", "Sales", &to, false), None);
    }
}
