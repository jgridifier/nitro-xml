// SPDX-License-Identifier: MIT
//! Format Painter for cells (#589): copy the cell style of a range, tile it over a target.
//!
//! A [`FormatClip`] is a snapshot of whole cell styles (number format, font, fill, borders,
//! alignment, protection), taken when the painter is armed. `paintFormat` writes it over the
//! target like Excel: the block repeats from the target's top-left, and a single-cell target
//! takes the whole block. Whole rows or columns also carry the row height or column width.
//!
//! Every argument is checked, never defaulted: a malformed clip, an unreachable target and a
//! paint that would cut a merged range in two are refused with a stable `painter_*` code
//! ([`PAINTER_REFUSAL_CODES`]) and change nothing.

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError, EditScope};
use serde_json::{json, Value};

use crate::address::{format_range, parse_range, MAX_COL, MAX_ROW};
use crate::model::{CellAddress, CellRange, CellStyle, RowInfo};
use crate::styles::style_at;

use super::cells::{base_style_id, ensure_cell, get_cell, host_mut, prune_cell, set_style_id};
use super::host::XlsxHost;
use super::structure::edit_columns;
use super::style_patch::{cell_style_from_json, intern_style};

/// Stable codes a refused copy or paint carries (`code: message`).
pub const PAINTER_REFUSAL_CODES: &[&str] = &[
    "painter_bad_argument",
    "painter_nothing_copied",
    "painter_source_unsupported",
    "painter_source_too_large",
    "painter_shape_mismatch",
    "painter_target_too_large",
    "painter_out_of_bounds",
    "painter_merge_overlap",
];

/// Most cells one copy or paint covers.
const CELL_CAP: u64 = 100_000;
/// Most whole rows or columns one copy or paint covers.
const LINE_CAP: u64 = 4_096;
/// Paints up to this many cells snapshot just those cells for undo; larger ones snapshot the sheet.
const CELL_SCOPE_CAP: u64 = 4_096;

fn refuse(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message)
}

fn bad(message: impl Into<String>) -> EditError {
    refuse("painter_bad_argument", message)
}

/// One whole row or column of a copied block.
#[derive(Debug, Clone, PartialEq)]
pub struct LineClip {
    /// The row or column format (`None`: default).
    pub style: Option<CellStyle>,
    /// Row height in points or column width in characters, as stored (`None`: the default).
    pub size: Option<f64>,
    pub custom: Option<bool>,
    /// Stored cells of the line: `(index along the line, style)`.
    pub cells: Vec<(u32, Option<CellStyle>)>,
}

/// A snapshot of the formatting under the copied range.
#[derive(Debug, Clone, PartialEq)]
pub enum FormatClip {
    /// Rows of columns of whole cell styles (`None`: the default style).
    Cells(Vec<Vec<Option<CellStyle>>>),
    Rows(Vec<LineClip>),
    Cols(Vec<LineClip>),
}

fn normalized(r: &CellRange) -> CellRange {
    CellRange {
        start: CellAddress {
            row: r.start.row.min(r.end.row),
            col: r.start.col.min(r.end.col),
        },
        end: CellAddress {
            row: r.start.row.max(r.end.row),
            col: r.start.col.max(r.end.col),
        },
    }
}

fn is_whole_rows(r: &CellRange) -> bool {
    r.start.col == 0 && r.end.col == MAX_COL
}

fn is_whole_cols(r: &CellRange) -> bool {
    r.start.row == 0 && r.end.row == MAX_ROW
}

fn span(a: u32, b: u32) -> u64 {
    u64::from(b - a) + 1
}

/// The default style is not stored: an id of 0 and "no style" are the same thing.
fn style_value(host: &XlsxHost, id: Option<u32>) -> Option<CellStyle> {
    id.filter(|i| *i != 0)
        .map(|i| style_at(&host.workbook.styles, Some(i)).clone())
}

