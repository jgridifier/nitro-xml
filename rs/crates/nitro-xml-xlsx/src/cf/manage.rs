// SPDX-License-Identifier: MIT
//! Manage Rules: the list a rule manager shows (`listCfRules`) and the checks that turn a manager
//! action into a [`CfOp`] (`updateCfRule`, `deleteCfRule`, `moveCfRule`, `setCfRuleRange`).
//!
//! Nothing here changes the sheet: an action is planned against the model as it is, refused with a
//! reason when it cannot be done, and otherwise returned as the op the host records and saves.

use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::small_sort::SmallSort;
use serde_json::{json, Value};

use crate::edit::XlsxHost;
use crate::model::{CellRange, Color, ConditionalFormat, ConditionalRule, DifferentialStyle, Fill};
use crate::view::colors::resolve_color;

use super::author::{preset, sqref_of, CfOp, Highlight, PRESET_IDS, STYLE_KEEP};
use super::edit::{meta_of, parse_sqref_strict, set_stop, style_mut, style_of, RuleSpec};

const CELL_IS: &[&str] = &[
    "between",
    "notBetween",
    "equal",
    "notEqual",
    "greaterThan",
    "lessThan",
    "greaterThanOrEqual",
    "lessThanOrEqual",
];

/// The formats a rule can be given by name, and what each looks like in a dialog.
const STYLE_NAMES: &[&str] = &["light-red", "yellow", "green", "red-fill", "red-text"];

fn refuse(code: &'static str, message: impl AsRef<str>) -> EditError {
    EditError::refused(code, message.as_ref())
}

/// `uid.rule` as [`list_json`] writes it.
pub fn parse_id(id: &str) -> Result<(u32, usize), EditError> {
    let bad = || {
        refuse(
            "bad_argument",
            "`id` must name a rule, as listCfRules returns it.",
        )
    };
    let (u, r) = id.split_once('.').ok_or_else(bad)?;
    Ok((
        u.parse::<u32>().map_err(|_| bad())?,
        r.parse::<usize>().map_err(|_| bad())?,
    ))
}

fn find(
    blocks: &[ConditionalFormat],
    id: (u32, usize),
) -> Result<(&ConditionalFormat, &ConditionalRule), EditError> {
    blocks
        .iter()
        .find(|b| b.uid == id.0)
        .and_then(|b| b.rules.get(id.1).map(|r| (b, r)))
        .ok_or_else(|| {
            refuse(
                "cf_rule_missing",
                "That conditional-format rule no longer exists.",
            )
        })
}

/// A data bar that came with Excel 2010 extension data: its settings live outside the rule, so the
/// rule cannot be rewritten, removed or moved to other cells without leaving that data behind.
fn is_extended(rule: &ConditionalRule) -> bool {
    matches!(
        rule,
        ConditionalRule::DataBar {
            extension_id: Some(_),
            ..
        }
    )
}

fn locked(rule: &ConditionalRule) -> Result<(), EditError> {
    if is_extended(rule) {
        return Err(refuse(
            "cf_extended_rule",
            "This data bar uses Excel 2010 options that this editor cannot rewrite yet. Change it in Excel.",
        ));
    }
    Ok(())
}

fn kind_of(rule: &ConditionalRule) -> String {
    match rule {
        ConditionalRule::CellIs { .. } => "cellIs".into(),
        ConditionalRule::Expression { .. } => "expression".into(),
        ConditionalRule::ColorScale { .. } => "colorScale".into(),
        ConditionalRule::DataBar { .. } => "dataBar".into(),
        ConditionalRule::IconSet { .. } => "iconSet".into(),
        ConditionalRule::Text { kind, .. } => kind.clone(),
        ConditionalRule::Top10 { .. } => "top10".into(),
        ConditionalRule::AboveAverage { .. } => "aboveAverage".into(),
        ConditionalRule::UniqueDup { duplicate, .. } => if *duplicate {
            "duplicateValues"
        } else {
            "uniqueValues"
        }
        .into(),
        ConditionalRule::Other { kind, .. } => kind.clone(),
    }
}

