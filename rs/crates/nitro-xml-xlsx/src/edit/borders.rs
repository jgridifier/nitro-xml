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
use super::style_check::check_color;
use super::style_patch::{color_from_json, intern_style};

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
    /// No Border also drops diagonals.
    clear_diagonals: bool,
}

/// What the Borders menu draws with: the Line Color and, when Line Style was picked, the style that replaces the plain
/// (thin) line. The presets that name their own weight (Thick, Double) keep it, as in Excel.
pub struct Ink {
    color: Color,
    line_style: Option<String>,
}

fn edge(pen: Pen, ink: &Ink) -> Option<BorderEdge> {
    let style = match pen {
        Pen::Clear => return None,
        Pen::Thin => ink.line_style.as_deref().unwrap_or("thin"),
        Pen::Thick => "thick",
        Pen::Double => "double",
    };
    Some(BorderEdge {
        style: style.to_owned(),
        color: Some(ink.color.clone()),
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
fn with_writes(base: &Border, w: Writes, ink: &Ink) -> Option<Border> {
    let mut b = base.clone();
    if let Some(p) = w.top {
        b.top = edge(p, ink);
    }
    if let Some(p) = w.bottom {
        b.bottom = edge(p, ink);
    }
    if let Some(p) = w.left {
        b.left = edge(p, ink);
    }
    if let Some(p) = w.right {
        b.right = edge(p, ink);
    }
    if w.clear_diagonals {
        b.diagonal = None;
        b.diagonal_up = None;
        b.diagonal_down = None;
    }
    (b != *base).then_some(b)
}

/// `base` with `preset` drawn for a cell whose perimeter sides are `s`; `None` when nothing changes.
pub(super) fn with_preset(base: &Border, preset: &str, s: Sides, ink: &Ink) -> Option<Border> {
    with_writes(base, preset_writes(preset, s), ink)
}

impl Ink {
    /// `color`: `None` is automatic, a string is `RRGGBB`, an object is `{rgb}` / `{theme, tint?}`.
    /// `line_style`: one of [`LINE_STYLES`]. Anything else is refused.
    pub fn new(color: Option<&Value>, line_style: Option<&str>) -> Result<Ink, EditError> {
        let color = match color {
            None | Some(Value::Null) => Color {
                auto: Some(true),
                rgb: None,
                theme: None,
                tint: None,
                indexed: None,
            },
            Some(Value::String(c)) if c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()) => {
                Color {
                    auto: None,
                    rgb: Some(format!("FF{}", c.to_ascii_uppercase())),
                    theme: None,
                    tint: None,
                    indexed: None,
                }
            }
            Some(Value::String(c)) => {
                return Err(EditError::Other {
                    message: format!("bad border colour {c}: expected RRGGBB"),
                })
            }
            Some(obj @ Value::Object(_)) => {
                check_color("border colour", obj)
                    .map_err(|message| EditError::Other { message })?;
                color_from_json(obj).map_err(|message| EditError::Other { message })?
            }
            Some(_) => {
                return Err(EditError::Other {
                    message: "border colour must be RRGGBB or a colour object".into(),
                })
            }
        };
        if let Some(style) = line_style {
            if !super::border_spec::LINE_STYLES.contains(&style) {
                return Err(EditError::Other {
                    message: format!("unknown border line style {style}"),
                });
            }
        }
        Ok(Ink {
            color,
            line_style: line_style.map(str::to_owned),
        })
    }
}

/// Restyle one cell with `w`, interning through `memo` ((old style, writes) -> new style).
fn restyle(
    host: &mut XlsxHost,
    sheet_index: u32,
    (row, col): (u32, u32),
    w: Writes,
    ink: &Ink,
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
            let n = match with_writes(&base.border, w, ink) {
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
/// Only the cells inside each range are restyled, as the upstream engine does: a perimeter edge is
/// not copied onto the cell across it.
pub fn apply_border_preset(
    host: &mut XlsxHost,
    sheet_index: u32,
    ranges: &[CellRange],
    preset: &str,
    color: Option<&str>,
) -> Result<(), EditError> {
    let color = color.map(|c| Value::String(c.to_owned()));
    draw_borders(
        host,
        sheet_index,
        ranges,
        preset,
        &Ink::new(color.as_ref(), None)?,
    )
}

/// [`apply_border_preset`] with the full pen: a theme or `RRGGBB` colour and a line style.
pub fn draw_borders(
    host: &mut XlsxHost,
    sheet_index: u32,
    ranges: &[CellRange],
    preset: &str,
    ink: &Ink,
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
    // A block is drawn cell by cell, so one past the cap is refused before anything is written;
    // whole rows and columns are drawn through their row and column styles.
    let normal = |r: &CellRange| CellRange {
        start: crate::model::CellAddress {
            row: r.start.row.min(r.end.row),
            col: r.start.col.min(r.end.col),
        },
        end: crate::model::CellAddress {
            row: r.start.row.max(r.end.row),
            col: r.start.col.max(r.end.col),
        },
    };
    for range in ranges {
        if !is_whole_line(&normal(range)) {
            super::cells::refuse_over_cap(range, &crate::address::format_range(range), "Borders")?;
        }
    }
    // (old style id, writes) -> new style id: a big range interns a handful of styles.
    let mut memo: HashMap<(u32, Writes), u32> = HashMap::new();
    for range in ranges {
        let whole = normal(range);
        if is_whole_line(&whole) {
            super::border_lines::apply_border_lines(host, sheet_index, &whole, preset, ink)?;
            continue;
        }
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
                restyle(host, sheet_index, (row, col), w, ink, &mut memo)?;
            }
        }
    }
    host.dirty_sheets.insert(sheet_index);
    host.styles_dirty = true;
    Ok(())
}

/// Register `applyBorders`: `{ sheet, ranges | range, preset, color?, style? }`, one undo step per call.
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
            let ink = Ink::new(args.get("color"), text("style"))?;
            draw_borders(h, sheet, &ranges, preset, &ink)?;
            Ok(ChangeSet::new(ChangeKind::Format, "applyBorders").with_sheet(sheet))
        }),
    );
}
