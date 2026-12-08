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

use crate::address::{parse_range, MAX_COL, MAX_ROW};
use crate::model::{Border, BorderEdge, CellAddress, CellRange, Color};
use crate::styles::style_at;

use super::cells::{arg_u32, ensure_cell, get_cell, host_mut, prune_cell, set_style_id, sheet_err};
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
    "thick-bottom",
    "top-bottom",
    "none",
];

/// Which of a cell's sides lie on the selection's perimeter.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Sides {
    top: bool,
    bottom: bool,
    left: bool,
    right: bool,
}

/// A line weight a preset draws (`Clear` removes the edge).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Pen {
    Clear,
    Thin,
    Thick,
    Double,
}

/// What a preset writes to one cell: `None` leaves a side alone.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
struct Writes {
    top: Option<Pen>,
    bottom: Option<Pen>,
    left: Option<Pen>,
    right: Option<Pen>,
    /// No Border also drops diagonals; a mirrored edge on a neighbour never does.
    clear_diagonals: bool,
}

fn edge(pen: Pen, color: &Color) -> Option<BorderEdge> {
    let style = match pen {
        Pen::Clear => return None,
        Pen::Thin => "thin",
        Pen::Thick => "thick",
        Pen::Double => "double",
    };
    Some(BorderEdge {
        style: style.to_owned(),
        color: Some(color.clone()),
    })
}

/// The edges `preset` writes on a cell whose perimeter sides are `s`.
fn preset_writes(preset: &str, s: Sides) -> Writes {
    let mut w = Writes::default();
    let on = |when: bool, pen: Pen| when.then_some(pen);
    match preset {
        "all" => {
            w.top = Some(Pen::Thin);
            w.bottom = Some(Pen::Thin);
            w.left = Some(Pen::Thin);
            w.right = Some(Pen::Thin);
        }
        "outside" | "thick-outside" => {
            let pen = if preset == "outside" {
                Pen::Thin
            } else {
                Pen::Thick
            };
            w.top = on(s.top, pen);
            w.bottom = on(s.bottom, pen);
            w.left = on(s.left, pen);
            w.right = on(s.right, pen);
        }
        "bottom" => w.bottom = on(s.bottom, Pen::Thin),
        "bottom-double" => w.bottom = on(s.bottom, Pen::Double),
        "thick-bottom" => w.bottom = on(s.bottom, Pen::Thick),
        "top" => w.top = on(s.top, Pen::Thin),
        "top-bottom" => {
            w.top = on(s.top, Pen::Thin);
            w.bottom = on(s.bottom, Pen::Thin);
        }
        "left" => w.left = on(s.left, Pen::Thin),
        "right" => w.right = on(s.right, Pen::Thin),
        "none" => {
            w.top = Some(Pen::Clear);
            w.bottom = Some(Pen::Clear);
            w.left = Some(Pen::Clear);
            w.right = Some(Pen::Clear);
            w.clear_diagonals = true;
        }
        _ => {}
    }
    w
}

/// `base` with `w` drawn; `None` when nothing changes.
fn with_writes(base: &Border, w: Writes, color: &Color) -> Option<Border> {
    let mut b = base.clone();
    if let Some(p) = w.top {
        b.top = edge(p, color);
    }
    if let Some(p) = w.bottom {
        b.bottom = edge(p, color);
    }
    if let Some(p) = w.left {
        b.left = edge(p, color);
    }
    if let Some(p) = w.right {
        b.right = edge(p, color);
    }
    if w.clear_diagonals {
        b.diagonal = None;
        b.diagonal_up = None;
        b.diagonal_down = None;
    }
    (b != *base).then_some(b)
}

fn pen_color(color: Option<&str>) -> Result<Color, EditError> {
    let rgb = match color {
        None => None,
        Some(c) if c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Some(format!("FF{}", c.to_ascii_uppercase()))
        }
        Some(c) => {
            return Err(EditError::Other {
                message: format!("bad border colour {c}: expected RRGGBB"),
            })
        }
    };
    Ok(Color {
        auto: rgb.is_none().then_some(true),
        rgb,
        theme: None,
        tint: None,
        indexed: None,
    })
}

/// Restyle one cell with `w`, interning through `memo` ((old style, writes) -> new style).
fn restyle(
    host: &mut XlsxHost,
    sheet_index: u32,
    (row, col): (u32, u32),
    w: Writes,
    color: &Color,
    memo: &mut HashMap<(u32, Writes), u32>,
) -> Result<(), EditError> {
    let old = {
        let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
        get_cell(sheet, row, col).and_then(|c| c.style_id)
    };
    let old_id = old.unwrap_or(0);
    let next = match memo.get(&(old_id, w)) {
        Some(&n) => n,
        None => {
            let base = style_at(&host.workbook.styles, old).clone();
            let n = match with_writes(&base.border, w, color) {
                Some(border) => {
                    let mut style = base;
                    style.border = border;
                    intern_style(&mut host.workbook.styles, &mut host.style_cache, style)
                }
                None => old_id,
            };
            memo.insert((old_id, w), n);
            n
        }
    };
    if next == old_id {
        return Ok(());
    }
    host.mark_touched(sheet_index, row, col);
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    let cell = ensure_cell(sheet, row, col);
    set_style_id(cell, next);
    prune_cell(sheet, row, col);
    Ok(())
}

