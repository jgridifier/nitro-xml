// SPDX-License-Identifier: MIT
//! The Format Cells Border tab as data: which edges of the selection to draw or clear, each with its line style
//! and colour. `border` of `formatCells` (and `applyStyle`) is an object of edges, every edge `null` (clear it) or
//! `{ "style": <line style>, "color"?: <colour> }`; an edge left out is not touched:
//!
//! - `top`, `bottom`, `left`, `right`: the selection's perimeter.
//! - `insideHorizontal`, `insideVertical`: the lines shared by neighbouring cells of the selection (both cells
//!   get the edge, as Excel stores it).
//! - `diagonalUp`, `diagonalDown`: every cell. The file keeps one diagonal line per cell, so when both are set
//!   they must be the same line.
//!
//! The whole spec is checked before any cell or style changes; every refusal has a code.

use std::collections::HashMap;

use nitro_xml_opc::edit::EditError;
use serde_json::Value;

use crate::model::{Border, BorderEdge, CellRange};
use crate::styles::style_at;

use super::cells::{base_style_id, ensure_cell, finish_lines, get_cell, prune_cell, set_style_id};
use super::format_lines::{
    is_whole_columns, is_whole_line, is_whole_rows, patch_lines, Boundary, Sides,
};
use super::host::XlsxHost;
use super::style_check::check_color;
use super::style_patch::{color_from_json, intern_style};

/// The line styles the file format has that the grid draws (`none` is an edge set to `null`).
pub const LINE_STYLES: &[&str] = &[
    "thin",
    "medium",
    "thick",
    "dashed",
    "dotted",
    "double",
    "hair",
    "mediumDashed",
    "dashDot",
    "mediumDashDot",
    "dashDotDot",
    "mediumDashDotDot",
    "slantDashDot",
];

const EDGES: &[&str] = &[
    "top",
    "bottom",
    "left",
    "right",
    "insideHorizontal",
    "insideVertical",
    "diagonalUp",
    "diagonalDown",
];

/// What to do with one edge: `None` leaves it, `Some(None)` clears it, `Some(Some(e))` draws `e`.
type Write = Option<Option<BorderEdge>>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BorderSpec {
    top: Write,
    bottom: Write,
    left: Write,
    right: Write,
    inside_horizontal: Write,
    inside_vertical: Write,
    diagonal_up: Write,
    diagonal_down: Write,
}

fn coded(code: &'static str, message: String) -> EditError {
    EditError::refused(code, message)
}

fn parse_edge(name: &str, v: &Value) -> Result<Option<BorderEdge>, EditError> {
    if v.is_null() {
        return Ok(None);
    }
    let o = v.as_object().ok_or_else(|| {
        coded(
            "border_bad_edge",
            format!("border.{name} must be null or an object with a style"),
        )
    })?;
    if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "style" | "color")) {
        return Err(coded(
            "border_bad_edge",
            format!("border.{name} has no `{k}`"),
        ));
    }
    let style = match o.get("style").and_then(Value::as_str) {
        Some(s) if LINE_STYLES.contains(&s) => s,
        _ => {
            return Err(coded(
                "border_unknown_style",
                format!(
                    "border.{name}.style must be one of {}",
                    LINE_STYLES.join(", ")
                ),
            ))
        }
    };
    let color = match o.get("color") {
        None => None,
        Some(c) => {
            check_color(&format!("border.{name}.color"), c)
                .map_err(|m| coded("border_bad_color", m))?;
            Some(color_from_json(c).map_err(|m| coded("border_bad_color", m))?)
        }
    };
    Ok(Some(BorderEdge {
        style: style.to_owned(),
        color,
    }))
}