/// A `cellIs` operand as a dialog shows it: a number, plain text, or `=formula`.
fn show_operand(formula: &str) -> String {
    let f = formula.trim();
    if f.parse::<f64>().is_ok_and(f64::is_finite) {
        return f.to_owned();
    }
    if let Some(inner) = f.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
        if !inner.replace("\"\"", "").contains('"') {
            return inner.replace("\"\"", "\"");
        }
    }
    format!("={f}")
}

fn operator_text(op: &str) -> &'static str {
    match op {
        "between" => "between",
        "notBetween" => "not between",
        "equal" => "=",
        "notEqual" => "<>",
        "greaterThan" => ">",
        "lessThan" => "<",
        "greaterThanOrEqual" => ">=",
        "lessThanOrEqual" => "<=",
        _ => "?",
    }
}

fn summary(rule: &ConditionalRule) -> String {
    match rule {
        ConditionalRule::CellIs {
            operator, formulas, ..
        } => {
            let shown: Vec<String> = formulas
                .iter()
                .map(|f| {
                    let v = show_operand(f);
                    if v.parse::<f64>().is_ok() || v.starts_with('=') {
                        v
                    } else {
                        format!("\"{v}\"")
                    }
                })
                .collect();
            match shown.as_slice() {
                [a, b] if operator.ends_with("etween") => {
                    format!("Cell Value {} {a} and {b}", operator_text(operator))
                }
                [a] => format!("Cell Value {} {a}", operator_text(operator)),
                _ => "Cell Value".to_owned(),
            }
        }
        ConditionalRule::Expression { formula, .. } => format!("Formula: ={formula}"),
        ConditionalRule::ColorScale { colors, .. } => {
            if colors.len() == 3 {
                "Graded Color Scale".to_owned()
            } else {
                "Two-Color Scale".to_owned()
            }
        }
        ConditionalRule::DataBar { .. } => "Data Bar".to_owned(),
        ConditionalRule::IconSet { icon_set, .. } => format!("Icon Set: {icon_set}"),
        ConditionalRule::Text { kind, text, .. } => {
            let how = match kind.as_str() {
                "containsText" => "contains",
                "notContainsText" => "does not contain",
                "beginsWith" => "begins with",
                _ => "ends with",
            };
            format!("Cell Value {how} \"{text}\"")
        }
        ConditionalRule::Top10 {
            rank,
            percent,
            bottom,
            ..
        } => format!(
            "{} {}{}",
            if *bottom { "Bottom" } else { "Top" },
            rank,
            if *percent { "%" } else { "" }
        ),
        ConditionalRule::AboveAverage {
            below,
            equal_average,
            ..
        } => format!(
            "{} Average{}",
            if *below { "Below" } else { "Above" },
            if *equal_average { " (or equal)" } else { "" }
        ),
        ConditionalRule::UniqueDup { duplicate, .. } => if *duplicate {
            "Duplicate Values"
        } else {
            "Unique Values"
        }
        .to_owned(),
        ConditionalRule::Other { kind, .. } => match kind.as_str() {
            "containsBlanks" => "Cell contains blanks".to_owned(),
            "notContainsBlanks" => "Cell contains no blanks".to_owned(),
            "containsErrors" => "Cell contains errors".to_owned(),
            "notContainsErrors" => "Cell contains no errors".to_owned(),
            "timePeriod" => "Dates occurring".to_owned(),
            other => format!("Rule: {other}"),
        },
    }
}

/// The format a built-in style name stands for.
fn named_style(name: &str) -> Option<DifferentialStyle> {
    let h = Highlight {
        kind: "greaterThan".into(),
        values: vec!["1".into()],
        style: name.into(),
        stop_if_true: false,
    };
    h.model_rule(1, "A1").ok().and_then(|r| style_of(&r))
}

