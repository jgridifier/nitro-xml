// SPDX-License-Identifier: MIT
//! Authoring side of conditional formatting (#618): preset rules become `cfRule` XML for save and
//! the same rule model the painter already reads, so what is drawn is what is written.
//!
//! An edit is a small op (`Add` a preset over a range, `Clear` a range). The host keeps the ops per
//! sheet next to the as-opened model; the model is `apply_ops(base, ops)` and the saved part is the
//! carried source blocks with the same ops applied by [`rewrite_blocks`]. Blocks the ops do not
//! touch are carried byte for byte.

use std::collections::HashMap;

use nitro_xml_opc::xml::{ns, parse_xml_str};
use serde_json::{json, Value};

use crate::address::{format_address, format_range};
use crate::model::{CellAddress, CellRange, ConditionalFormat, ConditionalRule, DifferentialStyle};
use crate::sheet_props::parse_sqref;
use crate::styles::parse_dxf;

use super::read::read_rule;

/// Excel's "Light Red Fill with Dark Red Text".
const DXF_LIGHT_RED: &str = "<dxf><font><color rgb=\"FF9C0006\"/></font><fill><patternFill><bgColor rgb=\"FFFFC7CE\"/></patternFill></fill></dxf>";

/// Excel's "Yellow Fill with Dark Yellow Text".
const DXF_YELLOW: &str = "<dxf><font><color rgb=\"FF9C5700\"/></font><fill><patternFill><bgColor rgb=\"FFFFEB9C\"/></patternFill></fill></dxf>";
/// Excel's "Green Fill with Dark Green Text".
const DXF_GREEN: &str = "<dxf><font><color rgb=\"FF006100\"/></font><fill><patternFill><bgColor rgb=\"FFC6EFCE\"/></patternFill></fill></dxf>";
/// Excel's "Light Red Fill".
const DXF_RED_FILL: &str =
    "<dxf><fill><patternFill><bgColor rgb=\"FFFFC7CE\"/></patternFill></fill></dxf>";
/// Excel's "Red Text".
const DXF_RED_TEXT: &str = "<dxf><font><color rgb=\"FF9C0006\"/></font></dxf>";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Top10 {
        percent: bool,
        bottom: bool,
    },
    AboveAverage {
        below: bool,
    },
    Duplicates {
        duplicate: bool,
    },
    DataBar(&'static str),
    /// Colour codes (see [`scale_color`]), two or three of them.
    ColorScale(&'static str),
    IconSet {
        name: &'static str,
        count: u8,
    },
}

/// A preset the Home > Styles > Conditional Formatting menu can apply.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preset {
    kind: Kind,
}

