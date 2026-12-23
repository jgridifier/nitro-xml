// SPDX-License-Identifier: MIT
//! Paste of cells copied inside the workbook: Excel's Paste and Paste Formatting (#778).
//!
//! The system clipboard carries text, so a plain paste of it brings values only. A copy made inside the workbook
//! also takes a snapshot of the block ([`capture_clip`]): the input text of every cell, its cell format, the merges
//! inside the block and the data validations that cover it. `pasteCells` writes that snapshot at a target as one
//! undo step, like Excel's Paste:
//! - `all`: values or formulas (relative references shift by the distance between the block and the target), cell
//!   formats, merges, data validations and conditional formats of the source. It does not bring row heights or
//!   column widths.
//! - `formats`: the same without values or validations (Paste Special > Formats).
//!
//! The conditional formats are read from the source cells when the paste runs. On the same sheet each rule that covers
//! the block is extended over the target (a rule reads its cell relatively, so the extended rule is what a copy of it
//! would be). On another sheet the rules over the block arrive on the target sheet over the pasted cells, with their
//! formulas read at the new place, and the target sheet's own rules lose the cells the paste covers: the same
//! machinery as a cut-paste between sheets (`move_cells_cfdv`), saved by replaying the copy over the carried markup.
//!
//! A selection that is a whole multiple of the copied block (a single cell over any selection included) is filled
//! with copies of it, as Excel does: `fill` gives the selection's size.
//!
//! Not copied yet: comments, hyperlinks, array and spill formulas (a block holding one carries no snapshot, so it
//! pastes as text, as before). Refused with a message, before anything changes: a target off the sheet, in a
//! PivotTable or part of an array, a merge the target cuts in two, a rule stored in the file's extension data, a
//! sheet whose conditional formats were edited in this session (for a paste onto another sheet), and a fill larger
//! than a copy can be.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError, EditScope};
use serde_json::{json, Value};

use crate::address::{format_range, MAX_COL, MAX_ROW};
use crate::cf::manage::plan_set_range;
use crate::formula_translate::translate_formula;
use crate::model::{CellAddress, CellRange, CellStyle, ConditionalFormat, DataValidation};
use crate::styles::style_at;

use super::cells::{
    base_style_id, ensure_cell, get_cell, host_mut, prune_cell, refuse_in_pivot, set_style_id,
    write_input,
};
use super::host::{
    validation_from_snap, validation_to_snap, CfCopyRecord, XlsxHost, DV_PART, NOTES_PART,
    SPARK_PART,
};
use super::move_cells::{overlap, range_of, rect_of, subtract, MoveRect, Rect};
use super::move_cells_cfdv::copied_cf_cross;
use super::shift_cells::apply_moved;
use super::style_patch::{cell_style_from_json, intern_style};

/// Refusal codes of `pasteCells`, which the host reports as the error's `code`.
pub const PASTE_REFUSAL_CODES: &[&str] = &[
    "paste_cells_bad_argument",
    "paste_cells_off_sheet",
    "paste_cells_array",
    "paste_cells_merge",
    "paste_cells_validation_ext",
    "paste_cells_too_large",
    "paste_cells_cf",
    "paste_cells_cf_ext",
    "paste_cells_cf_split",
    "paste_cells_cf_authored",
    "paste_cells_cf_rename",
];

/// Most copies a paste of cells with conditional formats makes in one step (each is replayed at save).
const CF_TILE_CAP: u64 = 256;

/// Most cells one copy snapshots (the same cap as the text clipboard of a copy).
pub const CLIP_CELL_CAP: u64 = 100_000;
/// Pastes up to this many cells snapshot just those cells for undo; larger ones snapshot the sheet.
const CELL_SCOPE_CAP: u64 = 65_536;

/// Most cells of one band of [`banded_ranges`]: the most a cell snapshot records empty cells for, and the most
/// a recalculation takes cell by cell from one range.
const BAND_CELLS: u32 = 4_096;

