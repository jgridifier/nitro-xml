// SPDX-License-Identifier: MIT
//! Edits of rules that already exist (Manage Rules): replace, delete, reorder and re-range one rule.
//!
//! A rule is named by its block's [`ConditionalFormat::uid`] and its index in that block. Each edit
//! is applied twice from the same op: to the painter's model ([`apply`]) and to the carried
//! `conditionalFormatting` markup at save ([`rewrite`]). Blocks an edit does not name are not touched.

use serde_json::Value;

use crate::model::{CellRange, ConditionalFormat, ConditionalRule, DifferentialStyle};
use crate::sheet_props::parse_sqref;

use super::author::{
    anchor_of, block_sqref, is_anchored, preset, sqref_of, top_left, CfOp, Highlight, STYLE_KEEP,
};

/// What an edited rule becomes.
#[derive(Debug, Clone, PartialEq)]
pub enum RuleSpec {
    /// A value, text or formula rule with a built-in format, or `keep` to leave its format as it is.
    Highlight(Highlight),
    /// A preset by id (`top10-items`, `bar-blue`, ...). `keep_style` leaves a styled preset's format as it is.
    Preset {
        id: String,
        stop_if_true: Option<bool>,
        keep_style: bool,
    },
    /// Only flip Stop If True; the rule is otherwise kept.
    Stop(bool),
}

fn bad(m: impl Into<String>) -> String {
    m.into()
}

fn opt_bool(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<bool>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(bad(format!("`{key}` must be true or false."))),
    }
}

impl RuleSpec {
    pub fn from_json(v: &Value) -> Result<RuleSpec, String> {
        let obj = v
            .as_object()
            .ok_or_else(|| bad("`rule` must be an object."))?;
        let stop = opt_bool(obj, "stopIfTrue")?;
        if let Some(p) = obj.get("preset") {
            let id = p
                .as_str()
                .ok_or_else(|| bad("`rule.preset` must be a string."))?;
            if preset(id).is_none() {
                return Err(bad(format!("unknown conditional-format preset {id:?}")));
            }
            return Ok(RuleSpec::Preset {
                id: id.to_owned(),
                stop_if_true: stop,
                keep_style: opt_bool(obj, "keepStyle")?.unwrap_or(false),
            });
        }
        if obj.contains_key("kind") {
            return Highlight::from_json(v).map(RuleSpec::Highlight);
        }
        match (stop, obj.len()) {
            (Some(b), 1) => Ok(RuleSpec::Stop(b)),
            _ => Err(bad(
                "`rule` needs `kind` and `values`, a `preset`, or only `stopIfTrue`.",
            )),
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            RuleSpec::Highlight(h) => h.to_json(),
            RuleSpec::Preset {
                id,
                stop_if_true,
                keep_style,
            } => {
                let mut v = serde_json::json!({ "preset": id, "keepStyle": keep_style });
                if let Some(b) = stop_if_true {
                    v["stopIfTrue"] = (*b).into();
                }
                v
            }
            RuleSpec::Stop(b) => serde_json::json!({ "stopIfTrue": b }),
        }
    }

    /// Whether the edit writes a new `dxf` (a format of its own).
    pub fn adds_dxf(&self) -> Option<&'static str> {
        match self {
            RuleSpec::Highlight(h) if h.style != STYLE_KEEP => h.dxf_xml().ok(),
            RuleSpec::Preset {
                id,
                keep_style: false,
                ..
            } => preset(id).and_then(|p| p.dxf_xml()),
            _ => None,
        }
    }
}

/// Parse an `sqref` strictly: every part must be a cell range, and there must be at least one.
pub fn parse_sqref_strict(text: &str) -> Result<Vec<CellRange>, String> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.is_empty() {
        return Err(bad("The range is empty."));
    }
    let ranges = parse_sqref(text);
    if ranges.len() != parts.len() {
        return Err(bad(format!("`{text}` is not a valid range.")));
    }
    Ok(ranges)
}

fn meta_mut(rule: &mut ConditionalRule) -> (&mut i32, &mut bool) {
    match rule {
        ConditionalRule::CellIs {
            priority,
            stop_if_true,
            ..
        }
        | ConditionalRule::Expression {
            priority,
            stop_if_true,
            ..
        }
        | ConditionalRule::ColorScale {
            priority,
            stop_if_true,
            ..
        }
        | ConditionalRule::DataBar {
            priority,
            stop_if_true,
            ..
        }
        | ConditionalRule::IconSet {
            priority,
            stop_if_true,
            ..
        }
        | ConditionalRule::Text {
            priority,
            stop_if_true,
            ..
        }
        | ConditionalRule::Top10 {
            priority,
            stop_if_true,
            ..
        }
        | ConditionalRule::AboveAverage {
            priority,
            stop_if_true,
            ..
        }
        | ConditionalRule::UniqueDup {
            priority,
            stop_if_true,
            ..
        }
        | ConditionalRule::Other {
            priority,
            stop_if_true,
            ..
        } => (priority, stop_if_true),
    }
}