/// Preset by menu id suffix (`home.cf-<id>`), or `None` for an unknown id.
pub fn preset(id: &str) -> Option<Preset> {
    let kind = match id {
        "top10-items" => Kind::Top10 {
            percent: false,
            bottom: false,
        },
        "top10-percent" => Kind::Top10 {
            percent: true,
            bottom: false,
        },
        "bottom10-items" => Kind::Top10 {
            percent: false,
            bottom: true,
        },
        "bottom10-percent" => Kind::Top10 {
            percent: true,
            bottom: true,
        },
        "above-average" => Kind::AboveAverage { below: false },
        "below-average" => Kind::AboveAverage { below: true },
        "duplicate" => Kind::Duplicates { duplicate: true },
        "unique" => Kind::Duplicates { duplicate: false },
        "bar-blue" => Kind::DataBar("FF638EC6"),
        "bar-green" => Kind::DataBar("FF63C384"),
        "bar-red" => Kind::DataBar("FFFF555A"),
        "bar-orange" => Kind::DataBar("FFFFB628"),
        "bar-lightblue" => Kind::DataBar("FF008AEF"),
        "bar-purple" => Kind::DataBar("FFD6007B"),
        "scale-gyr" => Kind::ColorScale("gyr"),
        "scale-ryg" => Kind::ColorScale("ryg"),
        "scale-gwr" => Kind::ColorScale("gwr"),
        "scale-rwg" => Kind::ColorScale("rwg"),
        "scale-bwr" => Kind::ColorScale("bwr"),
        "scale-rwb" => Kind::ColorScale("rwb"),
        "scale-wr" => Kind::ColorScale("wr"),
        "scale-rw" => Kind::ColorScale("rw"),
        "scale-wg" => Kind::ColorScale("wg"),
        "scale-gw" => Kind::ColorScale("gw"),
        "scale-gy" => Kind::ColorScale("gy"),
        "scale-yg" => Kind::ColorScale("yg"),
        "icons-3arrows" => Kind::IconSet {
            name: "3Arrows",
            count: 3,
        },
        "icons-3lights" => Kind::IconSet {
            name: "3TrafficLights1",
            count: 3,
        },
        "icons-3symbols" => Kind::IconSet {
            name: "3Symbols",
            count: 3,
        },
        "icons-3flags" => Kind::IconSet {
            name: "3Flags",
            count: 3,
        },
        "icons-4arrows" => Kind::IconSet {
            name: "4Arrows",
            count: 4,
        },
        "icons-5arrows" => Kind::IconSet {
            name: "5Arrows",
            count: 5,
        },
        "icons-5rating" => Kind::IconSet {
            name: "5Rating",
            count: 5,
        },
        "icons-5quarters" => Kind::IconSet {
            name: "5Quarters",
            count: 5,
        },
        _ => return None,
    };
    Some(Preset { kind })
}

/// Excel's built-in colour-scale palette: green, yellow, red, white, blue.
fn scale_color(code: char) -> &'static str {
    match code {
        'g' => "FF63BE7B",
        'y' => "FFFFEB84",
        'r' => "FFF8696B",
        'w' => "FFFCFCFF",
        _ => "FF5A8AC6",
    }
}

impl Preset {
    /// The `dxf` this preset needs in `styles.xml`, for rules that format with a style.
    pub fn dxf_xml(&self) -> Option<&'static str> {
        match self.kind {
            Kind::Top10 { .. } | Kind::AboveAverage { .. } | Kind::Duplicates { .. } => {
                Some(DXF_LIGHT_RED)
            }
            _ => None,
        }
    }

    /// `cfRule` markup; `dxf_id` is only read by presets that have a [`Self::dxf_xml`].
    pub fn rule_xml(&self, priority: i32, dxf_id: usize) -> String {
        match self.kind {
            Kind::Top10 { percent, bottom } => format!(
                "<cfRule type=\"top10\" dxfId=\"{dxf_id}\" priority=\"{priority}\"{}{} rank=\"10\"/>",
                if percent { " percent=\"1\"" } else { "" },
                if bottom { " bottom=\"1\"" } else { "" },
            ),
            Kind::AboveAverage { below } => format!(
                "<cfRule type=\"aboveAverage\" dxfId=\"{dxf_id}\" priority=\"{priority}\"{}/>",
                if below { " aboveAverage=\"0\"" } else { "" },
            ),
            Kind::Duplicates { duplicate } => format!(
                "<cfRule type=\"{}\" dxfId=\"{dxf_id}\" priority=\"{priority}\"/>",
                if duplicate { "duplicateValues" } else { "uniqueValues" },
            ),
            Kind::DataBar(rgb) => format!(
                "<cfRule type=\"dataBar\" priority=\"{priority}\"><dataBar><cfvo type=\"min\"/><cfvo type=\"max\"/><color rgb=\"{rgb}\"/></dataBar></cfRule>"
            ),
            Kind::ColorScale(codes) => {
                let mut cfvo = String::from("<cfvo type=\"min\"/>");
                if codes.len() == 3 {
                    cfvo.push_str("<cfvo type=\"percentile\" val=\"50\"/>");
                }
                cfvo.push_str("<cfvo type=\"max\"/>");
                let colors: String = codes
                    .chars()
                    .map(|c| format!("<color rgb=\"{}\"/>", scale_color(c)))
                    .collect();
                format!(
                    "<cfRule type=\"colorScale\" priority=\"{priority}\"><colorScale>{cfvo}{colors}</colorScale></cfRule>"
                )
            }
            Kind::IconSet { name, count } => {
                let step = 100 / u32::from(count);
                let cfvo: String = (0..u32::from(count))
                    .map(|i| format!("<cfvo type=\"percent\" val=\"{}\"/>", i * step))
                    .collect();
                format!(
                    "<cfRule type=\"iconSet\" priority=\"{priority}\"><iconSet iconSet=\"{name}\">{cfvo}</iconSet></cfRule>"
                )
            }
        }
    }

    /// The rule as the painter reads it, parsed from the same markup that is saved.
    fn model_rule(&self, priority: i32) -> Result<ConditionalRule, String> {
        parse_generated(&self.rule_xml(priority, 0), self.dxf_xml())
    }
}

