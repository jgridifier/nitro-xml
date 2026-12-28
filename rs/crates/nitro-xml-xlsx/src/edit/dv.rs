// SPDX-License-Identifier: MIT
//! Data Validation editor commands: `setDataValidation`, `clearDataValidation` and the read behind
//! `getDataValidation`. Every argument is checked and a refusal names what was wrong; each command is one undo step.
//!
//! A rule saves as `<dataValidations>` regenerated from the model (see `write::worksheet`), so the model is what
//! these commands change. No cell is ever covered by two rules: a new rule trims or splits the rules it overlaps.
//! Rules Excel keeps in `extLst` (x14, a list sourced from another sheet) stay there until a command changes one: then
//! all of the sheet's rules are saved in its own `<dataValidations>`, which every Excel since 2010 reads.
//!
//! The in-cell dropdown flag is Excel's `showDropDown` inverted: `showDropDown="1"` HIDES the arrow. The spec's
//! `inCellDropdown` is the plain meaning (true shows the arrow); the writer applies the inversion.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Map, Value};

use crate::address::format_range;
use crate::cf::edit::parse_sqref_strict;
use crate::model::{CellAddress, CellRange, DataValidation};

use super::cells::host_mut;
use super::cf_journal::{map_validation, offset, rebased};
use super::filter::{opt_bool_opt, opt_str, req_u32};
use super::host::XlsxHost;

const KINDS: [&str; 8] = [
    "any",
    "whole",
    "decimal",
    "list",
    "date",
    "time",
    "textLength",
    "custom",
];
const OPERATORS: [&str; 8] = [
    "between",
    "notBetween",
    "equal",
    "notEqual",
    "greaterThan",
    "lessThan",
    "greaterThanOrEqual",
    "lessThanOrEqual",
];
const KEYS: [&str; 14] = [
    "type",
    "operator",
    "formula1",
    "formula2",
    "allowBlank",
    "inCellDropdown",
    "showInputMessage",
    "promptTitle",
    "prompt",
    "showErrorMessage",
    "errorStyle",
    "errorTitle",
    "error",
    "ranges",
];
/// Excel's own limits: an inline list is 255 characters, titles 32, messages 255.
const LIST_MAX: usize = 255;
const TITLE_MAX: usize = 32;
const MESSAGE_MAX: usize = 255;

fn refuse(m: impl AsRef<str>) -> EditError {
    EditError::refused("validation_refused", m.as_ref())
}

fn text_of(v: &Value, key: &str, max: usize) -> Result<Option<String>, EditError> {
    match opt_str(v, key)? {
        None | Some("") => Ok(None),
        Some(s) if s.chars().count() > max => {
            Err(refuse(format!("`{key}` is longer than {max} characters.")))
        }
        Some(s) => Ok(Some(s.to_owned())),
    }
}

/// One bound as formula text: a leading `=` is dropped, a date as `YYYY-MM-DD` and a time as `HH:MM[:SS]` become serials.
fn bound_text(kind: &str, key: &str, raw: &str, date1904: bool) -> Result<String, EditError> {
    let t = raw.trim();
    let t = t.strip_prefix('=').unwrap_or(t).trim();
    if t.is_empty() {
        return Err(refuse(format!("`{key}` is empty.")));
    }
    let t = match kind {
        "date" => match crate::dates::iso_to_serial(t, date1904) {
            Some(n) if t.len() == 10 && t.as_bytes()[4] == b'-' => format!("{n}"),
            _ => t.to_owned(),
        },
        "time" => match clock_fraction(t) {
            Some(n) => format!("{n}"),
            None => t.to_owned(),
        },
        _ => t.to_owned(),
    };
    crate::formula::parse_formula(&t)
        .map_err(|e| refuse(format!("`{t}` is not a valid formula: {e}")))?;
    Ok(t)
}