/// Snapshot the formatting under `range` of `sheet`.
pub fn capture(host: &XlsxHost, sheet: u32, range: &CellRange) -> Result<FormatClip, EditError> {
    let ws = host
        .sheet(sheet)
        .map_err(|e| bad(format!("copy formatting: {e}")))?;
    let r = normalized(range);
    let (rows, cols) = (span(r.start.row, r.end.row), span(r.start.col, r.end.col));
    match (is_whole_rows(&r), is_whole_cols(&r)) {
        (true, true) => Err(refuse(
            "painter_source_unsupported",
            "Select cells, whole rows or whole columns to copy formatting from, not the whole sheet.",
        )),
        (true, false) => {
            if rows > LINE_CAP {
                return Err(refuse(
                    "painter_source_too_large",
                    format!("Copy formatting from at most {LINE_CAP} whole rows."),
                ));
            }
            let mut lines: Vec<LineClip> = (r.start.row..=r.end.row)
                .map(|row| {
                    let info = ws.row_info.get(&row);
                    LineClip {
                        style: style_value(host, info.and_then(|i| i.style_id)),
                        size: info.and_then(|i| i.height),
                        custom: info.and_then(|i| i.custom_height),
                        cells: Vec::new(),
                    }
                })
                .collect();
            for cell in ws.cells.iter().filter(|c| c.row >= r.start.row && c.row <= r.end.row) {
                lines[(cell.row - r.start.row) as usize]
                    .cells
                    .push((cell.col, style_value(host, cell.style_id)));
            }
            Ok(FormatClip::Rows(lines))
        }
        (false, true) => {
            if cols > LINE_CAP {
                return Err(refuse(
                    "painter_source_too_large",
                    format!("Copy formatting from at most {LINE_CAP} whole columns."),
                ));
            }
            let mut lines: Vec<LineClip> = (r.start.col..=r.end.col)
                .map(|col| {
                    let info = ws.columns.iter().find(|c| col >= c.min && col <= c.max);
                    LineClip {
                        style: style_value(host, info.and_then(|i| i.style_id)),
                        size: info.and_then(|i| i.width),
                        custom: info.and_then(|i| i.custom_width),
                        cells: Vec::new(),
                    }
                })
                .collect();
            for cell in ws.cells.iter().filter(|c| c.col >= r.start.col && c.col <= r.end.col) {
                lines[(cell.col - r.start.col) as usize]
                    .cells
                    .push((cell.row, style_value(host, cell.style_id)));
            }
            Ok(FormatClip::Cols(lines))
        }
        (false, false) => {
            if rows * cols > CELL_CAP {
                return Err(refuse(
                    "painter_source_too_large",
                    format!("Copy formatting from at most {CELL_CAP} cells."),
                ));
            }
            let styles = (r.start.row..=r.end.row)
                .map(|row| {
                    (r.start.col..=r.end.col)
                        .map(|col| {
                            // A cell that is not stored shows its row's, else its column's, format.
                            let id = match get_cell(ws, row, col) {
                                Some(cell) => cell.style_id,
                                None => base_style_id(ws, row, col),
                            };
                            style_value(host, id)
                        })
                        .collect()
                })
                .collect();
            Ok(FormatClip::Cells(styles))
        }
    }
}

fn style_json(style: &Option<CellStyle>) -> Value {
    style.as_ref().map_or(Value::Null, CellStyle::to_json)
}

fn line_json(line: &LineClip) -> Value {
    json!({
        "style": style_json(&line.style),
        "size": line.size,
        "custom": line.custom,
        "cells": line.cells.iter().map(|(i, s)| json!([i, style_json(s)])).collect::<Vec<_>>(),
    })
}