fn style_name(style: &DifferentialStyle) -> &'static str {
    STYLE_NAMES
        .iter()
        .copied()
        .find(|n| named_style(n).as_ref() == Some(style))
        .unwrap_or(STYLE_KEEP)
}

/// The preset a rule is exactly (apart from its priority, Stop If True and, for the formatted
/// presets, its format), and whether the format is the preset's own.
fn match_preset(rule: &ConditionalRule) -> Option<(&'static str, bool)> {
    let (prio, stop) = meta_of(rule);
    let blank = |r: &mut ConditionalRule| {
        if let Some(s) = style_mut(r) {
            *s = DifferentialStyle {
                font: None,
                fill: None,
                border: None,
                num_fmt: None,
            };
        }
    };
    let mut want = rule.clone();
    blank(&mut want);
    PRESET_IDS.iter().copied().find_map(|id| {
        let mut cand = preset(id)?.model_rule(prio).ok()?;
        let own_style = style_of(rule) == style_of(&cand);
        blank(&mut cand);
        // Stop If True is not part of what a preset is.
        set_stop(&mut cand, stop);
        (cand == want).then_some((id, own_style))
    })
}

/// What a rule edit dialog starts from, or `None` for a rule it cannot express.
fn spec_of(rule: &ConditionalRule) -> Option<Value> {
    let (_, stop) = meta_of(rule);
    match rule {
        ConditionalRule::CellIs {
            operator,
            formulas,
            style,
            ..
        } if CELL_IS.contains(&operator.as_str()) => Some(json!({
            "kind": operator,
            "values": formulas.iter().map(|f| show_operand(f)).collect::<Vec<_>>(),
            "style": style_name(style),
            "stopIfTrue": stop,
        })),
        ConditionalRule::Text {
            kind, text, style, ..
        } => Some(json!({
            "kind": kind,
            "values": [text],
            "style": style_name(style),
            "stopIfTrue": stop,
        })),
        ConditionalRule::Expression { formula, style, .. } => Some(json!({
            "kind": "expression",
            "values": [format!("={formula}")],
            "style": style_name(style),
            "stopIfTrue": stop,
        })),
        _ => {
            let (id, own) = match_preset(rule)?;
            Some(json!({ "preset": id, "keepStyle": !own, "stopIfTrue": stop }))
        }
    }
}

fn hex(color: Option<&Color>, host: &XlsxHost) -> Option<String> {
    let palette: Vec<&str> = host
        .workbook
        .palette
        .as_deref()
        .map(|p| p.iter().map(String::as_str).collect())
        .unwrap_or_default();
    resolve_color(color, &host.workbook.theme, None, &palette)
}

/// A swatch for the Format column: the colours and font marks the rule paints with.
fn preview(host: &XlsxHost, rule: &ConditionalRule) -> Value {
    match rule {
        ConditionalRule::ColorScale { colors, .. } => json!({
            "kind": "colorScale",
            "colors": colors.iter().filter_map(|c| hex(Some(c), host)).collect::<Vec<_>>(),
        }),
        ConditionalRule::DataBar { color, .. } => {
            json!({ "kind": "dataBar", "color": hex(Some(color), host) })
        }
        ConditionalRule::IconSet { icon_set, .. } => {
            json!({ "kind": "iconSet", "name": icon_set })
        }
        other => {
            let Some(style) = style_of(other) else {
                return json!({ "kind": "none" });
            };
            let fill = match &style.fill {
                Some(Fill::Pattern {
                    bg_color, fg_color, ..
                }) => hex(bg_color.as_ref().or(fg_color.as_ref()), host),
                Some(Fill::Gradient { stops, .. }) => hex(stops.first().map(|s| &s.color), host),
                None => None,
            };
            let font = style.font.as_ref();
            json!({
                "kind": "format",
                "fill": fill,
                "color": font.and_then(|f| hex(f.color.as_ref(), host)),
                "bold": font.and_then(|f| f.bold) == Some(true),
                "italic": font.and_then(|f| f.italic) == Some(true),
                "strike": font.and_then(|f| f.strike) == Some(true),
                "underline": font.is_some_and(|f| f.underline.is_some()),
                "border": style.border.is_some(),
            })
        }
    }
}