pub fn set_stop(rule: &mut ConditionalRule, stop: bool) {
    *meta_mut(rule).1 = stop;
}

/// `(priority, stopIfTrue)` of a rule.
pub fn meta_of(rule: &ConditionalRule) -> (i32, bool) {
    let mut copy = rule.clone();
    let (p, s) = meta_mut(&mut copy);
    (*p, *s)
}

pub fn style_mut(rule: &mut ConditionalRule) -> Option<&mut DifferentialStyle> {
    match rule {
        ConditionalRule::CellIs { style, .. }
        | ConditionalRule::Expression { style, .. }
        | ConditionalRule::Text { style, .. }
        | ConditionalRule::Top10 { style, .. }
        | ConditionalRule::AboveAverage { style, .. }
        | ConditionalRule::UniqueDup { style, .. }
        | ConditionalRule::Other { style, .. } => Some(style),
        ConditionalRule::ColorScale { .. }
        | ConditionalRule::DataBar { .. }
        | ConditionalRule::IconSet { .. } => None,
    }
}

pub fn style_of(rule: &ConditionalRule) -> Option<DifferentialStyle> {
    let mut copy = rule.clone();
    style_mut(&mut copy).map(|s| s.clone())
}

/// `(block index, rule index)` of the rule `uid.rule`.
fn locate(blocks: &[ConditionalFormat], uid: u32, rule: usize) -> Result<(usize, usize), String> {
    let bi = blocks
        .iter()
        .position(|b| b.uid == uid)
        .ok_or_else(|| bad("That conditional-format rule no longer exists."))?;
    if rule >= blocks[bi].rules.len() {
        return Err(bad("That conditional-format rule no longer exists."));
    }
    Ok((bi, rule))
}

fn check_anchor(rules_anchored: bool, old: &[CellRange], new: &[CellRange]) -> Result<(), String> {
    if rules_anchored && top_left(old) != top_left(new) {
        return Err(bad(
            "A formula or text rule is relative to the first cell of its range; keep the range starting at the same cell.",
        ));
    }
    Ok(())
}

/// Apply one rule edit to the model. `next_uid` numbers a block a split creates.
pub(super) fn apply(
    blocks: &mut Vec<ConditionalFormat>,
    op: &CfOp,
    next_uid: &mut u32,
) -> Result<(), String> {
    match op {
        CfOp::Update { uid, rule, spec } => {
            let (bi, ri) = locate(blocks, *uid, *rule)?;
            let old = blocks[bi].rules[ri].clone();
            let (prio, old_stop) = meta_of(&old);
            let anchor = anchor_of(&blocks[bi].ranges);
            let new = match spec {
                RuleSpec::Stop(b) => {
                    let mut r = old;
                    *meta_mut(&mut r).1 = *b;
                    r
                }
                RuleSpec::Highlight(h) => {
                    let keep = h.style == STYLE_KEEP;
                    let mut shaped = h.clone();
                    if keep {
                        shaped.style = "light-red".to_owned();
                    }
                    let mut r = shaped.model_rule(prio, &anchor)?;
                    if keep {
                        let kept = style_of(&old)
                            .ok_or_else(|| bad("This rule has no format to keep."))?;
                        *style_mut(&mut r).ok_or_else(|| bad("This rule has no format."))? = kept;
                    }
                    r
                }
                RuleSpec::Preset {
                    id,
                    stop_if_true,
                    keep_style,
                } => {
                    let p = preset(id).ok_or_else(|| bad(format!("unknown preset {id:?}")))?;
                    let mut r = p.model_rule(prio)?;
                    if *keep_style {
                        if let (Some(dst), Some(src)) = (style_mut(&mut r), style_of(&old)) {
                            *dst = src;
                        }
                    }
                    *meta_mut(&mut r).1 = stop_if_true.unwrap_or(old_stop);
                    r
                }
            };
            blocks[bi].rules[ri] = new;
        }
        CfOp::Delete { uid, rule } => {
            let (bi, ri) = locate(blocks, *uid, *rule)?;
            blocks[bi].rules.remove(ri);
            if blocks[bi].rules.is_empty() {
                blocks.remove(bi);
            }
        }
        CfOp::SwapPriority { a, b } => {
            let (ab, ar) = locate(blocks, a.0, a.1)?;
            let (bb, br) = locate(blocks, b.0, b.1)?;
            let pa = meta_of(&blocks[ab].rules[ar]).0;
            let pb = meta_of(&blocks[bb].rules[br]).0;
            *meta_mut(&mut blocks[ab].rules[ar]).0 = pb;
            *meta_mut(&mut blocks[bb].rules[br]).0 = pa;
        }
        CfOp::SetRange { uid, rule, range } => {
            let (bi, ri) = locate(blocks, *uid, *rule)?;
            let ranges = parse_sqref_strict(range)?;
            let anchored = is_anchored(&blocks[bi].rules[ri]);
            check_anchor(anchored, &blocks[bi].ranges, &ranges)?;
            if blocks[bi].rules.len() == 1 {
                blocks[bi].ranges = ranges;
            } else {
                // The block's other rules keep their range: this rule moves into a block of its own.
                let moved = blocks[bi].rules.remove(ri);
                blocks.insert(
                    bi + 1,
                    ConditionalFormat {
                        uid: *next_uid,
                        ranges,
                        rules: vec![moved],
                    },
                );
                *next_uid += 1;
            }
        }
        CfOp::Add { .. } | CfOp::Highlight { .. } | CfOp::Clear { .. } => {
            return Err(bad("not a rule edit"))
        }
    }
    Ok(())
}

