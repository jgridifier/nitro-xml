// SPDX-License-Identifier: MIT
//! Excel's Home > Borders presets applied to a cell range (`applyBorders`).
//!
//! A preset is not one patch for every cell: Outside Borders touches only the
//! perimeter cells' outer edges, All Borders also draws the inner grid. Each cell's
//! style is rebuilt from its current one and interned, so the result lands in
//! `styles.xml` (`<borders>` plus `cellXfs`) like any other format edit.

use std::collections::HashMap;

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use crate::address::parse_range;
use crate::model::{Border, BorderEdge, CellRange, Color};
use crate::styles::style_at;

use super::cells::{arg_u32, ensure_cell, get_cell, host_mut, prune_cell, set_style_id, sheet_err};
use super::format_lines::{is_whole_line, Sides};
use super::host::XlsxHost;
use super::style_patch::intern_style;

/// The preset ids behind the Borders menu (`home.border-<id>`).
pub const BORDER_PRESETS: &[&str] = &[
    "all",
    "outside",
    "thick-outside",
    "bottom",
    "top",
    "left",
    "right",
    "bottom-double",
    "none",
];

fn edge(style: &str, color: &Color) -> Option<BorderEdge> {
    Some(BorderEdge {
        style: style.to_owned(),
        color: Some(color.clone()),
    })
}

/// `base` with `preset` drawn for a cell whose perimeter sides are `s`; `None` when nothing changes.
pub(super) fn with_preset(base: &Border, preset: &str, s: Sides, color: &Color) -> Option<Border> {
    let mut b = base.clone();
    match preset {
        "all" => {
            b.top = edge("thin", color);
            b.bottom = edge("thin", color);
            b.left = edge("thin", color);
            b.right = edge("thin", color);
        }
        "outside" | "thick-outside" => {
            let style = if preset == "outside" { "thin" } else { "thick" };
            if s.top {
                b.top = edge(style, color);
            }
            if s.bottom {
                b.bottom = edge(style, color);
            }
            if s.left {
                b.left = edge(style, color);
            }
            if s.right {
                b.right = edge(style, color);
            }
        }
        "bottom" if s.bottom => b.bottom = edge("thin", color),
        "bottom-double" if s.bottom => b.bottom = edge("double", color),
        "top" if s.top => b.top = edge("thin", color),
        "left" if s.left => b.left = edge("thin", color),
        "right" if s.right => b.right = edge("thin", color),
        "none" => {
            b.top = None;
            b.bottom = None;
            b.left = None;
            b.right = None;
            b.diagonal = None;
            b.diagonal_up = None;
            b.diagonal_down = None;
        }
        _ => {}
    }
    (b != *base).then_some(b)
}

/// Draws `preset` over `range`. `color` is `RRGGBB`; `None` is automatic.
pub fn apply_border_preset(
    host: &mut XlsxHost,
    sheet_index: u32,
    range: &CellRange,
    preset: &str,
    color: Option<&str>,
) -> Result<(), EditError> {
    if !BORDER_PRESETS.contains(&preset) {
        return Err(EditError::Other {
            message: format!("unknown border preset {preset}"),
        });
    }
    let color = match color {
        Some(rgb) => Color {
            rgb: Some(format!("FF{}", rgb.to_ascii_uppercase())),
            theme: None,
            tint: None,
            indexed: None,
            auto: None,
        },
        None => Color {
            rgb: None,
            theme: None,
            tint: None,
            indexed: None,
            auto: Some(true),
        },
    };
    let whole = CellRange {
        start: crate::model::CellAddress {
            row: range.start.row.min(range.end.row),
            col: range.start.col.min(range.end.col),
        },
        end: crate::model::CellAddress {
            row: range.start.row.max(range.end.row),
            col: range.start.col.max(range.end.col),
        },
    };
    if is_whole_line(&whole) {
        return super::border_lines::apply_border_lines(host, sheet_index, &whole, preset, &color);
    }
    let (r0, r1) = (
        range.start.row.min(range.end.row),
        range.start.row.max(range.end.row),
    );
    let (c0, c1) = (
        range.start.col.min(range.end.col),
        range.start.col.max(range.end.col),
    );
    // (old style id, perimeter sides) -> new style id: a big range interns a handful of styles.
    let mut memo: HashMap<(u32, Sides), u32> = HashMap::new();
    for row in r0..=r1 {
        for col in c0..=c1 {
            let sides = Sides {
                top: row == r0,
                bottom: row == r1,
                left: col == c0,
                right: col == c1,
            };
            let old = {
                let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
                get_cell(sheet, row, col).and_then(|c| c.style_id)
            };
            let old_id = old.unwrap_or(0);
            let next = match memo.get(&(old_id, sides)) {
                Some(&n) => n,
                None => {
                    let base = style_at(&host.workbook.styles, old).clone();
                    let n = match with_preset(&base.border, preset, sides, &color) {
                        Some(border) => {
                            let mut style = base;
                            style.border = border;
                            intern_style(&mut host.workbook.styles, &mut host.style_cache, style)
                        }
                        None => old_id,
                    };
                    memo.insert((old_id, sides), n);
                    n
                }
            };
            if next == old_id {
                continue;
            }
            host.mark_touched(sheet_index, row, col);
            let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
            let cell = ensure_cell(sheet, row, col);
            set_style_id(cell, next);
            prune_cell(sheet, row, col);
        }
    }
    host.dirty_sheets.insert(sheet_index);
    host.styles_dirty = true;
    Ok(())
}

/// Register `applyBorders`: `{ sheet, range, preset, color? }`, one undo step per call.
pub fn register_border_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("applyBorders", "applyBorders").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            let text = |key: &str| args.get(key).and_then(Value::as_str);
            let range_str = text("range").ok_or_else(|| EditError::Other {
                message: "applyBorders missing range".into(),
            })?;
            let range = parse_range(range_str).ok_or_else(|| EditError::Other {
                message: format!("bad range {range_str}"),
            })?;
            let preset = text("preset").ok_or_else(|| EditError::Other {
                message: "applyBorders missing preset".into(),
            })?;
            if !is_whole_line(&range) {
                super::cells::refuse_over_cap(&range, range_str, "Borders")?;
            }
            apply_border_preset(h, sheet, &range, preset, text("color"))?;
            Ok(ChangeSet::new(ChangeKind::Format, "applyBorders").with_sheet(sheet))
        }),
    );
}
