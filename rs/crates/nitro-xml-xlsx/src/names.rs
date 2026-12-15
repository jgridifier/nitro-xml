// SPDX-License-Identifier: MIT
//! Defined names for the Name Box and Go To (#1060): which names a person can pick, where a typed name,
//! A1 reference, range or `Sheet!ref` leads, and which new names Excel accepts.
//!
//! Pure functions over sheet names and the workbook's `definedName` list; the editor and the wasm host
//! decide what to do with the answer. Every refusal carries Excel's own words and a stable code.

use crate::address::{column_index, parse_range, MAX_COL, MAX_ROW};
use crate::edit::sheet_refs::quote_sheet;
use crate::model::{CellRange, DefinedName};

/// Excel's message for a Name Box or Go To entry that leads nowhere.
pub const REFERENCE_INVALID: &str = "Reference isn't valid.";
/// Excel's message for a new name it will not take.
pub const NAME_INVALID: &str = "The name that you entered is not valid. Reasons for this can include: the name begins with a space or a number; the name contains a space or other invalid characters; the name conflicts with an Excel built-in name or the name of another object in the workbook.";
/// Excel's message for a new name that is already used in its scope.
pub const NAME_TAKEN: &str = "That name is already taken. Try a different one.";
const NAME_MAX: usize = 255;

/// A refusal: `code` is `reference_invalid` or `name_invalid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameError {
    pub code: &'static str,
    pub message: String,
}

fn reference_invalid() -> NameError {
    NameError {
        code: "reference_invalid",
        message: REFERENCE_INVALID.to_owned(),
    }
}

fn name_invalid(message: impl Into<String>) -> NameError {
    NameError {
        code: "name_invalid",
        message: message.into(),
    }
}

/// Where a reference lands: one sheet and one rectangle (whole rows and columns span the sheet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub sheet: u32,
    pub range: CellRange,
}

/// One entry of the Name Box list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameEntry {
    pub name: String,
    /// What the name refers to, as the file stores it (`Model!$B$2:$B$13`).
    pub refers_to: String,
    /// `None` for a workbook name, else the sheet it belongs to.
    pub scope: Option<u32>,
    pub target: Target,
}

/// What a Name Box entry asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameBoxEntry {
    Goto(Target),
    /// A new, valid name to define over the selection.
    Define(String),
}

/// A built-in name (`_xlnm.Print_Area`, `_xlnm._FilterDatabase`, ...): Excel never lists these.
pub(crate) fn is_builtin(name: &str) -> bool {
    name.starts_with("_xlnm.") || name.starts_with("_xlfn.")
}

pub(crate) fn sheet_index(sheets: &[String], name: &str) -> Option<u32> {
    let lower = name.to_lowercase();
    sheets
        .iter()
        .position(|s| s.to_lowercase() == lower)
        .map(|i| i as u32)
}

/// `Sheet!rest` or `'My Sheet'!rest` split into the sheet name and the rest; `None` without a qualifier.
pub(crate) fn split_qualifier(text: &str) -> Result<Option<(String, &str)>, NameError> {
    if let Some(quoted) = text.strip_prefix('\'') {
        let mut name = String::new();
        let mut chars = quoted.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            if c != '\'' {
                name.push(c);
                continue;
            }
            if matches!(chars.peek(), Some((_, '\''))) {
                name.push('\'');
                chars.next();
                continue;
            }
            // Closing quote: `!` must follow.
            let rest = &quoted[i + 1..];
            return match rest.strip_prefix('!') {
                Some(r) => Ok(Some((name, r))),
                None => Err(reference_invalid()),
            };
        }
        return Err(reference_invalid());
    }
    Ok(text
        .rfind('!')
        .map(|at| (text[..at].to_owned(), &text[at + 1..])))
}