fn intersects(a: &CellRange, b: &CellRange) -> bool {
    a.start.row <= b.end.row
        && b.start.row <= a.end.row
        && a.start.col <= b.end.col
        && b.start.col <= a.end.col
}

/// Every rule on the sheet (or those touching `range`) as `(uid, index, block, rule)`, highest priority first.
fn ordered<'a>(
    blocks: &'a [ConditionalFormat],
    range: Option<&[CellRange]>,
) -> Vec<(u32, usize, &'a ConditionalFormat, &'a ConditionalRule)> {
    let mut all: Vec<_> = blocks
        .iter()
        .filter(|b| {
            range.is_none_or(|r| b.ranges.iter().any(|x| r.iter().any(|y| intersects(x, y))))
        })
        .flat_map(|b| {
            b.rules
                .iter()
                .enumerate()
                .map(move |(i, r)| (b.uid, i, b, r))
        })
        .collect();
    // Stable: rules of one priority keep the order the part lists them in.
    all.small_sort_by_key(|(_, _, _, r)| meta_of(r).0);
    all
}

/// `listCfRules`: the sheet's rules, or those whose cells intersect `range` (an `sqref`).
pub fn list_json(host: &XlsxHost, sheet: u32, range: Option<&str>) -> Result<Value, EditError> {
    let ws = host.sheet(sheet).map_err(|m| refuse("bad_argument", m))?;
    let filter = match range.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => Some(parse_sqref_strict(r).map_err(|m| refuse("bad_range", m))?),
        None => None,
    };
    let rules: Vec<Value> = ordered(&ws.conditional_formats, filter.as_deref())
        .into_iter()
        .map(|(uid, index, block, rule)| {
            let (priority, stop) = meta_of(rule);
            let extended = is_extended(rule);
            let spec = if extended { None } else { spec_of(rule) };
            json!({
                "id": format!("{uid}.{index}"),
                "uid": uid,
                "index": index,
                "priority": priority,
                "type": kind_of(rule),
                "summary": summary(rule),
                "sqref": sqref_of(&block.ranges),
                "stopIfTrue": stop,
                "editable": spec.is_some(),
                "locked": extended,
                "spec": spec,
                "preview": preview(host, rule),
            })
        })
        .collect();
    Ok(json!({ "sheet": sheet, "sheetName": ws.name, "rules": rules }))
}

fn blocks_of(host: &XlsxHost, sheet: u32) -> Result<&[ConditionalFormat], EditError> {
    host.sheet(sheet)
        .map(|s| s.conditional_formats.as_slice())
        .map_err(|m| refuse("bad_argument", m))
}

pub fn plan_update(host: &XlsxHost, sheet: u32, id: &str, rule: &Value) -> Result<CfOp, EditError> {
    let (uid, ri) = parse_id(id)?;
    let (_, old) = find(blocks_of(host, sheet)?, (uid, ri))?;
    locked(old)?;
    let spec = RuleSpec::from_json(rule).map_err(|m| refuse("bad_rule", m))?;
    Ok(CfOp::Update {
        uid,
        rule: ri,
        spec,
    })
}

pub fn plan_delete(host: &XlsxHost, sheet: u32, id: &str) -> Result<CfOp, EditError> {
    let (uid, ri) = parse_id(id)?;
    let (_, old) = find(blocks_of(host, sheet)?, (uid, ri))?;
    locked(old)?;
    Ok(CfOp::Delete { uid, rule: ri })
}

pub fn plan_set_range(
    host: &XlsxHost,
    sheet: u32,
    id: &str,
    sqref: &str,
) -> Result<CfOp, EditError> {
    let (uid, ri) = parse_id(id)?;
    let (_, old) = find(blocks_of(host, sheet)?, (uid, ri))?;
    locked(old)?;
    parse_sqref_strict(sqref).map_err(|m| refuse("bad_range", m))?;
    Ok(CfOp::SetRange {
        uid,
        rule: ri,
        range: sqref.trim().to_owned(),
    })
}