impl FormatClip {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Cells(rows) => json!({
                "kind": "cells",
                "styles": rows
                    .iter()
                    .map(|row| row.iter().map(style_json).collect::<Vec<_>>())
                    .collect::<Vec<_>>(),
            }),
            Self::Rows(lines) => json!({
                "kind": "rows",
                "lines": lines.iter().map(line_json).collect::<Vec<_>>(),
            }),
            Self::Cols(lines) => json!({
                "kind": "cols",
                "lines": lines.iter().map(line_json).collect::<Vec<_>>(),
            }),
        }
    }

    pub fn from_json(v: &Value) -> Result<Self, EditError> {
        let kind = field(v, "kind")?
            .as_str()
            .ok_or_else(|| bad("clip.kind must be a string"))?;
        match kind {
            "cells" => {
                let rows = array(field(v, "styles")?, "clip.styles")?;
                let styles = rows
                    .iter()
                    .map(|row| {
                        array(row, "clip.styles row")?
                            .iter()
                            .map(style_from)
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let width = styles.first().map(Vec::len).unwrap_or(0);
                if width == 0 || styles.iter().any(|row| row.len() != width) {
                    return Err(bad("clip.styles must be a non-empty rectangle"));
                }
                Ok(Self::Cells(styles))
            }
            "rows" | "cols" => {
                let lines = array(field(v, "lines")?, "clip.lines")?
                    .iter()
                    .map(line_from)
                    .collect::<Result<Vec<_>, _>>()?;
                if lines.is_empty() {
                    return Err(bad("clip.lines must not be empty"));
                }
                Ok(if kind == "rows" {
                    Self::Rows(lines)
                } else {
                    Self::Cols(lines)
                })
            }
            other => Err(bad(format!(
                "clip.kind `{other}` is not cells, rows or cols"
            ))),
        }
    }
}

fn field<'a>(v: &'a Value, key: &str) -> Result<&'a Value, EditError> {
    v.get(key).ok_or_else(|| bad(format!("missing `{key}`")))
}

fn array<'a>(v: &'a Value, what: &str) -> Result<&'a Vec<Value>, EditError> {
    v.as_array()
        .ok_or_else(|| bad(format!("{what} must be an array")))
}

fn style_from(v: &Value) -> Result<Option<CellStyle>, EditError> {
    if v.is_null() {
        return Ok(None);
    }
    cell_style_from_json(v)
        .map(Some)
        .map_err(|e| bad(format!("clip style: {e}")))
}

fn size_from(v: &Value, what: &str) -> Result<Option<f64>, EditError> {
    if v.is_null() {
        return Ok(None);
    }
    match v.as_f64() {
        Some(n) if n.is_finite() && n >= 0.0 => Ok(Some(n)),
        _ => Err(bad(format!("{what} must be a finite number >= 0 or null"))),
    }
}

fn line_from(v: &Value) -> Result<LineClip, EditError> {
    let custom = match field(v, "custom")? {
        Value::Null => None,
        Value::Bool(b) => Some(*b),
        _ => return Err(bad("clip line `custom` must be a boolean or null")),
    };
    let cells = array(field(v, "cells")?, "clip line cells")?
        .iter()
        .map(|entry| {
            let pair = array(entry, "clip line cell")?;
            let [index, style] = pair.as_slice() else {
                return Err(bad("clip line cell must be [index, style]"));
            };
            let index = index
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| bad("clip line cell index must be a non-negative integer"))?;
            Ok((index, style_from(style)?))
        })
        .collect::<Result<Vec<_>, EditError>>()?;
    Ok(LineClip {
        style: style_from(field(v, "style")?)?,
        size: size_from(field(v, "size")?, "clip line size")?,
        custom,
        cells,
    })
}

