// SPDX-License-Identifier: MIT
//! What the Format Cells dialog (Alignment, Font and Fill tabs) shows when it opens: for every property the value
//! all selected cells share, or `{"mixed": true}` when they differ. Excel leaves a mixed field indeterminate and
//! applies only the fields the person changed, so the dialog needs to tell the two apart.

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};

use crate::address::parse_range;
use crate::edit::host::XlsxHost;
use crate::model::{CellRange, CellStyle, Color, Fill};
use crate::styles::style_at;
use crate::view::colors::resolve_color;

use super::SelectionTarget;

/// The styles of the selected cells without repeats, and the selection as one range.
fn selected_styles<'a>(
    host: &'a XlsxHost,
    target: &SelectionTarget,
) -> (Vec<&'a CellStyle>, CellRange) {
    let active = crate::model::CellAddress {
        row: target.row,
        col: target.col,
    };
    let range = parse_range(&target.range).unwrap_or(CellRange {
        start: active,
        end: active,
    });
    let (r0, r1) = (
        range.start.row.min(range.end.row),
        range.start.row.max(range.end.row),
    );
    let (c0, c1) = (
        range.start.col.min(range.end.col),
        range.start.col.max(range.end.col),
    );
    let area = u64::from(r1 - r0 + 1) * u64::from(c1 - c0 + 1);
    let mut ids = BTreeSet::new();
    let mut seen = 0u64;
    if let Ok(sheet) = host.sheet(target.sheet) {
        for c in &sheet.cells {
            if (r0..=r1).contains(&c.row) && (c0..=c1).contains(&c.col) {
                seen += 1;
                ids.insert(c.style_id.unwrap_or(0));
            }
        }
    }
    // Cells nobody stored have the default style.
    if seen < area {
        ids.insert(0);
    }
    let styles = ids
        .into_iter()
        .map(|id| style_at(&host.workbook.styles, Some(id)))
        .collect();
    (
        styles,
        CellRange {
            start: crate::model::CellAddress { row: r0, col: c0 },
            end: crate::model::CellAddress { row: r1, col: c1 },
        },
    )
}

fn merge_state(host: &XlsxHost, sheet: u32, range: &CellRange) -> Value {
    let Ok(ws) = host.sheet(sheet) else {
        return json!({ "v": false });
    };
    let hits = |m: &&CellRange| {
        m.start.row <= range.end.row
            && m.end.row >= range.start.row
            && m.start.col <= range.end.col
            && m.end.col >= range.start.col
    };
    let over: Vec<&CellRange> = ws.merges.iter().filter(hits).collect();
    match over.as_slice() {
        [] => json!({ "v": false }),
        [m] if **m == *range => json!({ "v": true }),
        // A selection that only touches a merge, or holds several, shows Excel's third state.
        _ => json!({ "mixed": true }),
    }
}

fn hex(host: &XlsxHost, color: Option<&Color>) -> Value {
    let palette: Vec<&str> = host
        .workbook
        .palette
        .as_deref()
        .map(|p| p.iter().map(String::as_str).collect())
        .unwrap_or_default();
    match resolve_color(color, &host.workbook.theme, None, &palette) {
        Some(h) => json!(h[h.len().saturating_sub(6)..].to_uppercase()),
        None => Value::Null,
    }
}

fn fill_value(host: &XlsxHost, fill: &Fill) -> Value {
    match fill {
        Fill::Gradient { .. } => json!({ "pattern": "gradient" }),
        Fill::Pattern {
            pattern,
            fg_color,
            bg_color,
        } => match pattern.as_str() {
            "none" => json!({ "pattern": "none", "background": null, "patternColor": null }),
            // A solid fill is drawn in its foreground colour.
            "solid" => json!({
                "pattern": "solid",
                "background": hex(host, fg_color.as_ref().or(bg_color.as_ref())),
                "patternColor": null,
            }),
            p => json!({
                "pattern": p,
                "background": hex(host, bg_color.as_ref()),
                "patternColor": hex(host, fg_color.as_ref()),
            }),
        },
    }
}

/// `{property: {"v": value} | {"mixed": true}}` over the selection.
pub(super) fn format_state(host: &XlsxHost, target: &SelectionTarget) -> Value {
    let (styles, range) = selected_styles(host, target);
    type Get<'a> = Box<dyn Fn(&CellStyle) -> Value + 'a>;
    let fields: Vec<(&str, Get)> = vec![
        ("name", Box::new(|s| json!(s.font.name))),
        ("size", Box::new(|s| json!(s.font.size))),
        ("bold", Box::new(|s| json!(s.font.bold == Some(true)))),
        ("italic", Box::new(|s| json!(s.font.italic == Some(true)))),
        (
            "underline",
            Box::new(|s| match s.font.underline.as_deref() {
                Some("none") | None => Value::Null,
                Some(u) => json!(u),
            }),
        ),
        ("strike", Box::new(|s| json!(s.font.strike == Some(true)))),
        (
            "vertAlign",
            Box::new(|s| match s.font.vert_align.as_deref() {
                Some(v @ ("superscript" | "subscript")) => json!(v),
                _ => Value::Null,
            }),
        ),
        ("color", Box::new(|s| hex(host, s.font.color.as_ref()))),
        (
            "horizontal",
            Box::new(
                |s| match s.alignment.as_ref().and_then(|a| a.horizontal.as_deref()) {
                    Some(h) if h != "general" => json!(h),
                    _ => Value::Null,
                },
            ),
        ),
        (
            "vertical",
            Box::new(|s| {
                json!(s
                    .alignment
                    .as_ref()
                    .and_then(|a| a.vertical.clone())
                    .unwrap_or_else(|| "bottom".into()))
            }),
        ),
        (
            "indent",
            Box::new(|s| json!(s.alignment.as_ref().and_then(|a| a.indent).unwrap_or(0.0))),
        ),
        (
            "wrapText",
            Box::new(|s| json!(s.alignment.as_ref().and_then(|a| a.wrap_text) == Some(true))),
        ),
        (
            "shrinkToFit",
            Box::new(|s| json!(s.alignment.as_ref().and_then(|a| a.shrink_to_fit) == Some(true))),
        ),
        (
            "textRotation",
            Box::new(|s| {
                json!(s
                    .alignment
                    .as_ref()
                    .and_then(|a| a.text_rotation)
                    .unwrap_or(0.0))
            }),
        ),
        ("fill", Box::new(|s| fill_value(host, &s.fill))),
    ];
    let mut out = Map::new();
    for (name, get) in &fields {
        let mut values = styles.iter().map(|s| get(s));
        let first = values.next().unwrap_or(Value::Null);
        let same = values.all(|v| v == first);
        out.insert(
            (*name).to_owned(),
            if same {
                json!({ "v": first })
            } else {
                json!({ "mixed": true })
            },
        );
    }
    out.insert("merge".into(), merge_state(host, target.sheet, &range));
    Value::Object(out)
}