/// `range` as bands of whole rows of at most 4,096 cells, so its undo snapshot and its recalculation go cell by
/// cell (a 5,000-cell paste copied the whole workbook and recalculated every formula); `None` past
/// [`CELL_SCOPE_CAP`] cells or 4,096 columns.
pub(crate) fn banded_ranges(range: &CellRange) -> Option<Vec<String>> {
    banded_ranges_up_to(range, CELL_SCOPE_CAP)
}

/// [`banded_ranges`] with another cap on the cells.
pub(crate) fn banded_ranges_up_to(range: &CellRange, cap: u64) -> Option<Vec<String>> {
    let rows = range.end.row.checked_sub(range.start.row)? + 1;
    let cols = range.end.col.checked_sub(range.start.col)? + 1;
    if u64::from(rows) * u64::from(cols) > cap || cols > BAND_CELLS {
        return None;
    }
    let band = (BAND_CELLS / cols).max(1);
    let mut out = Vec::new();
    let mut top = range.start.row;
    while top <= range.end.row {
        let bottom = top.saturating_add(band - 1).min(range.end.row);
        out.push(format_range(&CellRange {
            start: CellAddress {
                row: top,
                col: range.start.col,
            },
            end: CellAddress {
                row: bottom,
                col: range.end.col,
            },
        }));
        top = bottom + 1;
    }
    Some(out)
}

fn refuse(code: &'static str, message: impl AsRef<str>) -> EditError {
    EditError::refused(code, message.as_ref())
}

fn bad(message: impl AsRef<str>) -> EditError {
    refuse("paste_cells_bad_argument", message)
}

/// What `pasteCells` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteMode {
    All,
    Formats,
}

impl PasteMode {
    fn parse(v: &Value) -> Result<Self, EditError> {
        match v.as_str() {
            Some("all") => Ok(Self::All),
            Some("formats") => Ok(Self::Formats),
            _ => Err(bad("`mode` must be \"all\" or \"formats\"")),
        }
    }
}

/// The snapshot a copy takes, as `pasteCells` reads it back.
#[derive(Debug, Clone)]
pub struct CopyClip {
    pub sheet: u32,
    pub row: u32,
    pub col: u32,
    pub rows: Vec<Vec<String>>,
    pub styles: Vec<CellStyle>,
    /// Per cell, an index into `styles` (`None`: the default format).
    pub style_ids: Vec<Vec<Option<usize>>>,
    /// Merges inside the block, relative to its top-left cell.
    pub merges: Vec<CellRange>,
    /// Validations over the block, with ranges relative to its top-left cell.
    pub validations: Vec<DataValidation>,
    /// A validation of the block lives in the file's extension data and cannot be copied.
    pub ext_validation: bool,
}

impl CopyClip {
    fn height(&self) -> u32 {
        self.rows.len() as u32
    }

    fn width(&self) -> u32 {
        self.rows.first().map_or(0, Vec::len) as u32
    }

    fn source(&self) -> Rect {
        (
            i64::from(self.row),
            i64::from(self.col),
            i64::from(self.row + self.height() - 1),
            i64::from(self.col + self.width() - 1),
        )
    }
}

fn u32_of(v: &Value, what: &str) -> Result<u32, EditError> {
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| bad(format!("{what} must be a non-negative integer")))
}

fn field<'a>(v: &'a Value, key: &str) -> Result<&'a Value, EditError> {
    v.get(key).ok_or_else(|| bad(format!("missing `{key}`")))
}

fn array<'a>(v: &'a Value, what: &str) -> Result<&'a Vec<Value>, EditError> {
    v.as_array()
        .ok_or_else(|| bad(format!("{what} must be an array")))
}

fn rel_range(v: &Value) -> Result<CellRange, EditError> {
    let a = array(v, "a merge")?;
    let [r0, c0, r1, c1] = a.as_slice() else {
        return Err(bad("a merge must be [row0, col0, row1, col1]"));
    };
    let at = |row: &Value, col: &Value| -> Result<CellAddress, EditError> {
        Ok(CellAddress {
            row: u32_of(row, "a merge row")?,
            col: u32_of(col, "a merge column")?,
        })
    };
    Ok(CellRange {
        start: at(r0, c0)?,
        end: at(r1, c1)?,
    })
}