/// The cells a paint of `clip` over `target` writes: the selection, or, for a single-cell
/// (or single-line) selection, the whole copied block starting there. Pure: no sheet is read.
pub fn extent_of(clip: &FormatClip, target: &CellRange) -> Result<CellRange, EditError> {
    let t = normalized(target);
    match clip {
        FormatClip::Cells(styles) => {
            let (h, w) = (styles.len() as u64, styles[0].len() as u64);
            let single = t.start == t.end;
            let extent = if single { grow(t.start, h, w)? } else { t };
            let area =
                span(extent.start.row, extent.end.row) * span(extent.start.col, extent.end.col);
            if area > CELL_CAP {
                return Err(refuse(
                    "painter_target_too_large",
                    format!(
                        "Paint formatting onto at most {CELL_CAP} cells; select a smaller range."
                    ),
                ));
            }
            Ok(extent)
        }
        FormatClip::Rows(lines) => {
            if !is_whole_rows(&t) {
                return Err(refuse(
                    "painter_shape_mismatch",
                    "Formatting copied from whole rows can only be painted onto whole rows.",
                ));
            }
            let end_row = if t.start.row == t.end.row {
                grow(t.start, lines.len() as u64, 1)?.end.row
            } else {
                t.end.row
            };
            if span(t.start.row, end_row) > LINE_CAP {
                return Err(refuse(
                    "painter_target_too_large",
                    format!("Paint formatting onto at most {LINE_CAP} whole rows."),
                ));
            }
            Ok(CellRange {
                start: CellAddress {
                    row: t.start.row,
                    col: 0,
                },
                end: CellAddress {
                    row: end_row,
                    col: MAX_COL,
                },
            })
        }
        FormatClip::Cols(lines) => {
            if !is_whole_cols(&t) {
                return Err(refuse(
                    "painter_shape_mismatch",
                    "Formatting copied from whole columns can only be painted onto whole columns.",
                ));
            }
            let end_col = if t.start.col == t.end.col {
                grow(t.start, 1, lines.len() as u64)?.end.col
            } else {
                t.end.col
            };
            if span(t.start.col, end_col) > LINE_CAP {
                return Err(refuse(
                    "painter_target_too_large",
                    format!("Paint formatting onto at most {LINE_CAP} whole columns."),
                ));
            }
            Ok(CellRange {
                start: CellAddress {
                    row: 0,
                    col: t.start.col,
                },
                end: CellAddress {
                    row: MAX_ROW,
                    col: end_col,
                },
            })
        }
    }
}

/// `h` rows by `w` columns from `at`, refused past the sheet's edge.
fn grow(at: CellAddress, h: u64, w: u64) -> Result<CellRange, EditError> {
    let end_row = u64::from(at.row) + h - 1;
    let end_col = u64::from(at.col) + w - 1;
    if end_row > u64::from(MAX_ROW) || end_col > u64::from(MAX_COL) {
        return Err(refuse(
            "painter_out_of_bounds",
            "The copied formatting does not fit between this cell and the edge of the sheet.",
        ));
    }
    Ok(CellRange {
        start: at,
        end: CellAddress {
            row: end_row as u32,
            col: end_col as u32,
        },
    })
}

fn intersects(a: &CellRange, b: &CellRange) -> bool {
    a.start.row <= b.end.row
        && b.start.row <= a.end.row
        && a.start.col <= b.end.col
        && b.start.col <= a.end.col
}

fn contains(outer: &CellRange, inner: &CellRange) -> bool {
    outer.start.row <= inner.start.row
        && outer.start.col <= inner.start.col
        && outer.end.row >= inner.end.row
        && outer.end.col >= inner.end.col
}

/// Which stored cells and the sheet's row and column data a paint touches, for the undo snapshot.
pub fn op_scope(args: &Value) -> Result<(ChangeKind, Vec<EditScope>), EditError> {
    let (sheet, target, clip) = parse_args(args)?;
    let extent = extent_of(&clip, &target)?;
    let area = span(extent.start.row, extent.end.row) * span(extent.start.col, extent.end.col);
    let scope = match clip {
        FormatClip::Cells(_) if area <= CELL_SCOPE_CAP => EditScope::Cells {
            sheet,
            ranges: vec![format_range(&extent)],
        },
        _ => EditScope::Sheet { sheet },
    };
    Ok((ChangeKind::Format, vec![scope]))
}

fn parse_args(args: &Value) -> Result<(u32, CellRange, FormatClip), EditError> {
    let sheet = field(args, "sheet")?
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| bad("`sheet` must be a non-negative integer"))?;
    let range = field(args, "range")?
        .as_str()
        .ok_or_else(|| bad("`range` must be a string"))?;
    let target = parse_range(range).ok_or_else(|| bad(format!("`{range}` is not a cell range")))?;
    let clip = FormatClip::from_json(field(args, "clip")?)?;
    Ok((sheet, target, clip))
}