impl BorderSpec {
    /// Parse and check `border`; `None` when the argument is absent.
    pub fn parse(v: Option<&Value>) -> Result<Option<BorderSpec>, EditError> {
        let Some(v) = v else { return Ok(None) };
        let o = v.as_object().ok_or_else(|| {
            coded(
                "border_bad_edge",
                "border must be an object of edges".into(),
            )
        })?;
        let mut spec = BorderSpec::default();
        for (name, edge) in o {
            let w = Some(parse_edge(name, edge)?);
            match name.as_str() {
                "top" => spec.top = w,
                "bottom" => spec.bottom = w,
                "left" => spec.left = w,
                "right" => spec.right = w,
                "insideHorizontal" => spec.inside_horizontal = w,
                "insideVertical" => spec.inside_vertical = w,
                "diagonalUp" => spec.diagonal_up = w,
                "diagonalDown" => spec.diagonal_down = w,
                other => {
                    return Err(coded(
                        "border_unknown_edge",
                        format!(
                            "border has no edge `{other}`; edges are {}",
                            EDGES.join(", ")
                        ),
                    ))
                }
            }
        }
        if let (Some(Some(up)), Some(Some(down))) = (&spec.diagonal_up, &spec.diagonal_down) {
            if up != down {
                return Err(coded(
                    "border_diagonal_conflict",
                    "border.diagonalUp and border.diagonalDown share one line style and colour"
                        .into(),
                ));
            }
        }
        Ok(Some(spec))
    }

    fn draws_perimeter(&self) -> bool {
        [&self.top, &self.bottom, &self.left, &self.right]
            .iter()
            .any(|w| w.is_some())
    }

    /// `base` with the spec drawn on a cell whose perimeter sides are `s`; `None` when nothing changes.
    fn on_cell(&self, base: &Border, s: Sides) -> Option<Border> {
        let mut b = base.clone();
        let pick = |outer: &Write, inner: &Write, perimeter: bool| -> Write {
            if perimeter {
                outer.clone()
            } else {
                inner.clone()
            }
        };
        if let Some(e) = pick(&self.top, &self.inside_horizontal, s.top) {
            b.top = e;
        }
        if let Some(e) = pick(&self.bottom, &self.inside_horizontal, s.bottom) {
            b.bottom = e;
        }
        if let Some(e) = pick(&self.left, &self.inside_vertical, s.left) {
            b.left = e;
        }
        if let Some(e) = pick(&self.right, &self.inside_vertical, s.right) {
            b.right = e;
        }
        self.diagonals(&mut b);
        (b != *base).then_some(b)
    }

    fn diagonals(&self, b: &mut Border) {
        let (up, down) = (&self.diagonal_up, &self.diagonal_down);
        if up.is_none() && down.is_none() {
            return;
        }
        if let Some(edge) = [up, down].into_iter().flatten().flatten().next() {
            b.diagonal = Some(edge.clone());
        }
        if let Some(e) = up {
            b.diagonal_up = e.is_some().then_some(true);
        }
        if let Some(e) = down {
            b.diagonal_down = e.is_some().then_some(true);
        }
        // No direction left: no diagonal line either.
        if b.diagonal_up != Some(true) && b.diagonal_down != Some(true) {
            b.diagonal = None;
            b.diagonal_up = None;
            b.diagonal_down = None;
        }
    }
}

fn normal(range: &CellRange) -> CellRange {
    CellRange {
        start: crate::model::CellAddress {
            row: range.start.row.min(range.end.row),
            col: range.start.col.min(range.end.col),
        },
        end: crate::model::CellAddress {
            row: range.start.row.max(range.end.row),
            col: range.start.col.max(range.end.col),
        },
    }
}

