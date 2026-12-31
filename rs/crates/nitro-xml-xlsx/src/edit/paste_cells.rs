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
//! - the other choices of Paste Special (values, no borders, column widths, a link, …) and its Operation, Skip blanks
//!   and Transpose: [`super::paste_special`].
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
//! Not copied yet: hyperlinks, and array and spill formulas (the snapshot of a block holding one is marked `array`: its
//! values, formats and links paste, its formulas do not). A transposed paste leaves conditional formats and column
//! widths behind. Refused with a message, before anything changes: a target off the sheet, in a
//! PivotTable or part of an array, a merge the target cuts in two, a rule stored in the file's extension data, a
//! sheet whose conditional formats were edited in this session (for a paste onto another sheet), and a fill larger
//! than a copy can be.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError, EditScope};
use serde_json::{json, Value};

use crate::address::{format_range, MAX_COL, MAX_ROW};
use crate::cf::manage::plan_set_range;
use crate::formula_translate::{translate_formula, transpose_formula};
use crate::model::{CellAddress, CellRange, CellStyle, ConditionalFormat, DataValidation};
use crate::numfmt::CellValue;
use crate::styles::style_at;

use super::cells::{
    base_style_id, cell_style_id, ensure_cell, get_cell, host_mut, prune_cell, refuse_in_pivot,
    set_style_id, write_input, write_value,
};
use super::cf_journal::CfEvent;
use super::host::{
    validation_from_snap, validation_to_snap, XlsxHost, DV_PART, LAYOUT_PART, NOTES_PART,
    SPARK_PART,
};
use super::move_cells::{overlap, range_of, rect_of, subtract, MoveRect, Rect};
use super::move_cells_cfdv::copied_cf_cross;
use super::paste_special::{
    combine, link_formula, styled, turned, value_from_clip, value_of, value_to_clip, Combined,
    Content, Look, Operand, Operation, PasteMode,
};
use super::shift_cells::apply_moved;
use super::style_patch::{cell_style_from_json, intern_style};