/// The one area `formula` names (`Sheet!$A$1:$B$2`), or `None` for a constant, a calculation, a union or a
/// broken reference.
pub fn target_of_formula(sheets: &[String], formula: &str) -> Option<Target> {
    let f = formula.trim().trim_start_matches('=').trim();
    let (sheet, rest) = split_qualifier(f).ok()??;
    let sheet = sheet_index(sheets, &sheet)?;
    Some(Target {
        sheet,
        range: parse_range(rest)?,
    })
}

/// Every name the Name Box and Go To list: visible, not built in, referring to one area. Order is the file's.
pub fn list_names(sheets: &[String], defined: &[DefinedName]) -> Vec<NameEntry> {
    defined
        .iter()
        .filter(|n| n.hidden != Some(true) && !is_builtin(&n.name))
        .filter(|n| n.local_sheet.is_none_or(|s| (s as usize) < sheets.len()))
        .filter_map(|n| {
            Some(NameEntry {
                name: n.name.clone(),
                refers_to: n.formula.clone(),
                scope: n.local_sheet,
                target: target_of_formula(sheets, &n.formula)?,
            })
        })
        .collect()
}

/// The defined name `name` as seen from `scope`: the sheet's own name first, then the workbook's.
pub(crate) fn find_name<'a>(
    defined: &'a [DefinedName],
    name: &str,
    scope: Option<u32>,
) -> Option<&'a DefinedName> {
    let lower = name.to_lowercase();
    let same = |n: &&DefinedName| n.name.to_lowercase() == lower && !is_builtin(&n.name);
    scope
        .and_then(|s| {
            defined
                .iter()
                .filter(same)
                .find(|n| n.local_sheet == Some(s))
        })
        .or_else(|| {
            defined
                .iter()
                .filter(same)
                .find(|n| n.local_sheet.is_none())
        })
}

/// True when a name of that spelling already exists in the workbook scope or on `sheet`.
pub fn name_taken(defined: &[DefinedName], name: &str, sheet: Option<u32>) -> bool {
    let lower = name.to_lowercase();
    defined
        .iter()
        .any(|n| n.name.to_lowercase() == lower && n.local_sheet == sheet)
}

/// `A1`-style (up to `XFD1048576`) or `R1C1`-style (`R`, `C`, `RC`, `R1`, `C1`, `R1C1`) spelling.
fn cell_like(name: &str) -> bool {
    let letters = name.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    let digits = &name[letters..];
    if (1..=3).contains(&letters)
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && column_index(&name[..letters]).is_some_and(|c| c <= MAX_COL)
        && digits
            .parse::<u64>()
            .is_ok_and(|r| (1..=MAX_ROW as u64 + 1).contains(&r))
    {
        return true;
    }
    // R1C1: R, C, RC, R<n>, C<n>, R<n>C, RC<n>, R<n>C<n>.
    let upper = name.to_ascii_uppercase();
    let b = upper.as_bytes();
    let num = |from: usize| {
        let mut i = from;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        i
    };
    match b.first() {
        Some(b'R') => {
            let i = num(1);
            match b.get(i) {
                None => true,
                Some(b'C') => num(i + 1) == b.len(),
                _ => false,
            }
        }
        Some(b'C') => num(1) == b.len(),
        _ => false,
    }
}

/// Excel's rules for a name: letters, digits, `_`, `.` and `\`; no spaces; not starting with a digit; not
/// spelled like a cell; at most 255 characters; not a built-in.
pub fn validate_name(name: &str) -> Result<(), NameError> {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return Err(name_invalid(NAME_INVALID));
    };
    let ok_first = first.is_alphabetic() || first == '_' || first == '\\';
    let ok_rest = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?');
    if !ok_first
        || !chars.all(ok_rest)
        || name.chars().count() > NAME_MAX
        || cell_like(name)
        || is_builtin(name)
    {
        return Err(name_invalid(NAME_INVALID));
    }
    Ok(())
}