impl CopyClip {
    pub fn from_json(v: &Value) -> Result<Self, EditError> {
        let rows = array(field(v, "rows")?, "clip.rows")?
            .iter()
            .map(|line| {
                array(line, "a clip row")?
                    .iter()
                    .map(|c| {
                        c.as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| bad("clip cells must be strings"))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        let width = rows.first().map_or(0, Vec::len);
        if width == 0 || rows.iter().any(|r| r.len() != width) {
            return Err(bad("clip.rows must be a non-empty rectangle"));
        }
        let styles = array(field(v, "styles")?, "clip.styles")?
            .iter()
            .map(|s| cell_style_from_json(s).map_err(|e| bad(format!("clip style: {e}"))))
            .collect::<Result<Vec<_>, _>>()?;
        let style_ids = array(field(v, "styleIds")?, "clip.styleIds")?
            .iter()
            .map(|line| {
                array(line, "a clip style row")?
                    .iter()
                    .map(|id| {
                        if id.is_null() {
                            return Ok(None);
                        }
                        let n = u32_of(id, "a clip style index")? as usize;
                        if n >= styles.len() {
                            return Err(bad("a clip style index is out of range"));
                        }
                        Ok(Some(n))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        if style_ids.len() != rows.len() || style_ids.iter().any(|r| r.len() != width) {
            return Err(bad("clip.styleIds must be as large as clip.rows"));
        }
        let merges = array(field(v, "merges")?, "clip.merges")?
            .iter()
            .map(rel_range)
            .collect::<Result<Vec<_>, _>>()?;
        let validations = array(field(v, "validations")?, "clip.validations")?
            .iter()
            .map(|r| validation_from_snap(r).map_err(|e| bad(format!("clip validation: {e}"))))
            .collect::<Result<Vec<_>, _>>()?;
        let ext_validation = field(v, "extValidation")?
            .as_bool()
            .ok_or_else(|| bad("clip.extValidation must be a boolean"))?;
        Ok(Self {
            sheet: u32_of(field(v, "sheet")?, "clip.sheet")?,
            row: u32_of(field(v, "row")?, "clip.row")?,
            col: u32_of(field(v, "col")?, "clip.col")?,
            rows,
            styles,
            style_ids,
            merges,
            validations,
            ext_validation,
        })
    }
}

fn shift_range(r: &CellRange, row: u32, col: u32) -> CellRange {
    CellRange {
        start: CellAddress {
            row: r.start.row + row,
            col: r.start.col + col,
        },
        end: CellAddress {
            row: r.end.row + row,
            col: r.end.col + col,
        },
    }
}

fn relative(r: Rect, origin: Rect) -> CellRange {
    range_of((
        r.0 - origin.0,
        r.1 - origin.1,
        r.2 - origin.0,
        r.3 - origin.1,
    ))
}

/// The snapshot of the block `range` of `sheet`, or `None` when the block cannot be snapshotted (it holds an array
/// or spill formula, or more than `cap` cells): the copy then pastes as text only.
pub fn capture_clip(
    host: &XlsxHost,
    sheet: u32,
    range: &CellRange,
    cap: u64,
) -> Result<Option<Value>, EditError> {
    let ws = host.sheet(sheet).map_err(bad)?;
    let src = rect_of(range);
    let (h, w) = ((src.2 - src.0 + 1) as u64, (src.3 - src.1 + 1) as u64);
    if h * w > cap {
        return Ok(None);
    }
    let inside = |c: &crate::model::DumpCell| {
        overlap(
            (
                i64::from(c.row),
                i64::from(c.col),
                i64::from(c.row),
                i64::from(c.col),
            ),
            src,
        )
        .is_some()
    };
    if ws
        .cells
        .iter()
        .any(|c| inside(c) && (c.array_range().is_some() || c.spill_anchor().is_some()))
    {
        return Ok(None);
    }
    let Some(rows) = crate::editor::cell_inputs_block(&host.workbook, ws, &range_of(src), cap)
    else {
        return Ok(None);
    };
    let mut palette: Vec<Value> = Vec::new();
    let mut known: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    let mut style_ids: Vec<Vec<Value>> = Vec::with_capacity(h as usize);
    for row in src.0..=src.2 {
        let mut line = Vec::with_capacity(w as usize);
        for col in src.1..=src.3 {
            let (row, col) = (row as u32, col as u32);
            // A cell that is not stored shows its row's, else its column's, format.
            let id = match get_cell(ws, row, col) {
                Some(cell) => cell.style_id,
                None => base_style_id(ws, row, col),
            }
            .filter(|i| *i != 0);
            line.push(match id {
                None => Value::Null,
                Some(id) => json!(*known.entry(id).or_insert_with(|| {
                    palette.push(style_at(&host.workbook.styles, Some(id)).to_json());
                    palette.len() - 1
                })),
            });
        }
        style_ids.push(line);
    }
    let merges: Vec<Value> = ws
        .merges
        .iter()
        .map(rect_of)
        .filter(|m| m.0 >= src.0 && m.1 >= src.1 && m.2 <= src.2 && m.3 <= src.3)
        .map(|m| {
            let r = relative(m, src);
            json!([r.start.row, r.start.col, r.end.row, r.end.col])
        })
        .collect();
    let mut validations = Vec::new();
    let mut ext_validation = false;
    for rule in &ws.data_validations {
        let pieces: Vec<CellRange> = rule
            .ranges
            .iter()
            .filter_map(|r| overlap(rect_of(r), src))
            .map(|r| relative(r, src))
            .collect();
        if pieces.is_empty() {
            continue;
        }
        if rule.from_ext {
            ext_validation = true;
            continue;
        }
        let mut next = rule.clone();
        next.ranges = pieces;
        validations.push(validation_to_snap(&next));
    }
    Ok(Some(json!({
        "sheet": sheet,
        "row": src.0,
        "col": src.1,
        "rows": rows,
        "styles": palette,
        "styleIds": style_ids,
        "merges": merges,
        "validations": validations,
        "extValidation": ext_validation,
    })))
}

struct Plan {
    sheet: u32,
    row: u32,
    col: u32,
    mode: PasteMode,
    clip: CopyClip,
    /// How many copies of the block go down and across (1 and 1 for a plain paste).
    tiles: (u32, u32),
}

impl Plan {
    /// Rows and columns the paste covers.
    fn span(&self) -> (u32, u32) {
        (
            self.clip.height() * self.tiles.0,
            self.clip.width() * self.tiles.1,
        )
    }

    fn dest(&self) -> Rect {
        let (h, w) = self.span();
        (
            i64::from(self.row),
            i64::from(self.col),
            i64::from(self.row + h - 1),
            i64::from(self.col + w - 1),
        )
    }

    /// The paste of one copy of the block: the `i`-th down and `j`-th across.
    fn tile(&self, i: u32, j: u32) -> Plan {
        Plan {
            sheet: self.sheet,
            row: self.row + i * self.clip.height(),
            col: self.col + j * self.clip.width(),
            mode: self.mode,
            clip: self.clip.clone(),
            tiles: (1, 1),
        }
    }
}

/// Copies of the block that fill a selection of `fill.rows` by `fill.cols`: as many as fit whole, else one.
fn tiles_of(args: &Value, clip: &CopyClip) -> Result<(u32, u32), EditError> {
    let Some(fill) = args.get("fill").filter(|v| !v.is_null()) else {
        return Ok((1, 1));
    };
    let rows = u32_of(field(fill, "rows")?, "`fill.rows`")?;
    let cols = u32_of(field(fill, "cols")?, "`fill.cols`")?;
    if rows == 0 || cols == 0 {
        return Err(bad("`fill` must be at least one row and one column"));
    }
    let (h, w) = (clip.height(), clip.width());
    Ok(if rows % h == 0 && cols % w == 0 {
        (rows / h, cols / w)
    } else {
        (1, 1)
    })
}

fn parse_args(args: &Value) -> Result<Plan, EditError> {
    let clip = CopyClip::from_json(field(args, "clip")?)?;
    let tiles = tiles_of(args, &clip)?;
    let plan = Plan {
        sheet: u32_of(field(args, "sheet")?, "`sheet`")?,
        row: u32_of(field(args, "row")?, "`row`")?,
        col: u32_of(field(args, "col")?, "`col`")?,
        mode: PasteMode::parse(field(args, "mode")?)?,
        clip,
        tiles,
    };
    let (rows, cols) = plan.span();
    if u64::from(plan.row) + u64::from(rows) > u64::from(MAX_ROW) + 1
        || u64::from(plan.col) + u64::from(cols) > u64::from(MAX_COL) + 1
    {
        return Err(refuse(
            "paste_cells_off_sheet",
            "You can't paste here: the copied cells do not fit between this cell and the edge of the sheet.",
        ));
    }
    if u64::from(rows) * u64::from(cols) > CLIP_CELL_CAP {
        return Err(refuse(
            "paste_cells_too_large",
            "You can't paste into a selection this large: select fewer cells, or just the first cell to paste once.",
        ));
    }
    Ok(plan)
}

/// What the undo step snapshots: the target cells (and the validations) of a small paste, else the sheet.
/// The sheet and cells a `pasteCells` with these arguments writes.
pub(crate) fn target(args: &Value) -> Option<(u32, CellRange)> {
    parse_args(args)
        .ok()
        .map(|plan| (plan.sheet, range_of(plan.dest())))
}

pub fn op_scope(host: &XlsxHost, args: &Value) -> Result<(ChangeKind, Vec<EditScope>), EditError> {
    let plan = parse_args(args)?;
    let dest = plan.dest();
    let (rows, cols) = plan.span();
    let area = u64::from(rows) * u64::from(cols);
    let ws = host.sheet(plan.sheet).map_err(bad)?;
    let merged = !plan.clip.merges.is_empty()
        || ws
            .merges
            .iter()
            .any(|m| overlap(rect_of(m), dest).is_some());
    let kind = match plan.mode {
        PasteMode::All => ChangeKind::Cells,
        PasteMode::Formats => ChangeKind::Format,
    };
    // Conditional formats copied onto another sheet change both sheets' rule models: the whole workbook is snapshotted.
    if plan.clip.sheet != plan.sheet {
        let src = plan.clip.source();
        let covers = |sheet: u32, area: Rect| {
            host.sheet(sheet).map_err(bad).map(|s| {
                s.conditional_formats
                    .iter()
                    .any(|b| b.ranges.iter().any(|r| overlap(rect_of(r), area).is_some()))
            })
        };
        if covers(plan.clip.sheet, src)? || covers(plan.sheet, dest)? {
            return Ok((kind, vec![EditScope::Workbook]));
        }
    }
    let ranges = match banded_ranges(&range_of(dest)) {
        Some(ranges) if !merged && area <= CELL_SCOPE_CAP => ranges,
        _ => return Ok((kind, vec![EditScope::Sheet { sheet: plan.sheet }])),
    };
    let mut scopes = vec![EditScope::Cells {
        sheet: plan.sheet,
        ranges,
    }];
    if plan.mode == PasteMode::All
        && (!plan.clip.validations.is_empty()
            || ws
                .data_validations
                .iter()
                .any(|r| r.ranges.iter().any(|x| overlap(rect_of(x), dest).is_some())))
    {
        scopes.push(EditScope::Parts {
            sheet: plan.sheet,
            parts: vec![DV_PART.to_owned()],
        });
    }
    if copies_sparklines(host, &plan) {
        scopes.push(EditScope::Parts {
            sheet: plan.sheet,
            parts: vec![SPARK_PART.to_owned()],
        });
    }
    // A paste copies the notes of the copied cells and replaces the ones it lands on: the sheet's notes are snapshotted.
    if plan.mode == PasteMode::All {
        scopes.push(EditScope::Parts {
            sheet: plan.sheet,
            parts: vec![NOTES_PART.to_owned()],
        });
    }
    Ok((kind, scopes))
}

fn paste_merges(host: &mut XlsxHost, plan: &Plan) -> Result<(), EditError> {
    let dest = plan.dest();
    let ws = host.sheet_mut(plan.sheet).map_err(bad)?;
    // A merge the target covers entirely is replaced by the copied formats; one it cuts in two is refused.
    for m in &ws.merges {
        let r = rect_of(m);
        let inside = r.0 >= dest.0 && r.1 >= dest.1 && r.2 <= dest.2 && r.3 <= dest.3;
        if overlap(r, dest).is_some() && !inside {
            return Err(refuse(
                "paste_cells_merge",
                "You can't do that to a merged cell. Unmerge the cells first.",
            ));
        }
    }
    ws.merges.retain(|m| overlap(rect_of(m), dest).is_none());
    for m in &plan.clip.merges {
        ws.merges.push(shift_range(m, plan.row, plan.col));
    }
    host.dirty_sheets.insert(plan.sheet);
    Ok(())
}

fn paste_validations(host: &mut XlsxHost, plan: &Plan) -> Result<(), EditError> {
    let dest = plan.dest();
    let touched = host
        .sheet(plan.sheet)
        .map_err(bad)?
        .data_validations
        .iter()
        .any(|r| r.ranges.iter().any(|x| overlap(rect_of(x), dest).is_some()));
    if plan.clip.validations.is_empty() && !touched {
        return Ok(());
    }
    let (dr, dc) = (
        plan.row as i32 - plan.clip.row as i32,
        plan.col as i32 - plan.clip.col as i32,
    );
    let copies: Vec<DataValidation> = plan
        .clip
        .validations
        .iter()
        .map(|rule| {
            let mut next = rule.clone();
            next.ranges = rule
                .ranges
                .iter()
                .map(|r| shift_range(r, plan.row, plan.col))
                .collect();
            // A rule's formulas are written for its first cell: they read relatively, as in a copied formula.
            for f in [&mut next.formula1, &mut next.formula2]
                .into_iter()
                .flatten()
            {
                *f = translate_formula(f, dr, dc);
            }
            next
        })
        .collect();
    super::dv::replace_validations(host, plan.sheet, &range_of(dest), copies)
}

/// The rules over the copied block reach the cells pasted onto another sheet (see `copied_cf_cross`).
fn paste_conditional_formats_across(host: &mut XlsxHost, plan: &Plan) -> Result<(), EditError> {
    let rect = MoveRect {
        r0: plan.clip.row,
        c0: plan.clip.col,
        r1: plan.clip.row + plan.clip.height() - 1,
        c1: plan.clip.col + plan.clip.width() - 1,
        dr: plan.row as i32 - plan.clip.row as i32,
        dc: plan.col as i32 - plan.clip.col as i32,
        from: plan.clip.sheet,
        to: plan.sheet,
    };
    if let Some(moved) = copied_cf_cross(host, &rect)? {
        apply_moved(host, vec![moved]);
        host.cf_copies.push(CfCopyRecord {
            at: host.axis_shifts.len() as u32,
            rect,
        });
    }
    Ok(())
}

/// Extend every rule that covers the copied block over the target.
fn paste_conditional_formats(host: &mut XlsxHost, plan: &Plan) -> Result<(), EditError> {
    if plan.clip.sheet != plan.sheet {
        return paste_conditional_formats_across(host, plan);
    }
    let src = plan.clip.source();
    let blocks: Vec<ConditionalFormat> = host
        .sheet(plan.clip.sheet)
        .map_err(bad)?
        .conditional_formats
        .iter()
        .filter(|b| b.ranges.iter().any(|r| overlap(rect_of(r), src).is_some()))
        .cloned()
        .collect();
    if blocks.is_empty() {
        return Ok(());
    }
    let (dr, dc) = (
        i64::from(plan.row) - i64::from(plan.clip.row),
        i64::from(plan.col) - i64::from(plan.clip.col),
    );
    for block in blocks {
        let mut ranges = block.ranges.clone();
        let mut grew = false;
        for piece in block.ranges.iter().filter_map(|r| overlap(rect_of(r), src)) {
            let moved = (piece.0 + dr, piece.1 + dc, piece.2 + dr, piece.3 + dc);
            // What the rule already covers is not listed twice.
            let mut fresh = vec![moved];
            for have in &ranges.clone() {
                fresh = fresh
                    .into_iter()
                    .flat_map(|k| subtract(k, rect_of(have)))
                    .collect();
            }
            grew |= !fresh.is_empty();
            ranges.extend(fresh.into_iter().map(range_of));
        }
        if !grew {
            continue;
        }
        let sqref = crate::cf::author::sqref_of(&ranges);
        // Last rule first: a rule moved into a block of its own renumbers the ones after it.
        for rule in (0..block.rules.len()).rev() {
            let op = plan_set_range(host, plan.sheet, &format!("{}.{rule}", block.uid), &sqref)?;
            host.cf_apply(plan.sheet, op)
                .map_err(|m| refuse("paste_cells_cf", format!("You can't paste here: {m}")))?;
        }
    }
    Ok(())
}

/// Whether any cell of `range` on `sheet` holds a value or a formula, leaving out `skip` (the cells a move takes
/// along): Excel asks "There's already data here" before a drag-drop covers such cells. A format alone is no data.
pub fn occupied(
    host: &XlsxHost,
    sheet: u32,
    range: &CellRange,
    skip: Option<&CellRange>,
) -> Result<bool, EditError> {
    let ws = host.sheet(sheet).map_err(bad)?;
    let area = rect_of(range);
    let skip = skip.map(rect_of);
    Ok(ws.cells.iter().any(|c| {
        let at = (
            i64::from(c.row),
            i64::from(c.col),
            i64::from(c.row),
            i64::from(c.col),
        );
        let holds = c.formula.is_some()
            || match &c.value {
                crate::model::DumpCellValue::Null => false,
                crate::model::DumpCellValue::String(s) => !s.is_empty(),
                _ => true,
            };
        holds && overlap(at, area).is_some() && skip.is_none_or(|s| overlap(at, s).is_none())
    }))
}

/// Writes the snapshot at the target. Opens no undo step: the command registry wraps it in one.
pub fn paste_clip(host: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let plan = parse_args(args)?;
    if plan.mode == PasteMode::All && plan.clip.ext_validation {
        return Err(refuse(
            "paste_cells_validation_ext",
            "You can't paste here: a data validation stored in the file's extension data covers the copied cells, and this editor cannot copy those yet.",
        ));
    }
    let dest = plan.dest();
    {
        let ws = host.sheet(plan.sheet).map_err(bad)?;
        for cell in &ws.cells {
            let at = (
                i64::from(cell.row),
                i64::from(cell.col),
                i64::from(cell.row),
                i64::from(cell.col),
            );
            if overlap(at, dest).is_some()
                && (cell.array_range().is_some() || cell.spill_anchor().is_some())
            {
                return Err(refuse(
                    "paste_cells_array",
                    "You can't change part of an array.",
                ));
            }
        }
    }
    let (down, across) = plan.tiles;
    if u64::from(down) * u64::from(across) > CF_TILE_CAP && covers_rules(host, &plan)? {
        return Err(refuse(
            "paste_cells_cf",
            "You can't paste here: the copied cells have conditional formatting and the selection holds too many copies of them. Select fewer cells.",
        ));
    }
    // Paste (not Paste Formatting) copies the notes of the copied cells. Every copy is planned before the first cell is
    // written, so a refusal (a threaded comment) changes nothing and the source is read before any tile lands on it.
    let mut note_copies = Vec::new();
    if plan.mode == PasteMode::All {
        for i in 0..down {
            for j in 0..across {
                let tile = plan.tile(i, j);
                let copies = super::notes::plan_paste(
                    host,
                    tile.clip.sheet,
                    (tile.clip.row, tile.clip.col),
                    tile.sheet,
                    (tile.row, tile.col),
                    tile.clip.height(),
                    tile.clip.width(),
                )?;
                note_copies.push((tile, copies));
            }
        }
    }
    for i in 0..down {
        for j in 0..across {
            paste_one(host, &plan.tile(i, j))?;
        }
    }
    for (tile, copies) in note_copies {
        super::notes::apply_paste(
            host,
            tile.sheet,
            (tile.row, tile.col),
            tile.clip.height(),
            tile.clip.width(),
            copies,
        )?;
    }
    paste_sparklines(host, &plan);
    host.dirty_sheets.insert(plan.sheet);
    host.styles_dirty = true;
    Ok(plan.sheet)
}

fn copies_sparklines(host: &XlsxHost, plan: &Plan) -> bool {
    plan.mode == PasteMode::All
        && super::sparkline_ops::any_in(host, plan.clip.sheet, &range_of(plan.clip.source()))
}

/// The sparklines of the copied cells go along, in every copy of the block.
fn paste_sparklines(host: &mut XlsxHost, plan: &Plan) {
    if !copies_sparklines(host, plan) {
        return;
    }
    let (h, w) = (plan.clip.height(), plan.clip.width());
    let (rows, cols) = plan.span();
    let at = |row: u32, col: u32| CellAddress { row, col };
    let pairs: Vec<_> = (0..rows)
        .flat_map(|i| (0..cols).map(move |j| (i, j)))
        .map(|(i, j)| {
            (
                at(plan.clip.row + i % h, plan.clip.col + j % w),
                at(plan.row + i, plan.col + j),
            )
        })
        // The copied block pasted over itself.
        .filter(|(a, b)| plan.clip.sheet != plan.sheet || a != b)
        .collect();
    super::sparkline_ops::copy_cells(host, plan.clip.sheet, plan.sheet, &pairs);
}

/// Whether a rule covers the copied block, or one of the sheet's own covers the cells the paste lands on.
fn covers_rules(host: &XlsxHost, plan: &Plan) -> Result<bool, EditError> {
    let covers = |sheet: u32, area: Rect| {
        host.sheet(sheet).map_err(bad).map(|s| {
            s.conditional_formats
                .iter()
                .any(|b| b.ranges.iter().any(|r| overlap(rect_of(r), area).is_some()))
        })
    };
    Ok(covers(plan.clip.sheet, plan.clip.source())? || covers(plan.sheet, plan.dest())?)
}

/// One copy of the block written at the plan's cell (a plan of one tile).
fn paste_one(host: &mut XlsxHost, plan: &Plan) -> Result<(), EditError> {
    paste_merges(host, plan)?;
    let ids: Vec<u32> = plan
        .clip
        .styles
        .iter()
        .map(|s| intern_style(&mut host.workbook.styles, &mut host.style_cache, s.clone()))
        .collect();
    let (dr, dc) = (
        plan.row as i32 - plan.clip.row as i32,
        plan.col as i32 - plan.clip.col as i32,
    );
    for (i, line) in plan.clip.rows.iter().enumerate() {
        for (j, text) in line.iter().enumerate() {
            let (row, col) = (plan.row + i as u32, plan.col + j as u32);
            refuse_in_pivot(host, plan.sheet, row, col)?;
            host.mark_touched(plan.sheet, row, col);
            let id = plan.clip.style_ids[i][j].map_or(0, |n| ids[n]);
            {
                let ws = host.sheet_mut(plan.sheet).map_err(bad)?;
                ws.ensure_cell_pos();
                set_style_id(ensure_cell(ws, row, col), id);
            }
            if plan.mode == PasteMode::All {
                // The format is in place first, so a Text-format cell keeps what the text says.
                if text.starts_with('=') {
                    write_input(host, plan.sheet, row, col, &translate_formula(text, dr, dc))?;
                } else {
                    write_input(host, plan.sheet, row, col, text)?;
                }
            }
            let ws = host.sheet_mut(plan.sheet).map_err(bad)?;
            prune_cell(ws, row, col);
        }
    }
    if plan.mode == PasteMode::All {
        paste_validations(host, plan)?;
    }
    paste_conditional_formats(host, plan)
}

pub fn register_paste_cells_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("pasteCells", "pasteCells").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = paste_clip(h, args)?;
            Ok(ChangeSet::new(ChangeKind::Cells, "pasteCells").with_sheet(sheet))
        }),
    );
}

#[cfg(test)]
#[path = "paste_cells_tests.rs"]
mod tests;