/// Draw `spec` over `range`. Only cells inside the range change: a perimeter edge is not copied onto the cell
/// across it. Whole rows and columns go through their row and column styles.
pub fn apply_border_spec(
    host: &mut XlsxHost,
    sheet_index: u32,
    range: &CellRange,
    spec: &BorderSpec,
) -> Result<(), EditError> {
    let r = normal(range);
    let rows = r.end.row - r.start.row + 1;
    let cols = r.end.col - r.start.col + 1;
    if rows == 1 && spec.inside_horizontal.is_some() {
        return Err(coded(
            "border_no_inside_edge",
            "border.insideHorizontal needs a selection of more than one row".into(),
        ));
    }
    if cols == 1 && spec.inside_vertical.is_some() {
        return Err(coded(
            "border_no_inside_edge",
            "border.insideVertical needs a selection of more than one column".into(),
        ));
    }
    let mut memo: HashMap<(u32, Sides), u32> = HashMap::new();
    if is_whole_line(&r) {
        let (whole_cols, whole_rows) = (is_whole_columns(&r), is_whole_rows(&r));
        if whole_cols && whole_rows && spec.draws_perimeter() {
            return Err(coded(
                "borders_whole_sheet",
                "Borders: the whole sheet has no outline to draw. Select rows or columns, or a block."
                    .into(),
            ));
        }
        let boundary = Boundary {
            top: whole_cols && !whole_rows && spec.top.is_some(),
            bottom: whole_cols && !whole_rows && spec.bottom.is_some(),
            left: whole_rows && !whole_cols && spec.left.is_some(),
            right: whole_rows && !whole_cols && spec.right.is_some(),
        };
        let sheet = host
            .sheets
            .get_mut(sheet_index as usize)
            .ok_or_else(|| EditError::Other {
                message: format!("No sheet at index {sheet_index}"),
            })?;
        let (styles, cache) = (&mut host.workbook.styles, &mut host.style_cache);
        let touched = patch_lines(sheet, &r, boundary, &mut |id, sides| {
            let old = id.unwrap_or(0);
            *memo.entry((old, sides)).or_insert_with(|| {
                let base = style_at(styles, id).clone();
                match spec.on_cell(&base.border, sides) {
                    Some(border) => {
                        let mut style = base;
                        style.border = border;
                        intern_style(styles, cache, style)
                    }
                    None => old,
                }
            })
        })?;
        finish_lines(host, sheet_index, touched);
        return Ok(());
    }
    for row in r.start.row..=r.end.row {
        for col in r.start.col..=r.end.col {
            let sides = Sides {
                top: row == r.start.row,
                bottom: row == r.end.row,
                left: col == r.start.col,
                right: col == r.end.col,
            };
            // A cell with no record of its own shows its row's or column's style.
            let old = {
                let sheet = host.sheet(sheet_index).map_err(super::cells::sheet_err)?;
                get_cell(sheet, row, col)
                    .map(|c| c.style_id)
                    .unwrap_or_else(|| base_style_id(sheet, row, col))
            };
            let old_id = old.unwrap_or(0);
            let next = match memo.get(&(old_id, sides)) {
                Some(&n) => n,
                None => {
                    let base = style_at(&host.workbook.styles, old).clone();
                    let n = match spec.on_cell(&base.border, sides) {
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
            let sheet = host
                .sheet_mut(sheet_index)
                .map_err(super::cells::sheet_err)?;
            let cell = ensure_cell(sheet, row, col);
            set_style_id(cell, next);
            prune_cell(sheet, row, col);
        }
    }
    host.dirty_sheets.insert(sheet_index);
    host.styles_dirty = true;
    Ok(())
}

/// The Protection tab's patch, strictly: only `locked` and `hidden`, each `true`, `false` or `null`.
pub fn check_protection(map: &serde_json::Map<String, Value>) -> Result<(), EditError> {
    for (k, v) in map {
        if !matches!(k.as_str(), "locked" | "hidden") {
            return Err(coded(
                "protection_unknown_field",
                format!("protection has no `{k}`; fields are locked, hidden"),
            ));
        }
        if !v.is_null() && !v.is_boolean() {
            return Err(coded(
                "protection_bad_flag",
                format!("protection.{k} must be true or false"),
            ));
        }
    }
    Ok(())
}