/// The name the New Name dialog offers for a label next to the selection: spaces become `_`, a leading digit gets
/// a `_` in front, and a label that is still not a valid name (punctuation, cell-like) offers nothing.
pub fn suggest_name(label: &str) -> Option<String> {
    let joined = label.split_whitespace().collect::<Vec<_>>().join("_");
    let name = match joined.chars().next() {
        Some(c) if c.is_ascii_digit() => format!("_{joined}"),
        _ => joined,
    };
    validate_name(&name).ok().map(|()| name)
}

/// `$B$2:$B$13` for a rectangle: absolute, whole columns as `$B:$C`, whole rows as `$2:$5`.
pub fn absolute_ref(range: &CellRange) -> String {
    let (a, b) = (&range.start, &range.end);
    let col = |c| format!("${}", crate::address::column_label(c));
    if a.col == 0 && b.col == MAX_COL {
        return format!("${}:${}", a.row + 1, b.row + 1);
    }
    if a.row == 0 && b.row == MAX_ROW {
        return format!("{}:{}", col(a.col), col(b.col));
    }
    if a == b {
        return format!("{}${}", col(a.col), a.row + 1);
    }
    format!("{}${}:{}${}", col(a.col), a.row + 1, col(b.col), b.row + 1)
}

/// The `definedName` text for `range` on `sheet_name`: `Sheet1!$B$2:$B$13`.
pub fn range_formula(sheet_name: &str, range: &CellRange) -> String {
    format!("{}!{}", quote_sheet(sheet_name), absolute_ref(range))
}

/// Where `name` leads, as listed: a workbook name, or a sheet's own name (`scope`).
pub fn resolve_listed(
    sheets: &[String],
    defined: &[DefinedName],
    name: &str,
    scope: Option<u32>,
) -> Result<Target, NameError> {
    let entry = defined
        .iter()
        .find(|n| n.name == name && n.local_sheet == scope && !is_builtin(&n.name))
        .ok_or_else(reference_invalid)?;
    target_of_formula(sheets, &entry.formula).ok_or_else(reference_invalid)
}

/// What a Name Box entry means: a reference or defined name to go to, or a new name to define.
///
/// `active` is the sheet the selection is on. A reference names its sheet (`Inputs!B3`, `'My Sheet'!B3`) or
/// stays on `active`; a name is looked up on `active` first, then in the workbook (`Sheet!Name` looks on that
/// sheet). An entry that is neither a reference nor a valid new name is refused with Excel's message.
pub fn classify_entry(
    sheets: &[String],
    defined: &[DefinedName],
    active: u32,
    text: &str,
) -> Result<NameBoxEntry, NameError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(reference_invalid());
    }
    let (sheet, rest) = match split_qualifier(text)? {
        Some((sheet, rest)) => (
            Some(sheet_index(sheets, &sheet).ok_or_else(reference_invalid)?),
            rest,
        ),
        None => (None, text),
    };
    if let Some(range) = parse_range(rest) {
        return Ok(NameBoxEntry::Goto(Target {
            sheet: sheet.unwrap_or(active),
            range,
        }));
    }
    if let Some(found) = find_name(defined, rest, Some(sheet.unwrap_or(active))) {
        return target_of_formula(sheets, &found.formula)
            .map(NameBoxEntry::Goto)
            .ok_or_else(reference_invalid);
    }
    if sheet.is_some() {
        return Err(reference_invalid());
    }
    validate_name(text)?;
    Ok(NameBoxEntry::Define(text.to_owned()))
}

/// Go To's Reference box and `el.goTo`: like [`classify_entry`], but a new name is a bad reference.
pub fn resolve_reference(
    sheets: &[String],
    defined: &[DefinedName],
    active: u32,
    text: &str,
) -> Result<Target, NameError> {
    match classify_entry(sheets, defined, active, text) {
        Ok(NameBoxEntry::Goto(t)) => Ok(t),
        Ok(NameBoxEntry::Define(_)) => Err(reference_invalid()),
        Err(e) if e.code == "name_invalid" => Err(reference_invalid()),
        Err(e) => Err(e),
    }
}

