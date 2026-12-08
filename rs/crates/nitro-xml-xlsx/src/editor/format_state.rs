// SPDX-License-Identifier: MIT
//! What the Format Cells dialog (Alignment, Font and Fill tabs) shows when it opens: for every property the value
//! all selected cells share, or `{"mixed": true}` when they differ. Excel leaves a mixed field indeterminate and
//! applies only the fields the person changed, so the dialog needs to tell the two apart.

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};

use crate::address::parse_range;
use crate::edit::host::XlsxHost;
use crate::model::{Border, BorderEdge, CellRange, CellStyle, Color, Fill};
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

/// One edge as the dialog shows it: `null` (none) or its style and colour (`RRGGBB`, `null` for automatic).
fn edge_json(host: &XlsxHost, edge: Option<&BorderEdge>) -> Value {
    match edge {
        None => Value::Null,
        Some(e) => {
            json!({ "style": e.style, "color": hex(host, e.color.as_ref().filter(|c| c.auto != Some(true))) })
        }
    }
}

/// What every selected cell shares on one edge: `{"v": null | edge}` or `{"mixed": true}`.
fn shared_edge<'a>(host: &XlsxHost, edges: impl Iterator<Item = Option<&'a BorderEdge>>) -> Value {
    let mut edges = edges;
    let Some(first) = edges.next() else {
        return json!({ "v": null });
    };
    if edges.all(|e| e == first) {
        json!({ "v": edge_json(host, first) })
    } else {
        json!({ "mixed": true })
    }
}

/// The Border tab: the state of each edge of the selection, `rows` and `cols` (Inside needs more than one of
/// either). An edge shows as set only when every cell it covers has the same line there. A selection too large
/// to read cell by cell (whole rows or columns) shows every edge as none when nothing in it has a border, and
/// as mixed otherwise.
fn border_state(host: &XlsxHost, sheet: u32, range: &CellRange) -> Value {
    let (r0, r1, c0, c1) = (
        range.start.row,
        range.end.row,
        range.start.col,
        range.end.col,
    );
    let (rows, cols) = (r1 - r0 + 1, c1 - c0 + 1);
    let mut out = Map::new();
    out.insert("rows".into(), json!(rows));
    out.insert("cols".into(), json!(cols));
    let Ok(ws) = host.sheet(sheet) else {
        return Value::Object(out);
    };
    let styles = &host.workbook.styles;
    let area = u64::from(rows) * u64::from(cols);
    let names = [
        "top",
        "bottom",
        "left",
        "right",
        "insideHorizontal",
        "insideVertical",
        "diagonalUp",
        "diagonalDown",
    ];
    if area > crate::edit::cells::FORMAT_CELL_CAP {
        let mut ids: BTreeSet<u32> = BTreeSet::new();
        ids.insert(0);
        ids.extend(
            ws.cells
                .iter()
                .filter(|c| (r0..=r1).contains(&c.row) && (c0..=c1).contains(&c.col))
                .map(|c| c.style_id.unwrap_or(0)),
        );
        ids.extend(
            ws.row_info
                .iter()
                .filter(|(r, _)| (r0..=r1).contains(r))
                .filter_map(|(_, i)| i.style_id),
        );
        ids.extend(
            ws.columns
                .iter()
                .filter(|c| c.min <= c1 && c.max >= c0)
                .filter_map(|c| c.style_id),
        );
        let bare = ids.iter().all(|id| {
            let b = &style_at(styles, Some(*id)).border;
            [&b.top, &b.bottom, &b.left, &b.right, &b.diagonal]
                .iter()
                .all(|e| e.is_none())
        });
        for n in names {
            out.insert(
                n.into(),
                if bare {
                    json!({ "v": null })
                } else {
                    json!({ "mixed": true })
                },
            );
        }
        return Value::Object(out);
    }
    let border_at = |row: u32, col: u32| -> &Border {
        let id = crate::edit::cells::cell_style_id(ws, row, col);
        &style_at(styles, id).border
    };
    let each =
        |rr: std::ops::RangeInclusive<u32>, cc: std::ops::RangeInclusive<u32>| -> Vec<&Border> {
            rr.flat_map(|r| cc.clone().map(move |c| (r, c)))
                .map(|(r, c)| border_at(r, c))
                .collect()
        };
    let mut put = |name: &str, v: Value| {
        out.insert(name.into(), v);
    };
    let top = each(r0..=r0, c0..=c1);
    put("top", shared_edge(host, top.iter().map(|b| b.top.as_ref())));
    let bottom = each(r1..=r1, c0..=c1);
    put(
        "bottom",
        shared_edge(host, bottom.iter().map(|b| b.bottom.as_ref())),
    );
    let left = each(r0..=r1, c0..=c0);
    put(
        "left",
        shared_edge(host, left.iter().map(|b| b.left.as_ref())),
    );
    let right = each(r0..=r1, c1..=c1);
    put(
        "right",
        shared_edge(host, right.iter().map(|b| b.right.as_ref())),
    );
    // Neighbouring cells share a line: both sides of it must show the same edge.
    if rows > 1 {
        let upper = each(r0..=r1 - 1, c0..=c1);
        let lower = each(r0 + 1..=r1, c0..=c1);
        put(
            "insideHorizontal",
            shared_edge(
                host,
                upper
                    .iter()
                    .map(|b| b.bottom.as_ref())
                    .chain(lower.iter().map(|b| b.top.as_ref())),
            ),
        );
    } else {
        put("insideHorizontal", json!({ "v": null }));
    }
    if cols > 1 {
        let before = each(r0..=r1, c0..=c1 - 1);
        let after = each(r0..=r1, c0 + 1..=c1);
        put(
            "insideVertical",
            shared_edge(
                host,
                before
                    .iter()
                    .map(|b| b.right.as_ref())
                    .chain(after.iter().map(|b| b.left.as_ref())),
            ),
        );
    } else {
        put("insideVertical", json!({ "v": null }));
    }
    let all = each(r0..=r1, c0..=c1);
    put(
        "diagonalUp",
        shared_edge(
            host,
            all.iter().map(|b| {
                (b.diagonal_up == Some(true))
                    .then_some(b.diagonal.as_ref())
                    .flatten()
            }),
        ),
    );
    put(
        "diagonalDown",
        shared_edge(
            host,
            all.iter().map(|b| {
                (b.diagonal_down == Some(true))
                    .then_some(b.diagonal.as_ref())
                    .flatten()
            }),
        ),
    );
    Value::Object(out)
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
        // Cells are locked unless the file says otherwise, and visible formulas unless it hides them.
        (
            "locked",
            Box::new(|s| json!(s.protection.as_ref().and_then(|p| p.locked) != Some(false))),
        ),
        (
            "hidden",
            Box::new(|s| json!(s.protection.as_ref().and_then(|p| p.hidden) == Some(true))),
        ),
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
    out.insert("border".into(), border_state(host, target.sheet, &range));
    Value::Object(out)
}