/// Parse generated `cfRule` (and optional `dxf`) markup with the reader the file path uses.
fn parse_generated(rule_xml: &str, dxf: Option<&str>) -> Result<ConditionalRule, String> {
    let xml = rule_xml.replacen("<cfRule", &format!("<cfRule xmlns=\"{}\"", ns::X), 1);
    let doc = parse_xml_str(&xml).map_err(|e| format!("generated cfRule: {e:?}"))?;
    let dxfs: Vec<DifferentialStyle> = match dxf {
        Some(dxf) => {
            let doc = parse_xml_str(&dxf.replacen("<dxf", &format!("<dxf xmlns=\"{}\"", ns::X), 1))
                .map_err(|e| format!("generated dxf: {e:?}"))?;
            vec![parse_dxf(&doc.root, &HashMap::new(), None)]
        }
        None => Vec::new(),
    };
    read_rule(&doc.root, &dxfs, None).ok_or_else(|| "generated cfRule was not read".to_owned())
}

/// A value-based "Highlight Cells Rules" rule: `cellIs` or text rule plus a built-in style.
#[derive(Debug, Clone, PartialEq)]
pub struct Highlight {
    /// `cellIs` operator (`greaterThan`, `between`, ...) or text kind (`containsText`, ...).
    pub kind: String,
    /// One value (two for `between`/`notBetween`): `=…` is a formula, a number stays a number,
    /// anything else is text.
    pub values: Vec<String>,
    /// `light-red`, `yellow`, `green`, `red-fill` or `red-text`.
    pub style: String,
    pub stop_if_true: bool,
}

const CELL_IS_OPERATORS: &[&str] = &[
    "greaterThan",
    "lessThan",
    "between",
    "notBetween",
    "equal",
    "notEqual",
    "greaterThanOrEqual",
    "lessThanOrEqual",
];
const TEXT_KINDS: &[&str] = &["containsText", "notContainsText", "beginsWith", "endsWith"];

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A `cellIs` operand as formula text: `=expr` → `expr`, a number as is, otherwise a string literal.
fn operand(value: &str) -> String {
    let v = value.trim();
    if let Some(formula) = v.strip_prefix('=') {
        formula.trim().to_owned()
    } else if v.parse::<f64>().is_ok_and(f64::is_finite) {
        v.to_owned()
    } else {
        format!("\"{}\"", v.replace('"', "\"\""))
    }
}