/// The name the Name Box shows in place of `range` on `active` (#1126): a workbook name, or one scoped to
/// `active`, that is one plain area equal to `range`. A name that is hidden, a built-in other than
/// `Print_Area` / `Print_Titles`, a constant, a formula or a union never matches. Of several matches a sheet's
/// own name wins, then the first in case-insensitive alphabetical order (what Excel is believed to pick).
/// `print_area` is the active sheet's print area when the loader lifted it out of `defined` into the page
/// setup; it counts as the sheet's own `Print_Area`.
pub fn name_for_range(
    sheets: &[String],
    defined: &[DefinedName],
    active: u32,
    range: &CellRange,
    print_area: Option<&CellRange>,
) -> Option<String> {
    let lifted = print_area
        .filter(|a| *a == range)
        .map(|_| (false, "Print_Area".to_owned()));
    defined
        .iter()
        .filter(|n| n.hidden != Some(true))
        .filter(|n| n.local_sheet.is_none_or(|s| s == active))
        .filter_map(|n| Some((n, shown_name(&n.name)?)))
        .filter(|(n, _)| {
            target_of_formula(sheets, &n.formula)
                .is_some_and(|t| t.sheet == active && t.range == *range)
        })
        .map(|(n, shown)| (n.local_sheet.is_none(), shown))
        .chain(lifted)
        .min_by_key(|(workbook, shown)| (*workbook, shown.to_lowercase(), shown.clone()))
        .map(|(_, shown)| shown)
}