/// Refusal codes of `pasteCells`, which the host reports as the error's `code`.
pub const PASTE_REFUSAL_CODES: &[&str] = &[
    "paste_cells_bad_argument",
    "paste_cells_off_sheet",
    "paste_cells_array",
    "paste_cells_merge",
    "paste_cells_too_large",
    "paste_cells_cf",
    "paste_cells_cf_split",
    "paste_cells_array_source",
    "paste_cells_link_self",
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

pub(super) fn bad(message: impl AsRef<str>) -> EditError {
    refuse("paste_cells_bad_argument", message)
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
    /// The values the cells held (a formula's result, a number with all its digits).
    pub values: Vec<Vec<CellValue>>,
    /// The width of each copied column (`None`: the sheet's default).
    pub widths: Vec<Option<f64>>,
    /// An array or spill formula is in the block, so its formulas cannot be pasted.
    pub array: bool,
    /// Rows and columns are swapped: what `rows`, `values`, … hold is the block as it will be pasted.
    pub turned: bool,
}

impl CopyClip {
    fn height(&self) -> u32 {
        self.rows.len() as u32
    }

    fn width(&self) -> u32 {
        self.rows.first().map_or(0, Vec::len) as u32
    }

    /// Height and width of the block on its own sheet.
    fn source_size(&self) -> (u32, u32) {
        if self.turned {
            (self.width(), self.height())
        } else {
            (self.height(), self.width())
        }
    }

    fn source(&self) -> Rect {
        let (h, w) = self.source_size();
        (
            i64::from(self.row),
            i64::from(self.col),
            i64::from(self.row + h - 1),
            i64::from(self.col + w - 1),
        )
    }

    /// Where the cell pasted `i` down and `j` across was copied from.
    fn source_cell(&self, i: u32, j: u32) -> (u32, u32) {
        if self.turned {
            (self.row + j, self.col + i)
        } else {
            (self.row + i, self.col + j)
        }
    }

    /// Paste Special's Transpose: rows become columns.
    fn transposed(self) -> Self {
        fn swap<T: Clone>(rows: &[Vec<T>]) -> Vec<Vec<T>> {
            let width = rows.first().map_or(0, Vec::len);
            (0..width)
                .map(|c| rows.iter().map(|r| r[c].clone()).collect())
                .collect()
        }
        let flip = |r: &CellRange| CellRange {
            start: CellAddress {
                row: r.start.col,
                col: r.start.row,
            },
            end: CellAddress {
                row: r.end.col,
                col: r.end.row,
            },
        };
        Self {
            rows: swap(&self.rows),
            values: swap(&self.values),
            style_ids: swap(&self.style_ids),
            styles: self
                .styles
                .into_iter()
                .map(|s| CellStyle {
                    border: turned(&s.border),
                    ..s
                })
                .collect(),
            merges: self.merges.iter().map(flip).collect(),
            validations: self
                .validations
                .into_iter()
                .map(|v| DataValidation {
                    ranges: v.ranges.iter().map(flip).collect(),
                    ..v
                })
                .collect(),
            widths: Vec::new(),
            turned: !self.turned,
            ..self
        }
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
        let values = match v.get("values") {
            Some(values) => array(values, "clip.values")?
                .iter()
                .map(|line| {
                    array(line, "a clip value row")?
                        .iter()
                        .map(value_from_clip)
                        .collect::<Result<Vec<_>, _>>()
                })
                .collect::<Result<Vec<_>, _>>()?,
            None => return Err(bad("missing `values` in the clip")),
        };
        if values.len() != rows.len() || values.iter().any(|r| r.len() != width) {
            return Err(bad("clip.values must be as large as clip.rows"));
        }
        let widths = match v.get("widths") {
            Some(list) => array(list, "clip.widths")?
                .iter()
                .map(|w| {
                    if w.is_null() {
                        return Ok(None);
                    }
                    w.as_f64()
                        .filter(|w| w.is_finite() && *w >= 0.0)
                        .map(Some)
                        .ok_or_else(|| bad("a clip width must be a number or null"))
                })
                .collect::<Result<Vec<_>, _>>()?,
            None => vec![None; width],
        };
        if widths.len() != width {
            return Err(bad("clip.widths must name every copied column"));
        }
        Ok(Self {
            values,
            widths,
            array: v.get("array").and_then(Value::as_bool) == Some(true),
            turned: false,
            sheet: u32_of(field(v, "sheet")?, "clip.sheet")?,
            row: u32_of(field(v, "row")?, "clip.row")?,
            col: u32_of(field(v, "col")?, "clip.col")?,
            rows,
            styles,
            style_ids,
            merges,
            validations,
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

/// The snapshot of the block `range` of `sheet`, or `None` when it holds more than `cap` cells: the copy then pastes as
/// text only. A block with an array or spill formula is marked `array`.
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
    let array = ws
        .cells
        .iter()
        .any(|c| inside(c) && (c.array_range().is_some() || c.spill_anchor().is_some()));
    let Some(rows) = crate::editor::cell_inputs_block(&host.workbook, ws, &range_of(src), cap)
    else {
        return Ok(None);
    };
    let mut palette: Vec<Value> = Vec::new();
    let mut known: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    let mut style_ids: Vec<Vec<Value>> = Vec::with_capacity(h as usize);
    let mut values: Vec<Vec<Value>> = Vec::with_capacity(h as usize);
    for row in src.0..=src.2 {
        let mut line = Vec::with_capacity(w as usize);
        let mut held = Vec::with_capacity(w as usize);
        for col in src.1..=src.3 {
            let (row, col) = (row as u32, col as u32);
            let cell = get_cell(ws, row, col);
            held.push(cell.map_or(Value::Null, |c| value_to_clip(&value_of(&c.value))));
            // A cell that is not stored shows its row's, else its column's, format.
            let id = match cell {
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
        values.push(held);
    }
    let widths: Vec<Option<f64>> = (src.1..=src.3)
        .map(|col| {
            let col = col as u32;
            ws.columns
                .iter()
                .find(|c| col >= c.min && col <= c.max)
                .and_then(|c| c.width)
        })
        .collect();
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
        let mut next = rule.clone();
        // Its formulas are written for its first cell: they read the same from the first copied one.
        let first = |ranges: &[CellRange]| {
            (
                ranges.iter().map(|r| r.start.row).min().unwrap_or(0),
                ranges.iter().map(|r| r.start.col).min().unwrap_or(0),
            )
        };
        let (was, now) = (first(&rule.ranges), first(&pieces));
        let (dr, dc) = (
            now.0 as i32 + src.0 as i32 - was.0 as i32,
            now.1 as i32 + src.1 as i32 - was.1 as i32,
        );
        for f in [&mut next.formula1, &mut next.formula2]
            .into_iter()
            .flatten()
        {
            *f = translate_formula(f, dr, dc);
        }
        next.from_ext = false;
        next.ranges = pieces;
        validations.push(validation_to_snap(&next));
    }
    let mut clip = json!({
        "sheet": sheet,
        "row": src.0,
        "col": src.1,
        "rows": rows,
        "styles": palette,
        "styleIds": style_ids,
        "merges": merges,
        "validations": validations,
        "values": values,
        "widths": widths,
    });
    if array {
        clip["array"] = json!(true);
    }
    Ok(Some(clip))
}

/// A `pasteCells` that names the cells to copy (`from`: `{ "sheet", "range" }`) gets their snapshot as its `clip`, so a
/// host or an agent can copy and paste in one command.
pub(crate) fn resolve_source(host: &XlsxHost, args: &mut Value) -> Result<(), EditError> {
    if args.get("clip").is_some_and(|c| !c.is_null()) {
        return Ok(());
    }
    let Some(from) = args.get("from").filter(|v| !v.is_null()) else {
        return Ok(());
    };
    let sheet = u32_of(field(from, "sheet")?, "`from.sheet`")?;
    let range = from
        .get("range")
        .and_then(Value::as_str)
        .and_then(crate::address::parse_range)
        .ok_or_else(|| bad("`from.range` must be a cell range"))?;
    let clip = capture_clip(host, sheet, &range, CLIP_CELL_CAP)?.ok_or_else(|| {
        refuse(
            "paste_cells_too_large",
            "You can't copy this many cells in one step.",
        )
    })?;
    args["clip"] = clip;
    Ok(())
}

struct Plan {
    sheet: u32,
    row: u32,
    col: u32,
    mode: PasteMode,
    operation: Option<Operation>,
    skip_blanks: bool,
    /// The copied columns' widths come along.
    widths: bool,
    clip: CopyClip,
    /// How many copies of the block go down and across (1 and 1 for a plain paste).
    tiles: (u32, u32),
}

impl Plan {
    /// Whether the conditional formats of the copied cells come along (a transposed paste leaves them behind: their
    /// formulas are written for the block as it stood).
    fn brings_rules(&self) -> bool {
        self.mode.whole_look() && !self.clip.turned
    }

    /// The formula text `text` of the cell pasted `i` down and `j` across, read from its new place.
    fn moved(&self, text: &str, i: u32, j: u32) -> String {
        let (from, to) = (self.clip.source_cell(i, j), (self.row + i, self.col + j));
        if self.clip.turned {
            transpose_formula(text, from, to)
        } else {
            translate_formula(
                text,
                to.0 as i32 - from.0 as i32,
                to.1 as i32 - from.1 as i32,
            )
        }
    }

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
            operation: self.operation,
            skip_blanks: self.skip_blanks,
            widths: self.widths,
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
    let mut clip = CopyClip::from_json(field(args, "clip")?)?;
    let mode = PasteMode::parse(field(args, "mode")?)?;
    let flag = |key: &str| match args.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| bad(format!("`{key}` must be true or false"))),
    };
    if flag("transpose")? {
        clip = clip.transposed();
    }
    let operation = Operation::parse(args.get("operation"))?;
    if operation.is_some() && !matches!(mode.content(), Content::Formulas | Content::Values) {
        return Err(bad(
            "`operation` needs a mode that pastes values or formulas",
        ));
    }
    if clip.array && mode.content() == Content::Formulas {
        return Err(refuse(
            "paste_cells_array_source",
            "The copied cells hold an array formula, which can only be pasted with Paste, Values, Formats or Paste Link.",
        ));
    }
    let tiles = tiles_of(args, &clip)?;
    let plan = Plan {
        sheet: u32_of(field(args, "sheet")?, "`sheet`")?,
        row: u32_of(field(args, "row")?, "`row`")?,
        col: u32_of(field(args, "col")?, "`col`")?,
        mode,
        operation,
        skip_blanks: flag("skipBlanks")?,
        widths: (mode == PasteMode::ColumnWidths || flag("keepColumnWidths")?) && !clip.turned,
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
    let merged = plan.mode.whole_look()
        && (!plan.clip.merges.is_empty()
            || ws
                .merges
                .iter()
                .any(|m| overlap(rect_of(m), dest).is_some()));
    let kind = if plan.mode.content() == Content::Nothing {
        ChangeKind::Format
    } else {
        ChangeKind::Cells
    };
    // Conditional formats copied onto another sheet change both sheets' rule models: the whole workbook is snapshotted.
    if plan.clip.sheet != plan.sheet && plan.brings_rules() {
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
    let mut scopes = Vec::new();
    if plan.mode.writes_cells() {
        scopes.push(EditScope::Cells {
            sheet: plan.sheet,
            ranges,
        });
    }
    if plan.widths {
        scopes.push(EditScope::Parts {
            sheet: plan.sheet,
            parts: vec![LAYOUT_PART.to_owned()],
        });
    }
    if plan.mode.validations()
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
    if plan.mode.notes() {
        scopes.push(EditScope::Parts {
            sheet: plan.sheet,
            parts: vec![NOTES_PART.to_owned()],
        });
    }
    if scopes.is_empty() {
        scopes.push(EditScope::Parts {
            sheet: plan.sheet,
            parts: vec![DV_PART.to_owned()],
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
            let first =
                |pick: fn(&CellRange) -> u32| rule.ranges.iter().map(pick).min().unwrap_or(0);
            let (i, j) = (first(|r| r.start.row), first(|r| r.start.col));
            // A rule's formulas are written for its first cell: they read relatively, as in a copied formula.
            for f in [&mut next.formula1, &mut next.formula2]
                .into_iter()
                .flatten()
            {
                *f = plan.moved(f, i, j);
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
        let id = |sheet: u32| host.sheet(sheet).map(|s| s.sheet_id).map_err(bad);
        let event = CfEvent::Copy {
            from: id(rect.from)?,
            to: id(rect.to)?,
            rect,
        };
        apply_moved(host, event, vec![moved], false);
        host.dirty_sheets.insert(rect.to);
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
    let dest = plan.dest();
    if plan.mode == PasteMode::Link
        && plan.clip.sheet == plan.sheet
        && overlap(plan.clip.source(), dest).is_some()
    {
        return Err(refuse(
            "paste_cells_link_self",
            "You can't link cells to themselves. Select a place outside the copied cells.",
        ));
    }
    if plan.mode.writes_cells() {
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
    if u64::from(down) * u64::from(across) > CF_TILE_CAP
        && plan.brings_rules()
        && covers_rules(host, &plan)?
    {
        return Err(refuse(
            "paste_cells_cf",
            "You can't paste here: the copied cells have conditional formatting and the selection holds too many copies of them. Select fewer cells.",
        ));
    }
    // Paste (not Paste Formatting) copies the notes of the copied cells. Every copy is planned before the first cell is
    // written, so a refusal (a threaded comment) changes nothing and the source is read before any tile lands on it.
    let mut note_copies = Vec::new();
    if plan.mode.notes() {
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
                    tile.clip.turned,
                )?;
                note_copies.push((tile, copies));
            }
        }
    }
    // The formulas that read the block are marked once, after the last cell.
    host.begin_value_batch();
    let written = (0..down)
        .flat_map(|i| (0..across).map(move |j| (i, j)))
        .try_for_each(|(i, j)| paste_one(host, &plan.tile(i, j)));
    host.end_value_batch();
    written?;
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
    if plan.widths {
        let pairs: Vec<(u32, Option<f64>)> = plan
            .clip
            .widths
            .iter()
            .cycle()
            .take(plan.span().1 as usize)
            .enumerate()
            .map(|(j, w)| (plan.col + j as u32, *w))
            .collect();
        super::structure::set_column_widths(host, plan.sheet, &pairs)?;
    }
    host.dirty_sheets.insert(plan.sheet);
    host.styles_dirty = true;
    Ok(plan.sheet)
}

fn copies_sparklines(host: &XlsxHost, plan: &Plan) -> bool {
    plan.mode.sparklines()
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
            let from = plan.clip.source_cell(i % h, j % w);
            (at(from.0, from.1), at(plan.row + i, plan.col + j))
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
    if plan.mode.whole_look() {
        paste_merges(host, plan)?;
    }
    if plan.mode.writes_cells() {
        paste_block(host, plan)?;
    }
    if plan.mode.validations() {
        paste_validations(host, plan)?;
    }
    if plan.brings_rules() {
        paste_conditional_formats(host, plan)?;
    }
    Ok(())
}

/// The merges of the target a paste without the copied look keeps, or the reason to refuse it: a value under a merge
/// would be there and never seen.
fn kept_merges(host: &XlsxHost, plan: &Plan) -> Result<Vec<Rect>, EditError> {
    if plan.mode.whole_look() {
        return Ok(Vec::new());
    }
    let dest = plan.dest();
    Ok(host
        .sheet(plan.sheet)
        .map_err(bad)?
        .merges
        .iter()
        .map(rect_of)
        .filter(|m| overlap(*m, dest).is_some())
        .collect())
}

fn paste_block(host: &mut XlsxHost, plan: &Plan) -> Result<(), EditError> {
    let clip = &plan.clip;
    let ids: Vec<u32> = if plan.mode.look() == Look::Full {
        clip.styles
            .iter()
            .map(|s| intern_style(&mut host.workbook.styles, &mut host.style_cache, s.clone()))
            .collect()
    } else {
        Vec::new()
    };
    let source_sheet = (clip.sheet != plan.sheet)
        .then(|| host.sheet(clip.sheet).map(|s| s.name.clone()).map_err(bad))
        .transpose()?;
    let single = clip.height() == 1 && clip.width() == 1;
    let merges = kept_merges(host, plan)?;
    let plain = style_at(&host.workbook.styles, None).clone();
    // A mixed format by what the cell had and what was copied: a block has few of them.
    let mut mixed: std::collections::HashMap<(Option<u32>, Option<usize>), u32> =
        std::collections::HashMap::new();
    let content = plan.mode.content();
    for i in 0..clip.height() {
        for j in 0..clip.width() {
            let (row, col) = (plan.row + i, plan.col + j);
            let (text, value) = (
                &clip.rows[i as usize][j as usize],
                &clip.values[i as usize][j as usize],
            );
            let blank = text.is_empty() && matches!(value, CellValue::Blank);
            if plan.skip_blanks && blank && content != Content::Nothing {
                continue;
            }
            let hidden = merges.iter().any(|m| {
                (m.0..=m.2).contains(&i64::from(row))
                    && (m.1..=m.3).contains(&i64::from(col))
                    && (m.0, m.1) != (i64::from(row), i64::from(col))
            });
            if hidden && content != Content::Nothing {
                if blank || single {
                    continue;
                }
                return Err(refuse(
                    "paste_cells_merge",
                    "To do this, all the merged cells need to be the same size. Unmerge the cells first.",
                ));
            }
            refuse_in_pivot(host, plan.sheet, row, col)?;
            host.mark_touched(plan.sheet, row, col);
            let had = {
                let ws = host.sheet(plan.sheet).map_err(bad)?;
                plan.operation
                    .map(|_| Operand::of_cell(get_cell(ws, row, col)))
            };
            let source_style = clip.style_ids[i as usize][j as usize];
            let look = match plan.mode.look() {
                // A linked date would read as a serial number in a cell nobody formatted.
                Look::Keep if content == Content::Link => {
                    let ws = host.sheet(plan.sheet).map_err(bad)?;
                    let own = cell_style_id(ws, row, col);
                    if style_at(&host.workbook.styles, own).num_fmt == "General" {
                        Look::NumberFormat
                    } else {
                        Look::Keep
                    }
                }
                look => look,
            };
            let id = match look {
                Look::Keep => None,
                Look::Full => Some(source_style.map_or(0, |n| ids[n])),
                look => {
                    let own = cell_style_id(host.sheet(plan.sheet).map_err(bad)?, row, col);
                    let id = match mixed.get(&(own, source_style)) {
                        Some(id) => *id,
                        None => {
                            let source = source_style.map_or(&plain, |n| &clip.styles[n]);
                            let next = styled(look, style_at(&host.workbook.styles, own), source);
                            let id = intern_style(
                                &mut host.workbook.styles,
                                &mut host.style_cache,
                                next,
                            );
                            mixed.insert((own, source_style), id);
                            id
                        }
                    };
                    Some(id)
                }
            };
            if let Some(id) = id {
                let ws = host.sheet_mut(plan.sheet).map_err(bad)?;
                ws.ensure_cell_pos();
                set_style_id(ensure_cell(ws, row, col), id);
            }
            // The format is in place first, so a Text-format cell keeps what the text says.
            let formula = || plan.moved(text, i, j);
            match (content, plan.operation, had) {
                (Content::Nothing, ..) => {}
                (Content::Link, ..) => {
                    let (r, c) = clip.source_cell(i, j);
                    let link = link_formula(source_sheet.as_deref(), r, c, single);
                    write_formula(host, plan.sheet, row, col, &link)?;
                }
                (_, Some(op), Some(had)) => {
                    let take = if content == Content::Formulas && text.starts_with('=') {
                        Operand::Formula(formula()[1..].to_owned())
                    } else {
                        Operand::of_value(value)
                    };
                    match combine(op, &had, &take) {
                        None => {}
                        Some(Combined::Value(v)) => write_value(host, plan.sheet, row, col, &v)?,
                        Some(Combined::Formula(f)) => {
                            write_formula(host, plan.sheet, row, col, &f)?;
                        }
                    }
                }
                (Content::Values, ..) => write_value(host, plan.sheet, row, col, value)?,
                (Content::Formulas, ..) => {
                    if text.starts_with('=') {
                        write_input(host, plan.sheet, row, col, &formula())?;
                    } else if look == Look::Full {
                        write_input(host, plan.sheet, row, col, text)?;
                    } else {
                        // The text of a date or a percentage would bring its number format along.
                        write_value(host, plan.sheet, row, col, value)?;
                    }
                }
            }
            let ws = host.sheet_mut(plan.sheet).map_err(bad)?;
            prune_cell(ws, row, col);
        }
    }
    Ok(())
}

/// A formula made by the paste itself (a link, an operation): a formula in a Text-format cell too.
fn write_formula(
    host: &mut XlsxHost,
    sheet: u32,
    row: u32,
    col: u32,
    text: &str,
) -> Result<(), EditError> {
    write_input(host, sheet, row, col, text)?;
    let ws = host.sheet_mut(sheet).map_err(bad)?;
    let cell = ensure_cell(ws, row, col);
    if cell.formula.is_none() {
        cell.formula = Some(text.trim_start_matches('=').to_owned());
        cell.value = crate::model::DumpCellValue::Null;
        host.note_value_edit(sheet, row, col);
    }
    Ok(())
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
