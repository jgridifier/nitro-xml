// SPDX-License-Identifier: MIT
//! Data-validation rules (#777): which rule covers a cell, the items of a list rule, and whether
//! typed text satisfies it. The rules themselves are parsed into [`DataValidation`] and the part is
//! carried verbatim on save, so nothing here writes.
//!
//! Anything that cannot be evaluated (a custom formula, a list source built from a function, a
//! bound that is a formula) is treated as satisfied: the editor never blocks on what it cannot check.

use serde_json::{json, Value};

use crate::address::parse_range;
use crate::edit::XlsxHost;
use crate::model::{ActiveWorksheet, CellRange, DataValidation, DumpCellValue};
use crate::numfmt::{parse_cell_input, CellValue, FormatOptions};
use crate::sheet_access::CellIndex;
use crate::view::cell_view::{cell_view, CellViewOptions};
use crate::view::sheets_ref::AllSheetsRef;

/// Largest list the dropdown is built from; `truncated` tells the caller when a source was longer.
pub const MAX_LIST_ITEMS: usize = 5_000;

/// Excel's wording when a rule has no `error` text.
pub const DEFAULT_ERROR: &str =
    "This value doesn't match the data validation restrictions defined for this cell.";
/// Excel's alert caption when a rule has no `errorTitle`.
pub const DEFAULT_TITLE: &str = "Microsoft Excel";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertStyle {
    Stop,
    Warning,
    Information,
}

impl AlertStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            AlertStyle::Stop => "stop",
            AlertStyle::Warning => "warning",
            AlertStyle::Information => "information",
        }
    }

    fn of(rule: &DataValidation) -> Self {
        match rule.error_style.as_deref() {
            Some("warning") => AlertStyle::Warning,
            Some("information") => AlertStyle::Information,
            _ => AlertStyle::Stop,
        }
    }
}

/// The alert Excel shows for a value the rule refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub style: AlertStyle,
    pub title: String,
    pub message: String,
}

impl Violation {
    pub fn to_json(&self) -> Value {
        json!({ "style": self.style.as_str(), "title": self.title, "message": self.message })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Valid,
    Invalid(Violation),
}

/// The rule whose `sqref` covers the cell (the first, as Excel does not allow overlap).
pub fn rule_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<&DataValidation> {
    sheet.data_validations.iter().find(|rule| {
        rule.ranges.iter().any(|r| {
            row >= r.start.row && row <= r.end.row && col >= r.start.col && col <= r.end.col
        })
    })
}

struct ListItems {
    items: Vec<String>,
    /// Inline `"a,b"` lists compare case-sensitively; range sources do not.
    case_sensitive: bool,
    truncated: bool,
}

fn unquote_sheet(raw: &str) -> String {
    let raw = raw.trim();
    if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        raw[1..raw.len() - 1].replace("''", "'")
    } else {
        raw.to_owned()
    }
}

/// `Sheet2!$A$1:$A$5`, `'My sheet'!A1` or an unqualified reference on `current`.
fn resolve_ref(host: &XlsxHost, current: u32, text: &str) -> Option<(u32, CellRange)> {
    let text = text.trim().trim_start_matches('=').trim();
    let (sheet, part) = match text.rfind('!') {
        Some(bang) => {
            let name = unquote_sheet(&text[..bang]);
            let at = host
                .sheets
                .iter()
                .position(|s| s.name.eq_ignore_ascii_case(&name))?;
            (at as u32, &text[bang + 1..])
        }
        None => (current, text),
    };
    let range = parse_range(&part.replace('$', ""))?;
    Some((sheet, range))
}

/// A defined name's formula, preferring the name local to `sheet` over a workbook-wide one.
fn defined_name_formula<'a>(host: &'a XlsxHost, sheet: u32, name: &str) -> Option<&'a str> {
    let by = |local: Option<u32>| {
        host.workbook
            .defined_names
            .iter()
            .find(|n| n.local_sheet == local && n.name.eq_ignore_ascii_case(name))
            .map(|n| n.formula.as_str())
    };
    by(Some(sheet)).or_else(|| by(None))
}

/// Follows a source through at most a few defined names to a range.
fn resolve_source(host: &XlsxHost, sheet: u32, source: &str) -> Option<(u32, CellRange)> {
    let mut text = source.trim().trim_start_matches('=').trim().to_owned();
    for _ in 0..4 {
        if let Some(found) = resolve_ref(host, sheet, &text) {
            return Some(found);
        }
        let next = defined_name_formula(host, sheet, &text)?;
        text = next.trim().trim_start_matches('=').trim().to_owned();
    }
    None
}