impl Highlight {
    fn dxf_xml(&self) -> Result<&'static str, String> {
        match self.style.as_str() {
            "light-red" => Ok(DXF_LIGHT_RED),
            "yellow" => Ok(DXF_YELLOW),
            "green" => Ok(DXF_GREEN),
            "red-fill" => Ok(DXF_RED_FILL),
            "red-text" => Ok(DXF_RED_TEXT),
            other => Err(format!("unknown highlight style {other:?}")),
        }
    }

    /// `cfRule` markup. Text rules carry Excel's formula anchored on `anchor`, the range's first cell.
    fn rule_xml(&self, priority: i32, dxf_id: usize, anchor: &str) -> Result<String, String> {
        let stop = if self.stop_if_true {
            " stopIfTrue=\"1\""
        } else {
            ""
        };
        if CELL_IS_OPERATORS.contains(&self.kind.as_str()) {
            let want = if self.kind.ends_with("etween") { 2 } else { 1 };
            if self.values.len() != want || self.values.iter().any(|v| v.trim().is_empty()) {
                return Err(format!("{} needs {want} value(s)", self.kind));
            }
            let formulas: String = self
                .values
                .iter()
                .map(|v| format!("<formula>{}</formula>", xml_escape(&operand(v))))
                .collect();
            return Ok(format!(
                "<cfRule type=\"cellIs\" dxfId=\"{dxf_id}\" priority=\"{priority}\"{stop} operator=\"{}\">{formulas}</cfRule>",
                self.kind
            ));
        }
        if TEXT_KINDS.contains(&self.kind.as_str()) {
            let text = match self.values.as_slice() {
                [t] if !t.is_empty() => t,
                _ => return Err(format!("{} needs a text value", self.kind)),
            };
            let lit = format!("\"{}\"", text.replace('"', "\"\""));
            let formula = match self.kind.as_str() {
                "containsText" => format!("NOT(ISERROR(SEARCH({lit},{anchor})))"),
                "notContainsText" => format!("ISERROR(SEARCH({lit},{anchor}))"),
                "beginsWith" => format!("LEFT({anchor},LEN({lit}))={lit}"),
                _ => format!("RIGHT({anchor},LEN({lit}))={lit}"),
            };
            let operator = match self.kind.as_str() {
                "containsText" => "containsText",
                "notContainsText" => "notContains",
                "beginsWith" => "beginsWith",
                _ => "endsWith",
            };
            return Ok(format!(
                "<cfRule type=\"{}\" dxfId=\"{dxf_id}\" priority=\"{priority}\"{stop} operator=\"{operator}\" text=\"{}\"><formula>{}</formula></cfRule>",
                self.kind,
                xml_escape(text),
                xml_escape(&formula)
            ));
        }
        Err(format!("unknown highlight rule {:?}", self.kind))
    }

    fn model_rule(&self, priority: i32, anchor: &str) -> Result<ConditionalRule, String> {
        parse_generated(&self.rule_xml(priority, 0, anchor)?, Some(self.dxf_xml()?))
    }

    fn to_json(&self) -> Value {
        json!({"kind": self.kind, "values": self.values, "style": self.style, "stopIfTrue": self.stop_if_true})
    }

    pub fn from_json(v: &Value) -> Result<Highlight, String> {
        let text = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("highlight rule missing {k}"))
        };
        Ok(Highlight {
            kind: text("kind")?,
            values: v
                .get("values")
                .and_then(Value::as_array)
                .ok_or("highlight rule missing values")?
                .iter()
                .map(|x| {
                    x.as_str()
                        .map(str::to_owned)
                        .ok_or("highlight value must be a string")
                })
                .collect::<Result<_, _>>()?,
            style: text("style")?,
            stop_if_true: v
                .get("stopIfTrue")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }
}

/// First cell of `range`, the cell a text rule's formula is written against.
fn anchor_of(ranges: &[CellRange]) -> String {
    let (row, col) = top_left(ranges).unwrap_or((0, 0));
    format_address(&CellAddress { row, col })
}

/// One authored edit of a sheet's conditional formatting.
#[derive(Debug, Clone, PartialEq)]
pub enum CfOp {
    /// Apply preset `preset` over `range` (A1 range, e.g. `B2:B20`).
    Add { range: String, preset: String },
    /// Apply a value-based highlight rule over `range`.
    Highlight { range: String, rule: Highlight },
    /// Remove rules from `range`, or from the whole sheet when `None`.
    Clear { range: Option<String> },
}