fn clock_fraction(t: &str) -> Option<f64> {
    let parts: Vec<&str> = t.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let n: Vec<u32> = parts
        .iter()
        .map(|p| {
            (p.len() <= 2 && !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
                .then(|| p.parse().ok())
                .flatten()
        })
        .collect::<Option<_>>()?;
    let (h, m, s) = (n[0], n[1], n.get(2).copied().unwrap_or(0));
    (h < 24 && m < 60 && s < 60).then(|| (h * 3600 + m * 60 + s) as f64 / 86_400.0)
}

fn literal(text: &str) -> Option<f64> {
    text.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// The rule a spec describes, with no ranges yet. Refuses anything the spec does not define.
fn parse_spec(spec: &Value, date1904: bool) -> Result<DataValidation, EditError> {
    let obj = spec
        .as_object()
        .ok_or_else(|| refuse("`spec` must be an object."))?;
    if let Some(k) = obj.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(refuse(format!("`spec.{k}` is not a validation setting.")));
    }
    let kind = opt_str(spec, "type")?.ok_or_else(|| refuse("`spec.type` is required."))?;
    if !KINDS.contains(&kind) {
        return Err(refuse(format!(
            "`spec.type` must be one of {}.",
            KINDS.join(", ")
        )));
    }
    let operator = opt_str(spec, "operator")?;
    if let Some(op) = operator {
        if !OPERATORS.contains(&op) {
            return Err(refuse(format!(
                "`spec.operator` must be one of {}.",
                OPERATORS.join(", ")
            )));
        }
        if matches!(kind, "list" | "custom" | "any") {
            return Err(refuse(format!("`{kind}` has no operator.")));
        }
    }
    let op = operator.unwrap_or("between");
    let two = matches!(op, "between" | "notBetween") && !matches!(kind, "list" | "custom");
    let f1 = opt_str(spec, "formula1")?;
    let f2 = opt_str(spec, "formula2")?;
    if kind == "any" && (f1.is_some() || f2.is_some()) {
        return Err(refuse("An any-value rule has no values."));
    }
    let f1 = match (kind, f1) {
        ("any", _) => "",
        (_, Some(f)) => f,
        (_, None) => return Err(refuse("`spec.formula1` is required.")),
    };
    let (formula1, formula2) = if kind == "any" {
        (String::new(), None)
    } else if kind == "list" {
        if f2.is_some() {
            return Err(refuse("A list rule has one source."));
        }
        (list_source(f1)?, None)
    } else if kind == "custom" {
        if f2.is_some() {
            return Err(refuse("A custom rule has one formula."));
        }
        (bound_text(kind, "formula1", f1, date1904)?, None)
    } else {
        let a = bound_text(kind, "formula1", f1, date1904)?;
        let b = match (two, f2) {
            (true, Some(f2)) => Some(bound_text(kind, "formula2", f2, date1904)?),
            (true, None) => return Err(refuse(format!("`spec.formula2` is required for `{op}`."))),
            (false, Some(_)) => {
                return Err(refuse(format!("`{op}` takes one value, not two.")));
            }
            (false, None) => None,
        };
        if matches!(kind, "whole" | "textLength") {
            for (key, v) in [("formula1", Some(&a)), ("formula2", b.as_ref())] {
                if let Some(n) = v.and_then(|t| literal(t)) {
                    if n.fract() != 0.0 {
                        return Err(refuse(format!("`{key}` must be a whole number.")));
                    }
                    if kind == "textLength" && n < 0.0 {
                        return Err(refuse(format!("`{key}` must not be negative.")));
                    }
                }
            }
        }
        if two {
            if let (Some(lo), Some(hi)) = (literal(&a), b.as_deref().and_then(literal)) {
                if lo > hi {
                    return Err(refuse("The minimum is greater than the maximum."));
                }
            }
        }
        (a, b)
    };
    let style = opt_str(spec, "errorStyle")?;
    if let Some(s) = style {
        if !matches!(s, "stop" | "warning" | "information") {
            return Err(refuse(
                "`spec.errorStyle` must be stop, warning or information.",
            ));
        }
    }
    let arrow = opt_bool_opt(spec, "inCellDropdown")?;
    if arrow.is_some() && kind != "list" {
        return Err(refuse("`spec.inCellDropdown` applies to a list rule only."));
    }
    let prompt_title = text_of(spec, "promptTitle", TITLE_MAX)?;
    let prompt = text_of(spec, "prompt", MESSAGE_MAX)?;
    let error_title = text_of(spec, "errorTitle", TITLE_MAX)?;
    let error = text_of(spec, "error", MESSAGE_MAX)?;
    Ok(DataValidation {
        ranges: Vec::new(),
        validation_type: if kind == "any" { "none" } else { kind }.to_owned(),
        // Parsed model: `Some(false)` hides the arrow (file `showDropDown="1"`).
        show_drop_down: (kind == "list").then(|| arrow.unwrap_or(true)),
        operator: (!matches!(kind, "list" | "custom" | "any")).then(|| op.to_owned()),
        allow_blank: opt_bool_opt(spec, "allowBlank")?.unwrap_or(true),
        show_input_message: opt_bool_opt(spec, "showInputMessage")?.unwrap_or(true),
        show_error_message: opt_bool_opt(spec, "showErrorMessage")?.unwrap_or(true),
        error_style: style.filter(|s| *s != "stop").map(str::to_owned),
        error_title,
        error,
        prompt_title,
        prompt,
        formula1: (kind != "any").then_some(formula1),
        formula2,
        from_ext: false,
    })
}

/// A list source: items typed in (`a,b,c`, at most 255 characters) or a reference, name or formula.
fn list_source(raw: &str) -> Result<String, EditError> {
    let t = raw.trim();
    if let Some(inner) = t.strip_prefix('"') {
        let inner = inner.strip_suffix('"').unwrap_or(inner);
        let items = inner.replace("\"\"", "\"");
        if items.chars().count() > LIST_MAX {
            return Err(refuse(format!(
                "A typed list is limited to {LIST_MAX} characters."
            )));
        }
        if items.split(',').all(|i| i.trim().is_empty()) {
            return Err(refuse("The list is empty."));
        }
        return Ok(format!("\"{inner}\""));
    }
    let t = t.strip_prefix('=').unwrap_or(t).trim();
    if t.is_empty() {
        return Err(refuse("The list source is empty."));
    }
    crate::formula::parse_formula(t)
        .map_err(|e| refuse(format!("`{t}` is not a valid list source: {e}")))?;
    Ok(t.to_owned())
}

fn intersects(a: &CellRange, b: &CellRange) -> bool {
    a.start.row <= b.end.row
        && b.start.row <= a.end.row
        && a.start.col <= b.end.col
        && b.start.col <= a.end.col
}

/// `a` without the cells of `b`: up to four rectangles.
fn subtract(a: &CellRange, b: &CellRange) -> Vec<CellRange> {
    if !intersects(a, b) {
        return vec![a.clone()];
    }
    let at = |row, col| CellAddress { row, col };
    let mut out = Vec::new();
    if a.start.row < b.start.row {
        out.push(CellRange {
            start: a.start,
            end: at(b.start.row - 1, a.end.col),
        });
    }
    if a.end.row > b.end.row {
        out.push(CellRange {
            start: at(b.end.row + 1, a.start.col),
            end: a.end,
        });
    }
    let top = a.start.row.max(b.start.row);
    let bottom = a.end.row.min(b.end.row);
    if a.start.col < b.start.col {
        out.push(CellRange {
            start: at(top, a.start.col),
            end: at(bottom, b.start.col - 1),
        });
    }
    if a.end.col > b.end.col {
        out.push(CellRange {
            start: at(top, b.end.col + 1),
            end: at(bottom, a.end.col),
        });
    }
    out
}

/// `ranges` with no cell listed twice (a later range gives up what an earlier one already names).
fn disjoint(ranges: Vec<CellRange>) -> Vec<CellRange> {
    let mut out: Vec<CellRange> = Vec::with_capacity(ranges.len());
    for r in ranges {
        let pieces = out.iter().fold(vec![r], |p, seen| {
            p.iter().flat_map(|x| subtract(x, seen)).collect()
        });
        out.extend(pieces);
    }
    out
}

/// The sheet's rules with `cover` taken out of every one of them; a rule left with no cells goes.
pub(super) fn without(rules: &[DataValidation], cover: &[CellRange]) -> Vec<DataValidation> {
    let mut out = Vec::with_capacity(rules.len());
    let mut ext = false;
    for rule in rules {
        let touched = rule
            .ranges
            .iter()
            .any(|r| cover.iter().any(|c| intersects(r, c)));
        if !touched {
            out.push(rule.clone());
            continue;
        }
        ext |= rule.from_ext;
        let mut next = rule.clone();
        next.ranges = rule
            .ranges
            .iter()
            .flat_map(|r| {
                cover.iter().fold(vec![r.clone()], |pieces, c| {
                    pieces.iter().flat_map(|p| subtract(p, c)).collect()
                })
            })
            .collect();
        if !next.ranges.is_empty() {
            // The formulas are written for the first cell of the area: they are read again at the new one.
            let by = offset(&rule.ranges, &next.ranges);
            out.push(map_validation(&next, &|f| rebased(f, by)));
        }
    }
    if ext {
        // Excel reads these just as well from the sheet's own list, which is where an edited rule is saved.
        for rule in &mut out {
            rule.from_ext = false;
        }
    }
    out
}

pub(super) fn commit(
    h: &mut XlsxHost,
    sheet: u32,
    rules: Vec<DataValidation>,
) -> Result<(), EditError> {
    let id = h.sheet(sheet).map_err(refuse)?.sheet_id;
    h.sheet_mut(sheet).map_err(refuse)?.data_validations = rules;
    h.dv_authored.insert(id);
    h.dirty_sheets.insert(sheet);
    Ok(())
}

/// A paste: the cells of `dest` get exactly the rules in `copies` (ranges already placed on the sheet), and none
/// of the rules that covered them before.
pub(super) fn replace_validations(
    h: &mut XlsxHost,
    sheet: u32,
    dest: &CellRange,
    copies: Vec<DataValidation>,
) -> Result<(), EditError> {
    let mut rules = without(
        &h.sheet(sheet).map_err(refuse)?.data_validations,
        std::slice::from_ref(dest),
    );
    rules.extend(copies);
    commit(h, sheet, rules)
}

/// `setDataValidation`: the cells of `sqref` get exactly `spec`.
pub fn set_validation(
    h: &mut XlsxHost,
    sheet: u32,
    sqref: &str,
    spec: &Value,
) -> Result<(), EditError> {
    let ranges = disjoint(parse_sqref_strict(sqref).map_err(refuse)?);
    let mut rule = parse_spec(spec, h.workbook.date1904)?;
    // Excel keeps an any-value rule only for the message it carries; with none, it is no rule at all.
    if rule.validation_type == "none"
        && [
            &rule.prompt_title,
            &rule.prompt,
            &rule.error_title,
            &rule.error,
        ]
        .iter()
        .all(|t| t.is_none())
    {
        return clear_validation(h, sheet, sqref);
    }
    let mut rules = without(&h.sheet(sheet).map_err(refuse)?.data_validations, &ranges);
    rule.ranges = ranges;
    rules.push(rule);
    commit(h, sheet, rules)
}

/// `clearDataValidation`: no cell of `sqref` is validated afterwards.
pub fn clear_validation(h: &mut XlsxHost, sheet: u32, sqref: &str) -> Result<(), EditError> {
    let ranges = parse_sqref_strict(sqref).map_err(refuse)?;
    let rules = without(&h.sheet(sheet).map_err(refuse)?.data_validations, &ranges);
    commit(h, sheet, rules)
}

/// The rule covering a cell as the editor shows it (`getDataValidation`): `{"rule": null}` when there is none.
pub fn get_json(host: &XlsxHost, sheet: u32, row: u32, col: u32) -> Result<Value, EditError> {
    let sh = host.sheet(sheet).map_err(refuse)?;
    let Some(rule) = crate::validation::rule_at(sh, row, col) else {
        return Ok(json!({ "rule": Value::Null }));
    };
    let mut m = Map::new();
    m.insert(
        "type".into(),
        json!(if rule.validation_type == "none" {
            "any"
        } else {
            rule.validation_type.as_str()
        }),
    );
    m.insert(
        "operator".into(),
        json!(rule.operator.as_deref().unwrap_or("between")),
    );
    m.insert("formula1".into(), json!(rule.formula1));
    m.insert("formula2".into(), json!(rule.formula2));
    m.insert("allowBlank".into(), json!(rule.allow_blank));
    m.insert(
        "inCellDropdown".into(),
        json!(rule.show_drop_down != Some(false)),
    );
    m.insert("showInputMessage".into(), json!(rule.show_input_message));
    m.insert("promptTitle".into(), json!(rule.prompt_title));
    m.insert("prompt".into(), json!(rule.prompt));
    m.insert("showErrorMessage".into(), json!(rule.show_error_message));
    m.insert(
        "errorStyle".into(),
        json!(rule.error_style.as_deref().unwrap_or("stop")),
    );
    m.insert("errorTitle".into(), json!(rule.error_title));
    m.insert("error".into(), json!(rule.error));
    m.insert(
        "sqref".into(),
        json!(rule
            .ranges
            .iter()
            .map(format_range)
            .collect::<Vec<_>>()
            .join(" ")),
    );
    m.insert("editable".into(), json!(true));
    Ok(json!({ "rule": Value::Object(m) }))
}

/// `<dataValidations>` for the rules saved in the main part (rules read from `extLst` stay there); empty for none.
pub fn validations_xml(rules: &[DataValidation]) -> String {
    use crate::write::xml_out::{escape_attr, escape_text};
    let own: Vec<&DataValidation> = rules
        .iter()
        .filter(|r| !r.from_ext && !r.ranges.is_empty())
        .collect();
    if own.is_empty() {
        return String::new();
    }
    let mut out = format!("<dataValidations count=\"{}\">", own.len());
    for r in own {
        out.push_str("<dataValidation");
        if r.validation_type != "none" {
            out.push_str(&format!(" type=\"{}\"", escape_attr(&r.validation_type)));
        }
        if let Some(s) = r.error_style.as_deref() {
            out.push_str(&format!(" errorStyle=\"{}\"", escape_attr(s)));
        }
        if let Some(o) = r.operator.as_deref().filter(|o| *o != "between") {
            out.push_str(&format!(" operator=\"{}\"", escape_attr(o)));
        }
        if r.allow_blank {
            out.push_str(" allowBlank=\"1\"");
        }
        // The flag is inverted in the file: "1" hides the arrow.
        if r.show_drop_down == Some(false) {
            out.push_str(" showDropDown=\"1\"");
        }
        if r.show_input_message {
            out.push_str(" showInputMessage=\"1\"");
        }
        if r.show_error_message {
            out.push_str(" showErrorMessage=\"1\"");
        }
        for (name, v) in [
            ("errorTitle", &r.error_title),
            ("error", &r.error),
            ("promptTitle", &r.prompt_title),
            ("prompt", &r.prompt),
        ] {
            if let Some(t) = v {
                out.push_str(&format!(" {name}=\"{}\"", escape_attr(t)));
            }
        }
        let sqref = r
            .ranges
            .iter()
            .map(format_range)
            .collect::<Vec<_>>()
            .join(" ");
        out.push_str(&format!(" sqref=\"{sqref}\">"));
        if let Some(f) = &r.formula1 {
            out.push_str(&format!("<formula1>{}</formula1>", escape_text(f)));
        }
        if let Some(f) = &r.formula2 {
            out.push_str(&format!("<formula2>{}</formula2>", escape_text(f)));
        }
        out.push_str("</dataValidation>");
    }
    out.push_str("</dataValidations>");
    out
}

pub fn register_dv_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setDataValidation", "setDataValidation").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let sqref = super::cf_commands::req_str(args, "sqref")?;
            let spec = args
                .get("spec")
                .filter(|v| !v.is_null())
                .ok_or_else(|| refuse("`spec` is required."))?;
            set_validation(h, sheet, sqref, spec)?;
            Ok(ChangeSet::new(ChangeKind::Format, "setDataValidation").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("clearDataValidation", "clearDataValidation").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            clear_validation(h, sheet, super::cf_commands::req_str(args, "sqref")?)?;
            Ok(ChangeSet::new(ChangeKind::Format, "clearDataValidation").with_sheet(sheet))
        }),
    );
}