/// A click inside a merged range targets the whole range, as in Excel; anything else is as selected.
pub fn resolve_target(
    host: &XlsxHost,
    sheet: u32,
    target: &CellRange,
) -> Result<CellRange, EditError> {
    let target = normalized(target);
    let ws = host
        .sheet(sheet)
        .map_err(|e| bad(format!("paint formatting: {e}")))?;
    if target.start == target.end {
        if let Some(m) = ws
            .merges
            .iter()
            .map(normalized)
            .find(|m| contains(m, &target))
        {
            return Ok(m);
        }
    }
    Ok(target)
}

/// Paint `clip` over `target`. Returns the cells written. Opens no undo step: the command
/// registry wraps it in one.
pub fn paint(
    host: &mut XlsxHost,
    sheet: u32,
    target: &CellRange,
    clip: &FormatClip,
) -> Result<CellRange, EditError> {
    let target = resolve_target(host, sheet, target)?;
    let extent = extent_of(clip, &target)?;
    {
        let ws = host
            .sheet(sheet)
            .map_err(|e| bad(format!("paint formatting: {e}")))?;
        if ws
            .merges
            .iter()
            .map(normalized)
            .any(|m| intersects(&m, &extent) && !contains(&extent, &m))
        {
            return Err(refuse(
                "painter_merge_overlap",
                format!(
                    "Can't paint formatting over part of a merged cell. Select the whole merged range or move away from it ({}).",
                    format_range(&extent)
                ),
            ));
        }
    }
    match clip {
        FormatClip::Cells(styles) => paint_cells(host, sheet, &extent, styles)?,
        FormatClip::Rows(lines) => paint_rows(host, sheet, &extent, lines)?,
        FormatClip::Cols(lines) => paint_cols(host, sheet, &extent, lines)?,
    }
    host.dirty_sheets.insert(sheet);
    host.styles_dirty = true;
    Ok(extent)
}

fn intern(host: &mut XlsxHost, style: &Option<CellStyle>) -> u32 {
    match style {
        Some(s) => intern_style(&mut host.workbook.styles, &mut host.style_cache, s.clone()),
        None => 0,
    }
}

fn paint_cells(
    host: &mut XlsxHost,
    sheet: u32,
    extent: &CellRange,
    styles: &[Vec<Option<CellStyle>>],
) -> Result<(), EditError> {
    let ids: Vec<Vec<u32>> = styles
        .iter()
        .map(|row| row.iter().map(|s| intern(host, s)).collect())
        .collect();
    let (h, w) = (ids.len() as u32, ids[0].len() as u32);
    for row in extent.start.row..=extent.end.row {
        for col in extent.start.col..=extent.end.col {
            let id = ids[((row - extent.start.row) % h) as usize]
                [((col - extent.start.col) % w) as usize];
            host.mark_touched(sheet, row, col);
            let ws = host
                .sheet_mut(sheet)
                .map_err(|e| bad(format!("paint formatting: {e}")))?;
            ws.ensure_cell_pos();
            // Painting the default style onto a cell nothing stores or inherits stores nothing.
            if id == 0 && get_cell(ws, row, col).is_none() && base_style_id(ws, row, col).is_none()
            {
                continue;
            }
            set_style_id(ensure_cell(ws, row, col), id);
            prune_cell(ws, row, col);
        }
    }
    Ok(())
}

fn id_or_none(id: u32) -> Option<u32> {
    (id != 0).then_some(id)
}