fn displayed(host: &XlsxHost, sheet_index: u32, index: &CellIndex, row: u32, col: u32) -> String {
    let sheet = &host.sheets[sheet_index as usize];
    let opts = CellViewOptions {
        sheet_index: Some(sheet_index as usize),
        all_sheets: Some(AllSheetsRef::Dense(&host.sheets)),
        ..CellViewOptions::default()
    };
    cell_view(&host.workbook, sheet, index, row, col, opts).text
}

/// Items of a list rule, or `None` when the source cannot be resolved here.
fn list_items(host: &XlsxHost, sheet: u32, rule: &DataValidation) -> Option<ListItems> {
    let source = rule.formula1.as_deref()?.trim();
    let source = source.strip_prefix('=').unwrap_or(source).trim();
    if let Some(inner) = source.strip_prefix('"') {
        let inner = inner
            .strip_suffix('"')
            .unwrap_or(inner)
            .replace("\"\"", "\"");
        let items = inner
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        return Some(ListItems {
            items,
            case_sensitive: true,
            truncated: false,
        });
    }
    let (at, range) = resolve_source(host, sheet, source)?;
    let index = CellIndex::build(host.sheets.get(at as usize)?);
    let mut items = Vec::new();
    let mut truncated = false;
    'outer: for row in range.start.row..=range.end.row {
        for col in range.start.col..=range.end.col {
            if items.len() >= MAX_LIST_ITEMS {
                truncated = true;
                break 'outer;
            }
            let text = displayed(host, at, &index, row, col);
            if !text.is_empty() {
                items.push(text);
            }
        }
    }
    Some(ListItems {
        items,
        case_sensitive: false,
        truncated,
    })
}

/// Serial of today, in the workbook's date system.
fn today_serial(date1904: bool) -> f64 {
    let days = crate::clock::unix_secs().div_euclid(86_400) as f64;
    days + 25_569.0 - if date1904 { 1_462.0 } else { 0.0 }
}

/// A bound as a number: a literal, `TODAY()`, or a single cell holding a number. `None` otherwise.
fn bound(host: &XlsxHost, sheet: u32, formula: Option<&str>) -> Option<f64> {
    let f = formula?.trim();
    let f = f.strip_prefix('=').unwrap_or(f).trim();
    if let Ok(n) = f.parse::<f64>() {
        return n.is_finite().then_some(n);
    }
    if f.eq_ignore_ascii_case("TODAY()") {
        return Some(today_serial(host.workbook.date1904));
    }
    let (at, range) = resolve_source(host, sheet, f)?;
    if range.start != range.end {
        return None;
    }
    let sh = host.sheets.get(at as usize)?;
    let cell = CellIndex::build(sh).get(sh, range.start.row, range.start.col)?;
    if cell.formula.is_some() {
        return None;
    }
    match &cell.value {
        DumpCellValue::Number(n) => Some(*n),
        DumpCellValue::NumberRaw(s) => s.parse().ok(),
        _ => None,
    }
}

fn compare(op: &str, v: f64, lo: f64, hi: Option<f64>) -> Option<bool> {
    Some(match op {
        "between" | "notBetween" => {
            let hi = hi?;
            let (a, b) = if lo <= hi { (lo, hi) } else { (hi, lo) };
            let inside = v >= a && v <= b;
            inside == (op == "between")
        }
        "equal" => v == lo,
        "notEqual" => v != lo,
        "greaterThan" => v > lo,
        "lessThan" => v < lo,
        "greaterThanOrEqual" => v >= lo,
        "lessThanOrEqual" => v <= lo,
        _ => return None,
    })
}