// ---- the carried markup -------------------------------------------------------------------

/// End of the start tag whose `<` is at `from` (the index of its `>`), quote-aware.
fn tag_end(xml: &str, from: usize) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in xml[from..].char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some(from + i),
            _ => {}
        }
    }
    None
}

/// Value of attribute `name` in a start tag.
fn attr<'a>(open: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let at = open.find(&key)? + key.len();
    let len = open[at..].find('"')?;
    Some(&open[at..at + len])
}

/// `open` with `name` set to `value`, or removed for `None`.
fn set_attr(open: &str, name: &str, value: Option<&str>) -> String {
    let key = format!(" {name}=\"");
    if let Some(at) = open.find(&key) {
        let val_start = at + key.len();
        let close = val_start + open[val_start..].find('"').unwrap_or(0);
        return match value {
            Some(v) => format!("{}{}{}", &open[..val_start], v, &open[close..]),
            None => format!("{}{}", &open[..at], &open[close + 1..]),
        };
    }
    let Some(v) = value else {
        return open.to_owned();
    };
    let at = if open.ends_with("/>") {
        open.len() - 2
    } else {
        open.len() - 1
    };
    format!("{} {name}=\"{v}\"{}", &open[..at], &open[at..])
}

/// Byte spans of the `cfRule` elements the reader keeps (those with a `type`), in order.
fn rule_spans(chunk: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(rel) = chunk[pos..].find("<cfRule") {
        let start = pos + rel;
        let after = chunk[start + 7..].chars().next();
        if !matches!(after, Some(' ' | '\t' | '\r' | '\n' | '>' | '/')) {
            pos = start + 7;
            continue;
        }
        let Some(open_end) = tag_end(chunk, start) else {
            break;
        };
        let end = if chunk[..open_end].ends_with('/') {
            open_end + 1
        } else {
            match chunk[open_end..].find("</cfRule>") {
                Some(rel) => open_end + rel + "</cfRule>".len(),
                None => break,
            }
        };
        if attr(&chunk[start..=open_end], "type").is_some_and(|t| !t.is_empty()) {
            out.push((start, end));
        }
        pos = end;
    }
    out
}

fn open_of(rule_xml: &str) -> &str {
    let end = tag_end(rule_xml, 0).unwrap_or(rule_xml.len().saturating_sub(1));
    &rule_xml[..=end]
}

fn xml_priority(rule_xml: &str) -> i32 {
    attr(open_of(rule_xml), "priority")
        .and_then(|p| p.parse().ok())
        .unwrap_or(1)
}

fn xml_stop(rule_xml: &str) -> bool {
    matches!(attr(open_of(rule_xml), "stopIfTrue"), Some("1" | "true"))
}

fn chunk_ranges(chunk: &str) -> Vec<CellRange> {
    block_sqref(chunk)
        .map(|(a, b)| parse_sqref(&chunk[a..b]))
        .unwrap_or_default()
}

fn find_block(blocks: &[(u32, String)], uid: u32) -> Result<usize, String> {
    blocks
        .iter()
        .position(|(u, _)| *u == uid)
        .ok_or_else(|| bad("That conditional-format rule no longer exists."))
}

fn rule_at(chunk: &str, rule: usize) -> Result<(usize, usize), String> {
    rule_spans(chunk)
        .get(rule)
        .copied()
        .ok_or_else(|| bad("That conditional-format rule no longer exists."))
}

fn with_open(rule_xml: &str, edit: impl FnOnce(&str) -> String) -> String {
    let open = open_of(rule_xml);
    format!("{}{}", edit(open), &rule_xml[open.len()..])
}