/// Draws `preset` over each of `ranges` (a multi-range selection outlines every range itself).
/// `color` is `RRGGBB`; `None` is automatic.
///
/// Like Excel, an edge on the selection's perimeter is also written on the cell across it
/// (Bottom on A1 sets A2's top), so a shared edge has one style and Outside/No Border never leave
/// a stale line from the neighbour behind.
pub fn apply_border_preset(
    host: &mut XlsxHost,
    sheet_index: u32,
    ranges: &[CellRange],
    preset: &str,
    color: Option<&str>,
) -> Result<(), EditError> {
    if !BORDER_PRESETS.contains(&preset) {
        return Err(EditError::Other {
            message: format!("unknown border preset {preset}"),
        });
    }
    if ranges.is_empty() {
        return Err(EditError::Other {
            message: "applyBorders needs at least one range".into(),
        });
    }
    let color = pen_color(color)?;
    // (old style id, writes) -> new style id: a big range interns a handful of styles.
    let mut memo: HashMap<(u32, Writes), u32> = HashMap::new();
    for range in ranges {
        let (r0, r1) = (
            range.start.row.min(range.end.row),
            range.start.row.max(range.end.row),
        );
        let (c0, c1) = (
            range.start.col.min(range.end.col),
            range.start.col.max(range.end.col),
        );
        for row in r0..=r1 {
            for col in c0..=c1 {
                let sides = Sides {
                    top: row == r0,
                    bottom: row == r1,
                    left: col == c0,
                    right: col == c1,
                };
                let w = preset_writes(preset, sides);
                restyle(host, sheet_index, (row, col), w, &color, &mut memo)?;
            }
        }
        // The cells across the perimeter take the matching edge.
        let across = |from: (u32, u32), side: Sides, w: Writes| -> Vec<((u32, u32), Writes)> {
            let mut out = Vec::new();
            let (row, col) = from;
            if side.top && row > 0 && w.top.is_some() {
                out.push((
                    (row - 1, col),
                    Writes {
                        bottom: w.top,
                        ..Writes::default()
                    },
                ));
            }
            if side.bottom && row < MAX_ROW && w.bottom.is_some() {
                out.push((
                    (row + 1, col),
                    Writes {
                        top: w.bottom,
                        ..Writes::default()
                    },
                ));
            }
            if side.left && col > 0 && w.left.is_some() {
                out.push((
                    (row, col - 1),
                    Writes {
                        right: w.left,
                        ..Writes::default()
                    },
                ));
            }
            if side.right && col < MAX_COL && w.right.is_some() {
                out.push((
                    (row, col + 1),
                    Writes {
                        left: w.right,
                        ..Writes::default()
                    },
                ));
            }
            out
        };
        for row in r0..=r1 {
            for col in c0..=c1 {
                if row != r0 && row != r1 && col != c0 && col != c1 {
                    continue;
                }
                let sides = Sides {
                    top: row == r0,
                    bottom: row == r1,
                    left: col == c0,
                    right: col == c1,
                };
                for (at, w) in across((row, col), sides, preset_writes(preset, sides)) {
                    restyle(host, sheet_index, at, w, &color, &mut memo)?;
                }
            }
        }
    }
    host.dirty_sheets.insert(sheet_index);
    host.styles_dirty = true;
    Ok(())
}

/// `range` grown by one cell on every side (clamped to the sheet): the cells a border can touch.
pub fn grown_range(range: &str) -> Option<String> {
    let r = parse_range(range)?;
    let grown = CellRange {
        start: CellAddress {
            row: r.start.row.min(r.end.row).saturating_sub(1),
            col: r.start.col.min(r.end.col).saturating_sub(1),
        },
        end: CellAddress {
            row: (r.start.row.max(r.end.row) + 1).min(MAX_ROW),
            col: (r.start.col.max(r.end.col) + 1).min(MAX_COL),
        },
    };
    Some(crate::format_range(&grown))
}

/// Register `applyBorders`: `{ sheet, ranges | range, preset, color? }`, one undo step per call.
pub fn register_border_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("applyBorders", "applyBorders").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            let text = |key: &str| args.get(key).and_then(Value::as_str);
            let mut specs: Vec<&str> = Vec::new();
            match args.get("ranges") {
                Some(Value::Array(list)) => {
                    for item in list {
                        specs.push(item.as_str().ok_or_else(|| EditError::Other {
                            message: "applyBorders ranges must be strings".into(),
                        })?);
                    }
                }
                Some(_) => {
                    return Err(EditError::Other {
                        message: "applyBorders ranges must be an array".into(),
                    })
                }
                None => specs.extend(text("range")),
            }
            let mut ranges = Vec::with_capacity(specs.len());
            for spec in specs {
                ranges.push(parse_range(spec).ok_or_else(|| EditError::Other {
                    message: format!("bad range {spec}"),
                })?);
            }
            let preset = text("preset").ok_or_else(|| EditError::Other {
                message: "applyBorders missing preset".into(),
            })?;
            apply_border_preset(h, sheet, &ranges, preset, text("color"))?;
            Ok(ChangeSet::new(ChangeKind::Format, "applyBorders").with_sheet(sheet))
        }),
    );
}