/// Whether `text` satisfies `rule` for the cell on `sheet`. `true` for anything not evaluable.
fn satisfies(host: &XlsxHost, sheet: u32, rule: &DataValidation, text: &str) -> bool {
    let kind = rule.validation_type.as_str();
    if !matches!(
        kind,
        "list" | "whole" | "decimal" | "date" | "time" | "textLength"
    ) {
        return true;
    }
    if kind == "list" {
        let Some(list) = list_items(host, sheet, rule) else {
            return true;
        };
        let typed = text.trim();
        return list.items.iter().any(|item| {
            if list.case_sensitive {
                item == typed
            } else {
                item.to_lowercase() == typed.to_lowercase()
            }
        });
    }
    let op = rule.operator.as_deref().unwrap_or("between");
    let Some(lo) = bound(host, sheet, rule.formula1.as_deref()) else {
        return true;
    };
    let hi = bound(host, sheet, rule.formula2.as_deref());
    if matches!(op, "between" | "notBetween") && hi.is_none() {
        return true;
    }
    let value = if kind == "textLength" {
        text.chars().count() as f64
    } else {
        let parsed = parse_cell_input(
            text,
            &FormatOptions {
                date1904: host.workbook.date1904,
                ..FormatOptions::default()
            },
        );
        match parsed.value {
            CellValue::Number(n) => n,
            _ => return false,
        }
    };
    if kind == "whole" && value.fract() != 0.0 {
        return false;
    }
    if kind == "date" && value < 0.0 {
        return false;
    }
    compare(op, value, lo, hi).unwrap_or(true)
}

/// Checks `text`, as typed into the cell, against the rule covering it. Clearing a cell, a formula
/// (its result is not known yet) and a rule that does not show an error message are never refused.
pub fn validate(host: &XlsxHost, sheet: u32, row: u32, col: u32, text: &str) -> Verdict {
    let Some(sh) = host.sheets.get(sheet as usize) else {
        return Verdict::Valid;
    };
    let Some(rule) = rule_at(sh, row, col) else {
        return Verdict::Valid;
    };
    if !rule.show_error_message || text.is_empty() || text.starts_with('=') {
        return Verdict::Valid;
    }
    if text.trim().is_empty() && rule.allow_blank {
        return Verdict::Valid;
    }
    if satisfies(host, sheet, rule, text) {
        return Verdict::Valid;
    }
    Verdict::Invalid(Violation {
        style: AlertStyle::of(rule),
        title: rule
            .error_title
            .clone()
            .unwrap_or_else(|| DEFAULT_TITLE.to_owned()),
        message: rule
            .error
            .clone()
            .unwrap_or_else(|| DEFAULT_ERROR.to_owned()),
    })
}

/// The rule as the host sees it in the `nitro-validation` event.
pub fn rule_json(rule: &DataValidation) -> Value {
    json!({
        "type": rule.validation_type,
        "operator": rule.operator.as_deref().unwrap_or("between"),
        "formula1": rule.formula1,
        "formula2": rule.formula2,
        "allowBlank": rule.allow_blank,
        "errorStyle": AlertStyle::of(rule).as_str(),
    })
}

/// [`rule_json`] of the rule covering the cell.
pub fn rule_json_at(host: &XlsxHost, sheet: u32, row: u32, col: u32) -> Option<Value> {
    rule_at(host.sheets.get(sheet as usize)?, row, col).map(rule_json)
}

/// What the loader needs for the active cell: the arrow, the list items and the input message.
/// `None` when no rule covers the cell or the rule has nothing to show.
pub fn rule_info(host: &XlsxHost, sheet: u32, row: u32, col: u32) -> Option<Value> {
    let sh = host.sheets.get(sheet as usize)?;
    let rule = rule_at(sh, row, col)?;
    let mut m = serde_json::Map::new();
    m.insert("type".into(), json!(rule.validation_type));
    m.insert("rule".into(), rule_json(rule));
    if rule.validation_type == "list" {
        // OOXML `showDropDown="1"` hides the arrow; the parsed flag is already inverted.
        let arrow = rule.show_drop_down != Some(false);
        match list_items(host, sheet, rule) {
            Some(list) if arrow => {
                m.insert("arrow".into(), json!(true));
                m.insert("items".into(), json!(list.items));
                m.insert("truncated".into(), json!(list.truncated));
            }
            _ => {
                m.insert("arrow".into(), json!(false));
            }
        }
    }
    if rule.show_input_message {
        if let Some(prompt) = rule.prompt.as_deref().filter(|p| !p.is_empty()) {
            m.insert("prompt".into(), json!(prompt));
            m.insert("promptTitle".into(), json!(rule.prompt_title));
        }
    }
    let has_arrow = m.get("arrow") == Some(&json!(true));
    if !has_arrow && !m.contains_key("prompt") {
        return None;
    }
    Some(Value::Object(m))
}