fn paint_rows(
    host: &mut XlsxHost,
    sheet: u32,
    extent: &CellRange,
    lines: &[LineClip],
) -> Result<(), EditError> {
    let n = lines.len() as u32;
    let line_ids: Vec<u32> = lines.iter().map(|l| intern(host, &l.style)).collect();
    let cell_ids: Vec<HashMap<u32, u32>> = lines
        .iter()
        .map(|l| {
            l.cells
                .iter()
                .map(|(c, s)| (*c, intern(host, s)))
                .collect::<Vec<_>>()
        })
        .map(|pairs| pairs.into_iter().collect())
        .collect();
    let at = |row: u32| ((row - extent.start.row) % n) as usize;
    let mut touched: Vec<(u32, u32)> = Vec::new();
    {
        let ws = host
            .sheet_mut(sheet)
            .map_err(|e| bad(format!("paint formatting: {e}")))?;
        for row in extent.start.row..=extent.end.row {
            let li = at(row);
            let mut info: RowInfo = ws.row_info.get(&row).cloned().unwrap_or_default();
            info.style_id = id_or_none(line_ids[li]);
            info.height = lines[li].size;
            info.custom_height = lines[li].custom;
            if info == RowInfo::default() {
                ws.row_info.remove(&row);
            } else {
                ws.row_info.insert(row, info);
            }
        }
        let mut seen: HashSet<(u32, u32)> = HashSet::new();
        for cell in ws
            .cells
            .iter_mut()
            .filter(|c| c.row >= extent.start.row && c.row <= extent.end.row)
        {
            let li = at(cell.row);
            let id = cell_ids[li].get(&cell.col).copied().unwrap_or(line_ids[li]);
            set_style_id(cell, id);
            seen.insert((cell.row, cell.col));
            touched.push((cell.row, cell.col));
        }
        ws.ensure_cell_pos();
        for row in extent.start.row..=extent.end.row {
            let li = at(row);
            for (col, id) in &cell_ids[li] {
                if seen.contains(&(row, *col)) {
                    continue;
                }
                set_style_id(ensure_cell(ws, row, *col), *id);
                touched.push((row, *col));
            }
        }
        drop_empty_cells(ws, extent);
    }
    for (row, col) in touched {
        host.mark_touched(sheet, row, col);
    }
    Ok(())
}

fn paint_cols(
    host: &mut XlsxHost,
    sheet: u32,
    extent: &CellRange,
    lines: &[LineClip],
) -> Result<(), EditError> {
    let n = lines.len() as u32;
    let line_ids: Vec<u32> = lines.iter().map(|l| intern(host, &l.style)).collect();
    let cell_ids: Vec<HashMap<u32, u32>> = lines
        .iter()
        .map(|l| {
            l.cells
                .iter()
                .map(|(r, s)| (*r, intern(host, s)))
                .collect::<Vec<_>>()
        })
        .map(|pairs| pairs.into_iter().collect())
        .collect();
    let at = |col: u32| ((col - extent.start.col) % n) as usize;
    let mut touched: Vec<(u32, u32)> = Vec::new();
    {
        let ws = host
            .sheet_mut(sheet)
            .map_err(|e| bad(format!("paint formatting: {e}")))?;
        let cols: Vec<u32> = (extent.start.col..=extent.end.col).collect();
        edit_columns(ws, &cols, |info| {
            let li = at(info.min);
            info.style_id = id_or_none(line_ids[li]);
            info.width = lines[li].size;
            info.custom_width = lines[li].custom;
            info.best_fit = None;
        });
        let mut seen: HashSet<(u32, u32)> = HashSet::new();
        for cell in ws
            .cells
            .iter_mut()
            .filter(|c| c.col >= extent.start.col && c.col <= extent.end.col)
        {
            let li = at(cell.col);
            let id = cell_ids[li].get(&cell.row).copied().unwrap_or(line_ids[li]);
            set_style_id(cell, id);
            seen.insert((cell.row, cell.col));
            touched.push((cell.row, cell.col));
        }
        ws.ensure_cell_pos();
        for col in extent.start.col..=extent.end.col {
            let li = at(col);
            for (row, id) in &cell_ids[li] {
                if seen.contains(&(*row, col)) {
                    continue;
                }
                set_style_id(ensure_cell(ws, *row, col), *id);
                touched.push((*row, col));
            }
        }
        drop_empty_cells(ws, extent);
    }
    for (row, col) in touched {
        host.mark_touched(sheet, row, col);
    }
    Ok(())
}

/// Remove cells in `extent` that store nothing now that they carry no style (one pass).
fn drop_empty_cells(ws: &mut crate::model::ActiveWorksheet, extent: &CellRange) {
    use crate::model::DumpCellValue;
    let before = ws.cells.len();
    ws.cells.retain(|c| {
        let inside = c.row >= extent.start.row
            && c.row <= extent.end.row
            && c.col >= extent.start.col
            && c.col <= extent.end.col;
        let empty = matches!(c.value, DumpCellValue::Null)
            && c.formula.is_none()
            && c.style_id.is_none()
            && c.rich_text().is_none();
        !(inside && empty)
    });
    if ws.cells.len() != before {
        ws.rebuild_cell_pos();
    }
}