/// Move Up / Down: swap priorities with the neighbouring rule, among the rules of `within` when it
/// is given (the manager's "Current Selection" list), else of the whole sheet.
pub fn plan_move(
    host: &XlsxHost,
    sheet: u32,
    id: &str,
    up: bool,
    within: Option<&str>,
) -> Result<CfOp, EditError> {
    let (uid, ri) = parse_id(id)?;
    let blocks = blocks_of(host, sheet)?;
    find(blocks, (uid, ri))?;
    let filter = match within.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => Some(parse_sqref_strict(r).map_err(|m| refuse("bad_range", m))?),
        None => None,
    };
    let list = ordered(blocks, filter.as_deref());
    let at = list
        .iter()
        .position(|(u, i, _, _)| (*u, *i) == (uid, ri))
        .ok_or_else(|| {
            refuse(
                "cf_rule_missing",
                "That rule does not apply to the selected cells.",
            )
        })?;
    let other = if up {
        at.checked_sub(1)
    } else {
        Some(at + 1).filter(|n| *n < list.len())
    }
    .ok_or_else(|| {
        refuse(
            "cf_move_edge",
            if up {
                "That rule already has the highest priority."
            } else {
                "That rule already has the lowest priority."
            },
        )
    })?;
    Ok(CfOp::SwapPriority {
        a: (uid, ri),
        b: (list[other].0, list[other].1),
    })
}

/// What a rule spec would look like in the list (`host-cf-describe`): its summary and swatch, or the
/// reason it is refused (a bad formula, a missing value). `id` names the rule being edited when the
/// spec keeps its format.
pub fn describe_json(
    host: &XlsxHost,
    sheet: u32,
    rule: &Value,
    id: Option<&str>,
) -> Result<Value, EditError> {
    let spec = RuleSpec::from_json(rule).map_err(|m| refuse("bad_rule", m))?;
    let old = match id {
        Some(id) => {
            let (_, r) = find(blocks_of(host, sheet)?, parse_id(id)?)?;
            Some(r.clone())
        }
        None => None,
    };
    let mut model = match &spec {
        RuleSpec::Highlight(h) => {
            let mut shaped = h.clone();
            if h.style == STYLE_KEEP {
                shaped.style = "light-red".to_owned();
            }
            let mut r = shaped
                .model_rule(1, "A1")
                .map_err(|m| refuse("bad_rule", m))?;
            if h.style == STYLE_KEEP {
                let kept = old
                    .as_ref()
                    .and_then(style_of)
                    .ok_or_else(|| refuse("bad_rule", "This rule has no format to keep."))?;
                if let Some(dst) = style_mut(&mut r) {
                    *dst = kept;
                }
            }
            r
        }
        RuleSpec::Preset {
            id: preset_id,
            keep_style,
            ..
        } => {
            let mut r = preset(preset_id)
                .ok_or_else(|| refuse("bad_rule", "unknown preset"))?
                .model_rule(1)
                .map_err(|m| refuse("bad_rule", m))?;
            if *keep_style {
                if let (Some(dst), Some(src)) = (style_mut(&mut r), old.as_ref().and_then(style_of))
                {
                    *dst = src;
                }
            }
            r
        }
        RuleSpec::Stop(_) => {
            return Err(refuse(
                "bad_rule",
                "A description needs a full rule, not only Stop If True.",
            ))
        }
    };
    if let RuleSpec::Preset {
        stop_if_true: Some(b),
        ..
    } = &spec
    {
        set_stop(&mut model, *b);
    }
    let (_, stop) = meta_of(&model);
    Ok(json!({
        "type": kind_of(&model),
        "summary": summary(&model),
        "stopIfTrue": stop,
        "preview": preview(host, &model),
    }))
}