impl CfOp {
    pub fn to_json(&self) -> Value {
        match self {
            CfOp::Add { range, preset } => json!({"op": "add", "range": range, "preset": preset}),
            CfOp::Highlight { range, rule } => {
                json!({"op": "highlight", "range": range, "rule": rule.to_json()})
            }
            CfOp::Clear { range } => json!({"op": "clear", "range": range}),
        }
    }

    pub fn from_json(v: &Value) -> Result<CfOp, String> {
        let text = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
        match v.get("op").and_then(|x| x.as_str()) {
            Some("add") => Ok(CfOp::Add {
                range: text("range").ok_or("cf add op missing range")?,
                preset: text("preset").ok_or("cf add op missing preset")?,
            }),
            Some("highlight") => Ok(CfOp::Highlight {
                range: text("range").ok_or("cf highlight op missing range")?,
                rule: Highlight::from_json(v.get("rule").ok_or("cf highlight op missing rule")?)?,
            }),
            Some("clear") => Ok(CfOp::Clear {
                range: text("range"),
            }),
            other => Err(format!("unknown cf op {other:?}")),
        }
    }
}

fn rule_priority(rule: &ConditionalRule) -> i32 {
    match rule {
        ConditionalRule::CellIs { priority, .. }
        | ConditionalRule::Expression { priority, .. }
        | ConditionalRule::ColorScale { priority, .. }
        | ConditionalRule::DataBar { priority, .. }
        | ConditionalRule::IconSet { priority, .. }
        | ConditionalRule::Text { priority, .. }
        | ConditionalRule::Top10 { priority, .. }
        | ConditionalRule::AboveAverage { priority, .. }
        | ConditionalRule::UniqueDup { priority, .. }
        | ConditionalRule::Other { priority, .. } => *priority,
    }
}

fn intersects(a: &CellRange, b: &CellRange) -> bool {
    a.start.row <= b.end.row
        && b.start.row <= a.end.row
        && a.start.col <= b.end.col
        && b.start.col <= a.end.col
}

/// `range` minus `cut`, as up to four rectangles.
fn subtract(range: &CellRange, cut: &CellRange) -> Vec<CellRange> {
    if !intersects(range, cut) {
        return vec![range.clone()];
    }
    let at = |row, col| CellAddress { row, col };
    let mut out = Vec::new();
    if range.start.row < cut.start.row {
        out.push(CellRange {
            start: range.start,
            end: at(cut.start.row - 1, range.end.col),
        });
    }
    if range.end.row > cut.end.row {
        out.push(CellRange {
            start: at(cut.end.row + 1, range.start.col),
            end: range.end,
        });
    }
    let (top, bottom) = (
        range.start.row.max(cut.start.row),
        range.end.row.min(cut.end.row),
    );
    if range.start.col < cut.start.col {
        out.push(CellRange {
            start: at(top, range.start.col),
            end: at(bottom, cut.start.col - 1),
        });
    }
    if range.end.col > cut.end.col {
        out.push(CellRange {
            start: at(top, cut.end.col + 1),
            end: at(bottom, range.end.col),
        });
    }
    out
}

fn top_left(ranges: &[CellRange]) -> Option<(u32, u32)> {
    ranges
        .iter()
        .map(|r| r.start.row)
        .min()
        .zip(ranges.iter().map(|r| r.start.col).min())
}

/// Ranges left after clearing `cut` (the whole sheet when `None`); `None` when nothing is left.
fn clip(ranges: &[CellRange], cut: Option<&[CellRange]>) -> Option<Vec<CellRange>> {
    let cut = cut?;
    let mut left = ranges.to_vec();
    for c in cut {
        left = left.iter().flat_map(|r| subtract(r, c)).collect();
    }
    (!left.is_empty()).then_some(left)
}