pub fn register_painter_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("paintFormat", "paintFormat").with_runner(|host, args| {
            let h = host_mut(host)?;
            let (sheet, target, clip) = parse_args(args)?;
            paint(h, sheet, &target, &clip)?;
            Ok(ChangeSet::new(ChangeKind::Format, "paintFormat").with_sheet(sheet))
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::cells::register_cell_commands;
    use crate::edit::structure::register_structure_commands;
    use crate::model::Font;
    use nitro_xml_opc::edit::{EditHistory, EditHost, EditSession};
    use std::path::Path;

    fn fixture() -> XlsxHost {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        XlsxHost::open(&bytes).expect("open")
    }

    fn range(a1: &str) -> CellRange {
        parse_range(a1).expect("range")
    }

    fn style(host: &XlsxHost, row: u32, col: u32) -> Option<CellStyle> {
        let ws = host.sheet(0).expect("sheet");
        let id = get_cell(ws, row, col).and_then(|c| c.style_id);
        style_value(host, id)
    }

    fn bold(on: bool) -> Option<CellStyle> {
        let mut s = style_at(&fixture().workbook.styles, None).clone();
        s.font = Font {
            bold: Some(on),
            ..s.font
        };
        Some(s)
    }

    fn italic_num() -> Option<CellStyle> {
        let mut s = style_at(&fixture().workbook.styles, None).clone();
        s.font = Font {
            italic: Some(true),
            ..s.font
        };
        s.num_fmt = "0.00".into();
        Some(s)
    }

    #[test]
    fn a_two_by_two_block_repeats_over_a_four_by_four_target_and_a_cell_takes_the_whole_block() {
        // Catches: tiling restarting from the source's corner per row, painting only the first
        // block, or a single-cell target painting one cell instead of the whole copied block.
        let mut host = fixture();
        let block = FormatClip::Cells(vec![vec![bold(true), None], vec![None, italic_num()]]);
        paint(&mut host, 0, &range("B2:E5"), &block).expect("paint");
        for (r, c) in [(1, 1), (1, 3), (3, 1), (3, 3)] {
            assert_eq!(
                style(&host, r, c),
                bold(true),
                "top-left of block at {r},{c}"
            );
        }
        for (r, c) in [(2, 2), (2, 4), (4, 2), (4, 4)] {
            assert_eq!(
                style(&host, r, c),
                italic_num(),
                "bottom-right of block at {r},{c}"
            );
        }
        assert_eq!(style(&host, 1, 2), None);
        let mut host = fixture();
        let extent = paint(&mut host, 0, &range("H10"), &block).expect("paint one cell");
        assert_eq!(format_range(&extent), "H10:I11");
        assert_eq!(style(&host, 10, 8), italic_num());
    }

    #[test]
    fn a_whole_row_source_carries_its_height_and_row_format_to_a_whole_row_target() {
        // Catches: row heights and row/column formats dropped when whole rows or columns are
        // painted, and a stale target cell keeping its old style under the new row format.
        let mut host = fixture();
        {
            let ws = host.sheet_mut(0).expect("sheet");
            ws.row_info.insert(
                0,
                RowInfo {
                    height: Some(40.0),
                    custom_height: Some(true),
                    ..RowInfo::default()
                },
            );
        }
        let src_style = bold(true);
        let clip = FormatClip::Rows(vec![LineClip {
            style: src_style.clone(),
            size: Some(40.0),
            custom: Some(true),
            cells: vec![(2, italic_num())],
        }]);
        let extent = paint(&mut host, 0, &range("5:6"), &clip).expect("paint rows");
        assert_eq!((extent.start.row, extent.end.row), (4, 5));
        let ws = host.sheet(0).expect("sheet");
        for row in [4, 5] {
            let info = ws.row_info.get(&row).expect("row info");
            assert_eq!((info.height, info.custom_height), (Some(40.0), Some(true)));
        }
        assert_eq!(style(&host, 4, 2), italic_num());
        for col in [0, 1, 3] {
            if get_cell(host.sheet(0).expect("sheet"), 4, col).is_some() {
                assert_eq!(
                    style(&host, 4, col),
                    src_style,
                    "existing cell takes the row format"
                );
            }
        }
        let cols = FormatClip::Cols(vec![LineClip {
            style: None,
            size: Some(30.0),
            custom: Some(true),
            cells: vec![],
        }]);
        paint(&mut host, 0, &range("D:E"), &cols).expect("paint cols");
        let ws = host.sheet(0).expect("sheet");
        for col in [3, 4] {
            let info = ws
                .columns
                .iter()
                .find(|c| col >= c.min && col <= c.max)
                .expect("column info");
            assert_eq!(info.width, Some(30.0));
        }
        let err = paint(&mut host, 0, &range("A1:B2"), &cols).expect_err("cells target");
        assert_eq!(err.kind(), "painter_shape_mismatch");
    }

    #[test]
    fn painting_over_part_of_a_merge_is_refused_and_changes_nothing() {
        // Catches: a paint that cuts a merged range in two (or silently paints half of it).
        let mut host = fixture();
        host.sheet_mut(0)
            .expect("sheet")
            .merges
            .push(range("C3:D4"));
        let clip = FormatClip::Cells(vec![vec![bold(true)]]);
        let before = host.workbook.styles.len();
        let err = paint(&mut host, 0, &range("A1:C3"), &clip).expect_err("partial overlap");
        assert_eq!(err.kind(), "painter_merge_overlap");
        assert_eq!(style(&host, 0, 0), None);
        assert_eq!(host.workbook.styles.len(), before, "no style was interned");
        assert!(host.dirty_sheets.is_empty());
        // The whole merge, or a click inside it, is fine and paints the merged range.
        paint(&mut host, 0, &range("A1:E5"), &clip).expect("covers the merge");
        let mut host = fixture();
        host.sheet_mut(0)
            .expect("sheet")
            .merges
            .push(range("C3:D4"));
        let extent = paint(&mut host, 0, &range("D4"), &clip).expect("click inside the merge");
        assert_eq!(format_range(&extent), "C3:D4");
    }

    #[test]
    fn one_paint_is_one_undo_step_and_survives_save() {
        // Catches: a paint spread over several history steps (needs many Undos), cells created
        // by the paint surviving Undo, and painted styles missing from the saved package.
        let host = fixture();
        let mut registry = CommandRegistry::new();
        register_cell_commands(&mut registry);
        register_structure_commands(&mut registry);
        register_painter_commands(&mut registry);
        let mut session = EditSession::new(host, EditHistory::new());
        let steps_before = session.history.done().len();
        let before = [style(&session.host, 1, 1), style(&session.host, 2, 2)];
        let args = json!({
            "sheet": 0,
            "range": "B2:C3",
            "clip": FormatClip::Cells(vec![vec![bold(true), italic_num()]]).to_json(),
        });
        let (kind, scopes) = op_scope(&args).expect("scope");
        session
            .run("paintFormat", kind, scopes, |h| {
                registry.run("paintFormat", h.as_any(), &args).map(|_| ())
            })
            .expect("paint");
        assert_eq!(session.history.done().len(), steps_before + 1);
        assert_eq!(style(&session.host, 2, 1), bold(true));
        assert_eq!(style(&session.host, 2, 2), italic_num());
        let saved = crate::write::save_xlsx(
            &session.host,
            &std::fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../fixtures/generated/xlsx/cells_1k.xlsx"),
            )
            .expect("read"),
        )
        .expect("save");
        let reopened = XlsxHost::open(&saved).expect("reopen");
        assert_eq!(style(&reopened, 1, 1), bold(true));
        assert_eq!(style(&reopened, 2, 2), italic_num());
        session.undo().expect("undo");
        assert_eq!(style(&session.host, 1, 1), before[0]);
        assert_eq!(style(&session.host, 2, 2), before[1]);
    }
}