/// How the Name Box spells a name: as written, except the two built-ins Excel shows (`_xlnm.Print_Area`).
fn shown_name(name: &str) -> Option<String> {
    match name.strip_prefix("_xlnm.") {
        Some(b @ ("Print_Area" | "Print_Titles")) => Some(b.to_owned()),
        Some(_) => None,
        None => (!name.starts_with("_xlfn.")).then(|| name.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(n: &str, f: &str, local: Option<u32>, hidden: bool) -> DefinedName {
        DefinedName {
            name: n.into(),
            formula: f.into(),
            local_sheet: local,
            hidden: hidden.then_some(true),
            comment: None,
        }
    }

    fn sheets() -> Vec<String> {
        vec!["Inputs".into(), "My Sheet".into()]
    }

    #[test]
    fn cell_like_names_are_refused_but_beyond_the_grid_is_a_name() {
        // Catches: `A1`, `XFD1048576`, `R`, `C`, `R1C1` accepted as names (Excel reads them as cells), and the
        // opposite slip of refusing `XFE1` or `A1048577`, which are not cells and are valid names.
        for bad in [
            "A1",
            "a1",
            "XFD1048576",
            "R",
            "c",
            "RC",
            "R1",
            "C12",
            "R2C3",
            "1abc",
            "a b",
            "",
            "A-B",
        ] {
            assert!(validate_name(bad).is_err(), "{bad} must be refused");
        }
        for good in [
            "XFE1", "A1048577", "Revenue", "tax_rate", "_x", "Rate.2", "Rx", "Cat", "ROW1x",
        ] {
            assert!(validate_name(good).is_ok(), "{good} must be accepted");
        }
        assert!(validate_name(&"a".repeat(256)).is_err());
    }

    #[test]
    fn a_label_becomes_the_suggested_name_the_way_excel_spells_it() {
        // Catches: a label with spaces offered as is (the New Name dialog then refuses its own suggestion), a
        // digit-leading label offered unprefixed, and a label that can never be a name (a cell reference,
        // punctuation) offered anyway.
        assert_eq!(suggest_name("Net Sales").as_deref(), Some("Net_Sales"));
        assert_eq!(suggest_name("  Q1   total ").as_deref(), Some("Q1_total"));
        assert_eq!(suggest_name("2024 plan").as_deref(), Some("_2024_plan"));
        assert_eq!(suggest_name("A1"), None);
        assert_eq!(suggest_name("Cost (USD)"), None);
        assert_eq!(suggest_name("   "), None);
    }

    #[test]
    fn list_hides_hidden_builtin_and_non_reference_names() {
        // Catches: `_xlnm.Print_Area`, filter databases, hidden names, constants and `#REF!` names offered in
        // the Name Box (Excel lists only visible names that refer to a range), or a sheet-scoped name lost.
        let defined = vec![
            name("Revenue", "Inputs!$B$2:$B$13", None, false),
            name("_xlnm.Print_Area", "Inputs!$A$1:$C$9", Some(0), false),
            name("_xlnm._FilterDatabase", "Inputs!$A$1:$C$9", Some(0), true),
            name("Secret", "Inputs!$A$1", None, true),
            name("Rate", "0.2", None, false),
            name("Gone", "#REF!", None, false),
            name("Union", "(Inputs!$A$1,Inputs!$B$1)", None, false),
            name("Local", "'My Sheet'!$C$3", Some(1), false),
        ];
        let listed = list_names(&sheets(), &defined);
        let names: Vec<_> = listed.iter().map(|n| (n.name.as_str(), n.scope)).collect();
        assert_eq!(names, [("Revenue", None), ("Local", Some(1))]);
        assert_eq!(listed[1].target.sheet, 1);
    }

    #[test]
    fn entries_lead_where_excel_leads() {
        // Catches: a name, A1, range, `Sheet!ref` or `'My Sheet'!ref` going to the wrong place, a typo in a
        // sheet qualifier being read as a new name, and a sheet's own name losing to the workbook's.
        let defined = vec![
            name("Revenue", "Inputs!$B$2:$B$13", None, false),
            name("Total", "Inputs!$A$1", None, false),
            name("Total", "'My Sheet'!$D$4", Some(1), false),
        ];
        let go = |active, text: &str| classify_entry(&sheets(), &defined, active, text);
        let at = |sheet, a: &str| {
            NameBoxEntry::Goto(Target {
                sheet,
                range: parse_range(a).unwrap(),
            })
        };
        assert_eq!(go(0, "revenue").unwrap(), at(0, "B2:B13"));
        assert_eq!(go(1, "B2:D9").unwrap(), at(1, "B2:D9"));
        assert_eq!(go(0, "'My Sheet'!B3").unwrap(), at(1, "B3"));
        assert_eq!(go(0, "Inputs!$B$3").unwrap(), at(0, "B3"));
        assert_eq!(go(0, "Total").unwrap(), at(0, "A1"));
        assert_eq!(go(1, "Total").unwrap(), at(1, "D4"));
        assert_eq!(go(0, "'My Sheet'!Total").unwrap(), at(1, "D4"));
        assert_eq!(go(0, "B:C").unwrap(), at(0, "B1:C1048576"));
        assert_eq!(go(0, "Nope").unwrap(), NameBoxEntry::Define("Nope".into()));
        for bad in ["Inpts!B3", "Inputs!Nope", "'My Sheet!B3", "Inputs!"] {
            assert_eq!(go(0, bad).unwrap_err().code, "reference_invalid", "{bad}");
        }
        for bad in ["two words", "9lives", "R", "A-B"] {
            assert_eq!(go(0, bad).unwrap_err().code, "name_invalid", "{bad}");
        }
        assert_eq!(
            resolve_reference(&sheets(), &defined, 0, "Nope")
                .unwrap_err()
                .code,
            "reference_invalid"
        );
    }

    #[test]
    fn formulas_quote_sheets_and_keep_whole_lines_whole() {
        // Catches: a sheet name with a space or quote written unquoted (the file then fails to open in Excel),
        // and a whole-column selection saved as 1,048,576 cells instead of `$B:$C`.
        let r = |a: &str| parse_range(a).unwrap();
        assert_eq!(range_formula("Inputs", &r("B3")), "Inputs!$B$3");
        assert_eq!(
            range_formula("My Sheet", &r("B2:D9")),
            "'My Sheet'!$B$2:$D$9"
        );
        assert_eq!(range_formula("O'Neil", &r("A1")), "'O''Neil'!$A$1");
        assert_eq!(range_formula("Inputs", &r("B:C")), "Inputs!$B:$C");
        assert_eq!(range_formula("Inputs", &r("2:5")), "Inputs!$2:$5");
    }

    fn shown(defined: &[DefinedName], active: u32, range: &str) -> Option<String> {
        name_for_range(
            &sheets(),
            defined,
            active,
            &parse_range(range).unwrap(),
            None,
        )
    }

    #[test]
    fn name_box_matches_only_the_exact_one_area_range_it_can_see() {
        // Catches: a name shown for a selection that merely overlaps, for a hidden / formula / constant /
        // multi-area name, for another sheet's range, or missed for `$` or quoted-sheet spellings.
        let d = vec![
            name("Rev", "Inputs!$B$2:$B$9", None, false),
            name("Quoted", "'My Sheet'!$A$1:$B$2", None, false),
            name("Hid", "Inputs!$D$1:$D$2", None, true),
            name("Calc", "SUM(Inputs!A1:A2)", None, false),
            name("Konst", "42", None, false),
            name("Multi", "(Inputs!$F$1:$F$2,Inputs!$H$1:$H$2)", None, false),
            name("Other", "Inputs!$J$1", Some(1), false),
        ];
        assert_eq!(shown(&d, 0, "B2:B9").as_deref(), Some("Rev"));
        assert_eq!(shown(&d, 0, "B2:B10"), None);
        assert_eq!(shown(&d, 0, "B3:B9"), None);
        assert_eq!(
            shown(&d, 1, "B2:B9"),
            None,
            "Rev points at Inputs, not My Sheet"
        );
        assert_eq!(shown(&d, 1, "A1:B2").as_deref(), Some("Quoted"));
        for r in ["D1:D2", "A1:A2", "F1:F2", "H1:H2", "F1:H2"] {
            assert_eq!(shown(&d, 0, r), None, "{r}");
        }
        assert_eq!(shown(&d, 0, "J1"), None, "a name scoped to another sheet");
    }

    #[test]
    fn name_box_prefers_the_sheets_own_name_then_alphabetical() {
        // Catches: a workbook name beating the active sheet's own name, and an order that follows the file
        // (or ASCII case) instead of case-insensitive alphabetical.
        let d = vec![
            name("zeta", "Inputs!$A$1", None, false),
            name("Beta", "Inputs!$A$1", None, false),
            name("alpha", "Inputs!$A$1", None, false),
            name("Zed", "Inputs!$A$1", Some(0), false),
        ];
        assert_eq!(shown(&d, 0, "A1").as_deref(), Some("Zed"));
        assert_eq!(shown(&d[..3], 0, "A1").as_deref(), Some("alpha"));
    }

    #[test]
    fn name_box_shows_print_area_but_not_other_built_ins() {
        // Catches: Print_Area listed under its file spelling `_xlnm.Print_Area`, and `_FilterDatabase` leaking.
        let d = vec![
            name("_xlnm.Print_Area", "Inputs!$A$1:$C$3", Some(0), false),
            name("_xlnm._FilterDatabase", "Inputs!$E$1:$F$3", Some(0), false),
        ];
        assert_eq!(shown(&d, 0, "A1:C3").as_deref(), Some("Print_Area"));
        assert_eq!(shown(&d, 0, "E1:F3"), None);
        // The workbook loader lifts Print_Area out of the names into the page setup.
        let lifted = parse_range("H1:I2").unwrap();
        let at =
            |r: &str| name_for_range(&sheets(), &[], 0, &parse_range(r).unwrap(), Some(&lifted));
        assert_eq!(at("H1:I2").as_deref(), Some("Print_Area"));
        assert_eq!(at("H1:I3"), None);
    }
}