/// Apply one rule edit to the carried blocks, `(uid, markup)` each. `next_dxf` is the `dxfId` of the
/// next format the edits write; `next_uid` numbers a block a split creates.
pub(super) fn rewrite(
    blocks: &mut Vec<(u32, String)>,
    op: &CfOp,
    next_dxf: &mut usize,
    next_uid: &mut u32,
) -> Result<(), String> {
    match op {
        CfOp::Update { uid, rule, spec } => {
            let bi = find_block(blocks, *uid)?;
            let chunk = &blocks[bi].1;
            let (s, e) = rule_at(chunk, *rule)?;
            let old = &chunk[s..e];
            let prio = xml_priority(old);
            let old_stop = xml_stop(old);
            let old_dxf = attr(open_of(old), "dxfId").and_then(|d| d.parse::<usize>().ok());
            let anchor = anchor_of(&chunk_ranges(chunk));
            let new_xml = match spec {
                RuleSpec::Stop(b) => {
                    with_open(old, |o| set_attr(o, "stopIfTrue", b.then_some("1")))
                }
                RuleSpec::Highlight(h) => {
                    let id = if h.style == STYLE_KEEP {
                        old_dxf.ok_or_else(|| bad("This rule has no format to keep."))?
                    } else {
                        let d = *next_dxf;
                        *next_dxf += 1;
                        d
                    };
                    h.rule_xml(prio, id, &anchor)?
                }
                RuleSpec::Preset {
                    id,
                    stop_if_true,
                    keep_style,
                } => {
                    let p = preset(id).ok_or_else(|| bad(format!("unknown preset {id:?}")))?;
                    let dxf_id = if p.styled() {
                        if *keep_style {
                            old_dxf.ok_or_else(|| bad("This rule has no format to keep."))?
                        } else {
                            let d = *next_dxf;
                            *next_dxf += 1;
                            d
                        }
                    } else {
                        0
                    };
                    let stop = stop_if_true.unwrap_or(old_stop);
                    with_open(&p.rule_xml(prio, dxf_id), |o| {
                        set_attr(o, "stopIfTrue", stop.then_some("1"))
                    })
                }
            };
            let chunk = &mut blocks[bi].1;
            chunk.replace_range(s..e, &new_xml);
        }
        CfOp::Delete { uid, rule } => {
            let bi = find_block(blocks, *uid)?;
            let (s, e) = rule_at(&blocks[bi].1, *rule)?;
            blocks[bi].1.replace_range(s..e, "");
            if rule_spans(&blocks[bi].1).is_empty() {
                blocks.remove(bi);
            }
        }
        CfOp::SwapPriority { a, b } => {
            let prio_of = |blocks: &[(u32, String)], r: &(u32, usize)| -> Result<i32, String> {
                let bi = find_block(blocks, r.0)?;
                let (s, e) = rule_at(&blocks[bi].1, r.1)?;
                Ok(xml_priority(&blocks[bi].1[s..e]))
            };
            let (pa, pb) = (prio_of(blocks, a)?, prio_of(blocks, b)?);
            for (r, p) in [(a, pb), (b, pa)] {
                let bi = find_block(blocks, r.0)?;
                let (s, e) = rule_at(&blocks[bi].1, r.1)?;
                let next = with_open(&blocks[bi].1[s..e], |o| {
                    set_attr(o, "priority", Some(&p.to_string()))
                });
                blocks[bi].1.replace_range(s..e, &next);
            }
        }
        CfOp::SetRange { uid, rule, range } => {
            let bi = find_block(blocks, *uid)?;
            let ranges = parse_sqref_strict(range)?;
            let (s, e) = rule_at(&blocks[bi].1, *rule)?;
            let spans = rule_spans(&blocks[bi].1);
            let old_ranges = chunk_ranges(&blocks[bi].1);
            // Anchoring is judged on the rule's own markup: a text or formula rule.
            let rule_xml = &blocks[bi].1[s..e];
            let anchored = matches!(
                attr(open_of(rule_xml), "type"),
                Some("expression" | "containsText" | "notContainsText" | "beginsWith" | "endsWith")
            );
            check_anchor(anchored, &old_ranges, &ranges)?;
            if spans.len() == 1 {
                let (from, to) =
                    block_sqref(&blocks[bi].1).ok_or_else(|| bad("This block has no range."))?;
                blocks[bi].1.replace_range(from..to, &sqref_of(&ranges));
            } else {
                let moved = rule_xml.to_owned();
                blocks[bi].1.replace_range(s..e, "");
                blocks.insert(
                    bi + 1,
                    (
                        *next_uid,
                        format!(
                            "<conditionalFormatting sqref=\"{}\">{moved}</conditionalFormatting>",
                            sqref_of(&ranges)
                        ),
                    ),
                );
                *next_uid += 1;
            }
        }
        CfOp::Add { .. } | CfOp::Highlight { .. } | CfOp::Clear { .. } => {
            return Err(bad("not a rule edit"))
        }
    }
    Ok(())
}