fn sqref_of(ranges: &[CellRange]) -> String {
    ranges
        .iter()
        .map(format_range)
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_target(range: &str) -> Result<Vec<CellRange>, String> {
    let parsed = parse_sqref(range);
    if parsed.is_empty() {
        Err(format!("bad conditional-format range {range:?}"))
    } else {
        Ok(parsed)
    }
}

fn is_anchored(rule: &ConditionalRule) -> bool {
    matches!(
        rule,
        ConditionalRule::Expression { .. } | ConditionalRule::Text { .. }
    )
}

fn next_priority(blocks: &[ConditionalFormat]) -> i32 {
    blocks
        .iter()
        .flat_map(|b| b.rules.iter().map(rule_priority))
        .max()
        .unwrap_or(0)
        + 1
}

/// The painter's blocks after `ops`: `base` is the model as opened.
pub fn apply_ops(
    base: &[ConditionalFormat],
    ops: &[CfOp],
) -> Result<Vec<ConditionalFormat>, String> {
    let mut blocks = base.to_vec();
    for op in ops {
        match op {
            CfOp::Add { range, preset: id } => {
                let preset = preset(id)
                    .ok_or_else(|| format!("unknown conditional-format preset {id:?}"))?;
                let ranges = parse_target(range)?;
                let priority = next_priority(&blocks);
                blocks.push(ConditionalFormat {
                    ranges,
                    rules: vec![preset.model_rule(priority)?],
                });
            }
            CfOp::Highlight { range, rule } => {
                let ranges = parse_target(range)?;
                let priority = next_priority(&blocks);
                let anchor = anchor_of(&ranges);
                blocks.push(ConditionalFormat {
                    ranges,
                    rules: vec![rule.model_rule(priority, &anchor)?],
                });
            }
            CfOp::Clear { range } => {
                let cut = range.as_deref().map(parse_target).transpose()?;
                let mut next = Vec::with_capacity(blocks.len());
                for block in blocks {
                    let Some(left) = clip(&block.ranges, cut.as_deref()) else {
                        continue;
                    };
                    if left != block.ranges
                        && block.rules.iter().any(is_anchored)
                        && top_left(&left) != top_left(&block.ranges)
                    {
                        return Err(
                            "A formula rule is anchored to its first cell; clear the whole range it covers"
                                .into(),
                        );
                    }
                    next.push(ConditionalFormat {
                        ranges: left,
                        rules: block.rules,
                    });
                }
                blocks = next;
            }
        }
    }
    Ok(blocks)
}

/// Highest `priority="N"` in a worksheet part, so new rules rank below every rule it carries.
pub fn max_priority(sheet_xml: &str) -> i32 {
    let mut max = 0;
    let mut rest = sheet_xml;
    while let Some(at) = rest.find(" priority=\"") {
        rest = &rest[at + " priority=\"".len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(n) = digits.parse::<i32>() {
            max = max.max(n);
        }
    }
    max
}

/// `dxf` markup the ops add, in the order their `dxfId`s are assigned.
pub fn dxfs_for(ops: &[CfOp]) -> Vec<&'static str> {
    ops.iter()
        .filter_map(|op| match op {
            CfOp::Add { preset: id, .. } => preset(id).and_then(|p| p.dxf_xml()),
            CfOp::Highlight { rule, .. } => rule.dxf_xml().ok(),
            CfOp::Clear { .. } => None,
        })
        .collect()
}

fn block_sqref(block: &str) -> Option<(usize, usize)> {
    let tag_end = block.find('>')?;
    let at = block[..tag_end].find(" sqref=\"")? + " sqref=\"".len();
    let len = block[at..tag_end].find('"')?;
    Some((at, at + len))
}

/// Carried `conditionalFormatting` blocks after `ops`. Blocks the ops leave alone are returned
/// unchanged; a trimmed block only has its `sqref` rewritten. `first_dxf` is the `dxfId` of the
/// first styled preset in `ops` and `base_priority` the highest priority already in the part.
pub fn rewrite_blocks(
    blocks: Vec<String>,
    ops: &[CfOp],
    first_dxf: usize,
    base_priority: i32,
) -> Result<Vec<String>, String> {
    let mut blocks = blocks;
    let (mut next_dxf, mut priority) = (first_dxf, base_priority);
    for op in ops {
        match op {
            CfOp::Add { range, preset: id } => {
                let preset = preset(id)
                    .ok_or_else(|| format!("unknown conditional-format preset {id:?}"))?;
                let ranges = parse_target(range)?;
                priority += 1;
                blocks.push(format!(
                    "<conditionalFormatting sqref=\"{}\">{}</conditionalFormatting>",
                    sqref_of(&ranges),
                    preset.rule_xml(priority, next_dxf)
                ));
                if preset.dxf_xml().is_some() {
                    next_dxf += 1;
                }
            }
            CfOp::Highlight { range, rule } => {
                let ranges = parse_target(range)?;
                priority += 1;
                blocks.push(format!(
                    "<conditionalFormatting sqref=\"{}\">{}</conditionalFormatting>",
                    sqref_of(&ranges),
                    rule.rule_xml(priority, next_dxf, &anchor_of(&ranges))?
                ));
                next_dxf += 1;
            }
            CfOp::Clear { range } => {
                let cut = range.as_deref().map(parse_target).transpose()?;
                let mut next = Vec::with_capacity(blocks.len());
                for block in blocks {
                    let Some((from, to)) = block_sqref(&block) else {
                        next.push(block);
                        continue;
                    };
                    let ranges = parse_sqref(&block[from..to]);
                    match clip(&ranges, cut.as_deref()) {
                        None => {}
                        Some(left) if left == ranges => next.push(block),
                        Some(left) => next.push(format!(
                            "{}{}{}",
                            &block[..from],
                            sqref_of(&left),
                            &block[to..]
                        )),
                    }
                }
                blocks = next;
            }
        }
    }
    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::parse_range;

    fn r(s: &str) -> CellRange {
        parse_range(s).expect("range")
    }

    #[test]
    fn clear_inside_a_block_leaves_the_rest_of_the_block_covered() {
        // Catches: Clear Rules from a selection in the middle of a block dropping the whole block
        // (or leaving the selection covered) instead of cutting the selection out of it.
        let left = subtract(&r("A1:C3"), &r("B2"));
        let mut cells = std::collections::BTreeSet::new();
        for part in &left {
            for row in part.start.row..=part.end.row {
                for col in part.start.col..=part.end.col {
                    assert!(cells.insert((row, col)), "pieces overlap at {row},{col}");
                }
            }
        }
        assert_eq!(cells.len(), 8);
        assert!(!cells.contains(&(1, 1)));
    }

    #[test]
    fn every_preset_paints_through_the_same_reader_the_file_path_uses() {
        // Catches: a preset whose generated cfRule the reader drops (unknown type or attribute),
        // which would save fine but never paint.
        for id in [
            "top10-items",
            "bottom10-percent",
            "above-average",
            "below-average",
            "duplicate",
            "unique",
            "bar-blue",
            "bar-purple",
            "scale-gyr",
            "scale-wr",
            "icons-3arrows",
            "icons-5quarters",
        ] {
            let rule = preset(id).expect(id).model_rule(1).expect(id);
            assert!(!matches!(rule, ConditionalRule::Other { .. }), "{id}");
        }
    }

    #[test]
    fn new_rules_rank_below_carried_rules() {
        // Catches: an authored rule reusing priority 1 and overriding a rule the file already had.
        let ops = [CfOp::Add {
            range: "A1:A9".into(),
            preset: "bar-blue".into(),
        }];
        let out = rewrite_blocks(
            Vec::new(),
            &ops,
            0,
            max_priority(" priority=\"4\" priority=\"2\""),
        )
        .unwrap();
        assert!(out[0].contains("priority=\"5\""), "{}", out[0]);
    }

    fn hl(kind: &str, values: &[&str]) -> Highlight {
        Highlight {
            kind: kind.into(),
            values: values.iter().map(|v| (*v).to_owned()).collect(),
            style: "light-red".into(),
            stop_if_true: false,
        }
    }

    #[test]
    fn highlight_rules_paint_and_save_the_same_rule() {
        // Catches: a Highlight Cells rule whose saved cfRule differs from the one painted (operator,
        // operand quoting, or the first-cell anchor of a text formula), so reopen looks different.
        let cases = [
            (
                hl("greaterThan", &["10"]),
                "operator=\"greaterThan\"><formula>10</formula>",
            ),
            (
                hl("between", &["1", "=B1"]),
                "<formula>1</formula><formula>B1</formula>",
            ),
            (
                hl("equal", &["a\"b"]),
                "<formula>&quot;a&quot;&quot;b&quot;</formula>",
            ),
            (
                hl("containsText", &["x"]),
                "text=\"x\"><formula>NOT(ISERROR(SEARCH(&quot;x&quot;,C3)))</formula>",
            ),
        ];
        for (rule, saved) in cases {
            let ops = [CfOp::Highlight {
                range: "C3:D9".into(),
                rule: rule.clone(),
            }];
            let blocks = rewrite_blocks(Vec::new(), &ops, 4, 7).unwrap();
            assert!(
                blocks[0].contains("dxfId=\"4\" priority=\"8\""),
                "{}",
                blocks[0]
            );
            assert!(blocks[0].contains(saved), "{saved} in {}", blocks[0]);
            let model = apply_ops(&[], &ops).unwrap();
            assert!(!matches!(model[0].rules[0], ConditionalRule::Other { .. }));
            assert_eq!(dxfs_for(&ops).len(), 1);
        }
        assert!(rewrite_blocks(
            Vec::new(),
            &[CfOp::Highlight {
                range: "A1".into(),
                rule: hl("between", &["1"])
            }],
            0,
            0
        )
        .is_err());
    }

    #[test]
    fn clear_keeps_untouched_blocks_byte_identical() {
        // Catches: Clear Rules re-serialising blocks it did not change (round-trip must be identical).
        let keep = "<conditionalFormatting sqref=\"E1:E5\" xr:uid=\"{X}\"><cfRule type=\"dataBar\" priority=\"1\"><dataBar><cfvo type=\"min\"/></dataBar></cfRule></conditionalFormatting>".to_owned();
        let cut = "<conditionalFormatting sqref=\"A1:A5 C1:C5\"><cfRule type=\"top10\" priority=\"2\"/></conditionalFormatting>".to_owned();
        let ops = [CfOp::Clear {
            range: Some("A1:A5".into()),
        }];
        let out = rewrite_blocks(vec![keep.clone(), cut], &ops, 0, 2).unwrap();
        assert_eq!(out[0], keep);
        assert!(out[1].contains("sqref=\"C1:C5\""), "{}", out[1]);
    }

    #[test]
    fn highlight_add_keeps_untouched_blocks_byte_identical() {
        // Catches: adding a Highlight Cells rule re-serialising blocks it did not touch.
        let keep = "<conditionalFormatting sqref=\"E1:E5\" xr:uid=\"{X}\"><cfRule type=\"dataBar\" priority=\"1\"><dataBar><cfvo type=\"min\"/></dataBar></cfRule></conditionalFormatting>".to_owned();
        let ops = [CfOp::Highlight {
            range: "B1:B5".into(),
            rule: hl("greaterThan", &["10"]),
        }];
        let out = rewrite_blocks(vec![keep.clone()], &ops, 0, 1).unwrap();
        assert_eq!(out[0], keep);
        assert_eq!(out.len(), 2);
        assert!(out[1].contains("sqref=\"B1:B5\""), "{}", out[1]);
        assert!(out[1].contains("cellIs"), "{}", out[1]);
    }
}
