// SPDX-License-Identifier: MIT
//! Excel's automatic sizing after an edit, run inside the same undo step as the edit that caused it.
//!
//! * A number or date typed into a cell, or a number format applied to it, widens its column when the
//!   shown text would not fit (otherwise the cell paints `########`). Only a column whose width was never
//!   set by hand is widened (`customWidth` is not `true`), only wider, and the width is stored without
//!   `customWidth`, as Excel stores an automatic width.
//! * A row grows (or, after a format change, shrinks) to fit wrapped text and font sizes unless its height
//!   was set by hand (`customHeight`). The height is stored as `ht` without `customHeight`.
//!
//! The measuring is the grid's own: [`cell_view`] gives the text the grid paints and its font, and
//! [`estimate_width`] is the width estimate the grid falls back to until the canvas has measured a string.
//! The widths come out in the same units, with the same padding, as the loader's header double-click AutoFit
//! (`xlsx-header-resize.js`).

use std::collections::{BTreeMap, BTreeSet};

use nitro_xml_opc::edit::EditError;
use serde_json::Value;

use super::cells::{arg_u32, parse_style_args};
use super::host::XlsxHost;
use super::structure::edit_columns;
use super::wrap_metrics;
use crate::model::{ActiveWorksheet, CellAddress, CellRange, FittedRow, RowInfo};
use crate::sheet_access::CellIndex;
use crate::styles::style_at;
use crate::view::cell_paint::css_font;
use crate::view::cell_view::{cell_view, effective_style_id, CellViewOptions};
use crate::view::fake_measure::estimate_width;
use crate::view::sheets_ref::AllSheetsRef;
use crate::view::types::{CellView, FontView};
use crate::view::units::{column_width_to_pixels, default_column_pixels, DEFAULT_MAX_DIGIT_WIDTH};

/// `EditScope::Parts` tag for an edit that may resize columns and rows: the snapshot then carries the
/// sheet's column widths and the heights of the rows named by `row:<n>` entries.
pub const SIZES_PART: &str = "sizes";
/// Prefix of the `EditScope::Parts` entries naming a row whose height may change.
pub const ROW_PART_PREFIX: &str = "row:";

/// Text padding inside a cell, each side (the grid's own constant).
const PADDING_PX: f64 = 2.0;
/// Room added to the widest text, the same as the loader's AutoFit.
const AUTOFIT_PAD_PX: f64 = 8.0;
const MAX_WIDTH: f64 = 255.0;
/// Excel's row height for one line, as a multiple of the font size in points, rounded up to 0.75 pt.
const LINE_PER_FONT_PT: f64 = 1.3125;
const HEIGHT_STEP_PT: f64 = 0.75;
/// A row is only changed when the fit differs from what it has by more than this, so a row Excel sized
/// itself is not nudged by the estimate's rounding.
const HEIGHT_TOLERANCE_PT: f64 = 1.0;
const MAX_ROW_SPAN: u32 = 4_096;
/// The tallest row Excel stores, in points (`setRowHeight` clamps to the same).
const MAX_ROW_HEIGHT_PT: f64 = 409.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowFit {
    /// Rows keep their height.
    Off,
    /// A row may only grow (typing never shrinks a row Excel or the file sized).
    Grow,
    /// A row grows or shrinks to fit (a format change such as Wrap Text off or a smaller font).
    Fit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Cell { row: u32, col: u32 },
    Range(CellRange),
}

/// What to size after an edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoSize {
    pub sheet: u32,
    pub target: Target,
    /// Widen the columns of numbers whose text does not fit.
    pub widen: bool,
    /// Formula results count as well: true for a format change, which leaves them as they are. An entry's own result is
    /// calculated after it, so [`apply_results`] looks at that one then.
    pub results: bool,
    pub rows: RowFit,
}

impl AutoSize {
    /// The `EditScope::Parts` entries the edit's undo snapshot needs, or `None` when the target spans too many
    /// rows to name (the caller snapshots the whole sheet).
    pub fn scope_parts(&self) -> Option<Vec<String>> {
        let (first, last) = match &self.target {
            Target::Cell { row, .. } => (*row, *row),
            Target::Range(r) => (r.start.row.min(r.end.row), r.start.row.max(r.end.row)),
        };
        if last - first >= MAX_ROW_SPAN {
            return None;
        }
        let mut parts = vec![SIZES_PART.to_owned()];
        parts.extend((first..=last).map(|r| format!("{ROW_PART_PREFIX}{r}")));
        Some(parts)
    }
}

/// The sizing an op asks for, parsed from its arguments before it runs (a malformed argument is the same
/// refusal the op itself gives). `None` for ops that never resize.
///
/// `setCellInput` sizes only when it carries `"typed": true`: a person typing (the cell editor, the formula bar,
/// Ctrl+;). A host writing a value through `applyEdit` is not typing, as a script assigning `Range.Value` in Excel
/// leaves the column alone.
pub fn plan(id: &str, args: &Value) -> Result<Option<AutoSize>, EditError> {
    match id {
        "setCellInput" => {
            if !is_typed(args)? {
                return Ok(None);
            }
            let sheet = arg_u32(args, "sheet")?;
            let row = arg_u32(args, "row")?;
            let col = arg_u32(args, "col")?;
            Ok(Some(AutoSize {
                sheet,
                target: Target::Cell { row, col },
                widen: true,
                results: false,
                rows: RowFit::Grow,
            }))
        }
        // Ctrl+Enter: one entry typed into every cell of the selection sizes the block like the same text typed once.
        "replaceCells" => {
            if !is_typed(args)? {
                return Ok(None);
            }
            let cells = super::replace::cells_from_args(args)?;
            let Some(first) = cells.first() else {
                return Ok(None);
            };
            let sheet = first.sheet;
            let mine = || cells.iter().filter(|c| c.sheet == sheet);
            let bound = |pick: fn(&super::replace::CellText) -> u32, low: bool| {
                let values = mine().map(pick);
                if low { values.min() } else { values.max() }.unwrap_or(0)
            };
            Ok(Some(AutoSize {
                sheet,
                target: Target::Range(CellRange {
                    start: CellAddress {
                        row: bound(|c| c.row, true),
                        col: bound(|c| c.col, true),
                    },
                    end: CellAddress {
                        row: bound(|c| c.row, false),
                        col: bound(|c| c.col, false),
                    },
                }),
                widen: true,
                results: false,
                rows: RowFit::Grow,
            }))
        }
        "applyStyle" | "formatCells" => {
            let (sheet, range, patch, _) = parse_style_args(args)?;
            let widen = patch.num_fmt.is_some();
            let rows = if patch.alignment.is_some() || patch.font.is_some() {
                RowFit::Fit
            } else {
                RowFit::Off
            };
            if !widen && rows == RowFit::Off {
                return Ok(None);
            }
            Ok(Some(AutoSize {
                sheet,
                target: Target::Range(range),
                widen,
                results: true,
                rows,
            }))
        }
        _ => Ok(None),
    }
}

/// Whether a `setCellInput` is a person's typing. The key is optional, and a value that is not a boolean is refused.
pub fn is_typed(args: &Value) -> Result<bool, EditError> {
    match args.get("typed") {
        None => Ok(false),
        Some(v) => v.as_bool().ok_or_else(|| EditError::Other {
            message: "setCellInput `typed` must be true or false".into(),
        }),
    }
}

fn column_px(sheet: &ActiveWorksheet, col: u32) -> i32 {
    let default = default_column_pixels(sheet.default_col_width, DEFAULT_MAX_DIGIT_WIDTH, 8.0);
    match sheet.columns.iter().find(|c| c.min <= col && col <= c.max) {
        Some(c) if c.hidden == Some(true) => 0,
        Some(c) => c.width.map_or(default, |w| {
            column_width_to_pixels(w, DEFAULT_MAX_DIGIT_WIDTH)
        }),
        None => default,
    }
}

fn column_is_custom(sheet: &ActiveWorksheet, col: u32) -> bool {
    sheet
        .columns
        .iter()
        .find(|c| c.min <= col && col <= c.max)
        .is_some_and(|c| c.custom_width == Some(true))
}

/// Excel's column width (characters) for a pixel width; the inverse of `column_width_to_pixels`.
fn pixels_to_width(px: f64) -> f64 {
    let mdw = DEFAULT_MAX_DIGIT_WIDTH;
    let mut w = (px.max(0.0) * 256.0 / mdw).ceil() / 256.0;
    while f64::from(column_width_to_pixels(w, mdw)) < px {
        w += 1.0 / 256.0;
    }
    w
}

fn line_height_pt(font_px: f64) -> f64 {
    let pt = font_px * 0.75;
    ((pt * LINE_PER_FONT_PT) / HEIGHT_STEP_PT).ceil() * HEIGHT_STEP_PT
}

/// Width of `text` in the font the cell is painted in: Calibri's own advances for Calibri (and Carlito, which paints in
/// its place), the grid's coarse estimate for any other family.
fn text_width(text: &str, font: &FontView) -> f64 {
    if wrap_metrics::is_calibri_family(&font.family) {
        wrap_metrics::calibri_width(text, font.size_px, font.bold)
    } else {
        estimate_width(text, &css_font(font, 100.0))
    }
}

/// Lines `text` takes when wrapped to `inner` pixels: each explicit line break starts a line, and words move
/// to the next line when they no longer fit; a word wider than a line is cut.
fn wrapped_lines(text: &str, inner: f64, font: &FontView) -> u32 {
    let space = text_width(" ", font);
    let mut lines = 0u32;
    for segment in text.split('\n') {
        lines += 1;
        let mut used = 0.0f64;
        let mut first = true;
        for word in segment.split(' ') {
            let w = text_width(word, font);
            let add = if first { w } else { space + w };
            if first || used + add <= inner {
                used += add;
            } else {
                lines += 1;
                used = w;
            }
            first = false;
            if inner > 0.0 && used > inner {
                let extra = (used / inner).ceil() as u32 - 1;
                lines += extra;
                used -= f64::from(extra) * inner;
            }
        }
    }
    lines
}

/// Points a row needs, and whether that was counted in lines of wrapped text, which the font on screen decides.
#[derive(Debug, Clone, Copy)]
struct Need {
    points: f64,
    wraps: bool,
}

struct Computed {
    /// Pixel width each column needs for its numbers.
    widths: BTreeMap<u32, f64>,
    /// What each row needs for its cells.
    heights: BTreeMap<u32, Need>,
}

fn merged(sheet: &ActiveWorksheet, row: u32, col: u32) -> bool {
    sheet
        .merges
        .iter()
        .any(|m| row >= m.start.row && row <= m.end.row && col >= m.start.col && col <= m.end.col)
}

fn compute(host: &XlsxHost, plan: &AutoSize) -> Result<Computed, EditError> {
    let sheet = host
        .sheet(plan.sheet)
        .map_err(|message| EditError::Other { message })?;
    let built;
    let index: &CellIndex = if sheet.cell_pos.synced_len() == sheet.cells.len() {
        &sheet.cell_pos
    } else {
        built = CellIndex::build(sheet);
        &built
    };
    let cells: Vec<(u32, u32)> = match &plan.target {
        Target::Cell { row, col } => vec![(*row, *col)],
        Target::Range(r) => {
            let (r0, r1) = (r.start.row.min(r.end.row), r.start.row.max(r.end.row));
            let (c0, c1) = (r.start.col.min(r.end.col), r.start.col.max(r.end.col));
            sheet
                .cells
                .iter()
                .filter(|c| c.row >= r0 && c.row <= r1 && c.col >= c0 && c.col <= c1)
                .map(|c| (c.row, c.col))
                .collect()
        }
    };
    let all = AllSheetsRef::Dense(&host.sheets);
    let view_of = |row: u32, col: u32| {
        cell_view(
            &host.workbook,
            sheet,
            index,
            row,
            col,
            CellViewOptions {
                sheet_index: Some(plan.sheet as usize),
                all_sheets: Some(all),
                not_in_merge: true,
                ..CellViewOptions::default()
            },
        )
    };
    let mut widths: BTreeMap<u32, f64> = BTreeMap::new();
    if plan.widen {
        for &(row, col) in &cells {
            if merged(sheet, row, col) {
                continue;
            }
            let Some(cell) = index.get(sheet, row, col) else {
                continue;
            };
            if cell.formula.is_some() && !plan.results {
                continue;
            }
            let view = view_of(row, col);
            if !view.is_number || view.text.is_empty() || view.rich.is_some() {
                continue;
            }
            // General numbers drop decimals to fit (Excel never widens for those); integers widen.
            let num_fmt = &style_at(
                &host.workbook.styles,
                Some(effective_style_id(sheet, index, row, col)),
            )
            .num_fmt;
            if num_fmt == "General" && (cell.formula.is_some() || view.text.contains(['.', 'E'])) {
                continue;
            }
            let font = css_font(&view.font, 100.0);
            let need = estimate_width(&view.text, &font).ceil() + AUTOFIT_PAD_PX;
            let entry = widths.entry(col).or_insert(0.0);
            *entry = entry.max(need);
        }
    }
    let mut heights: BTreeMap<u32, Need> = BTreeMap::new();
    if plan.rows != RowFit::Off {
        let mut rows: Vec<u32> = cells.iter().map(|c| c.0).collect();
        rows.sort_unstable();
        rows.dedup();
        for row in rows {
            heights.insert(row, row_need(sheet, index, row, &view_of));
        }
    }
    Ok(Computed { widths, heights })
}

/// Points row `row` needs: the sheet's default height at least, the tallest font among its cells (a formatted empty
/// cell counts, as in Excel), and wrapped text on as many lines as its column's width gives it. Turned
/// text takes the height it reaches at its angle, stacked text a line per letter. Merged cells are left out, as Excel
/// leaves them out of AutoFit.
fn row_need(
    sheet: &ActiveWorksheet,
    index: &CellIndex,
    row: u32,
    view_of: &dyn Fn(u32, u32) -> CellView,
) -> Need {
    let mut need = sheet.default_row_height;
    let Some(cols) = index.row_cols(row) else {
        return Need {
            points: need,
            wraps: false,
        };
    };
    let mut wraps = false;
    for col in cols.collect::<Vec<_>>() {
        if merged(sheet, row, col) {
            continue;
        }
        let view = view_of(row, col);
        let line = line_height_pt(view.font.size_px);
        if !view.text.is_empty() && (view.rotation != 0.0 || view.vertical_text) {
            let reach = if view.vertical_text {
                view.text.chars().count() as f64 * line
            } else {
                let angle = view.rotation.abs().to_radians();
                let long = estimate_width(&view.text, &css_font(&view.font, 100.0));
                (long + 2.0 * PADDING_PX) * 0.75 * angle.sin() + line * angle.cos()
            };
            need = need.max(reach);
            continue;
        }
        let lines = if view.text.is_empty() {
            1
        } else if view.wrap && !view.is_number {
            let inner = f64::from(column_px(sheet, col)) - 2.0 * PADDING_PX - view.indent_px;
            if inner <= 0.0 {
                1
            } else {
                wraps = true;
                wrapped_lines(&view.text, inner, &view.font)
            }
        } else {
            1
        };
        need = need.max(f64::from(lines) * line);
    }
    Need {
        points: need.min(MAX_ROW_HEIGHT_PT),
        wraps,
    }
}

/// The height a fitted row stores: none when it is the sheet's default.
fn stored_height(points: f64, default: f64) -> Option<f64> {
    ((points - default).abs() > HEIGHT_TOLERANCE_PT).then_some(points)
}

/// Remember a row fitted by its wrapped lines, so [`refit_shown`] can look at it again.
fn note_fit(sheet: &mut ActiveWorksheet, row: u32, need: Need, stored: Option<f64>) {
    if need.wraps {
        let fit = FittedRow {
            stored,
            shown: None,
        };
        sheet.fitted.0.insert(row, fit);
    } else {
        sheet.fitted.0.remove(&row);
    }
}

/// The font the grid paints with changed its widths (a web font finished loading): show every row this session fitted
/// by its wrapped lines at the height its text needs now. View state only: no stored height changes. Returns whether
/// any row is shown at another height than before.
pub fn refit_shown(host: &mut XlsxHost) -> bool {
    let mut changed = false;
    for at in 0..host.sheets.len() {
        if host.sheets[at].fitted.0.is_empty() {
            continue;
        }
        let sheet = &host.sheets[at];
        let built;
        let index: &CellIndex = if sheet.cell_pos.synced_len() == sheet.cells.len() {
            &sheet.cell_pos
        } else {
            built = CellIndex::build(sheet);
            &built
        };
        let all = AllSheetsRef::Dense(&host.sheets);
        let view_of = |row: u32, col: u32| {
            cell_view(
                &host.workbook,
                sheet,
                index,
                row,
                col,
                CellViewOptions {
                    sheet_index: Some(at),
                    all_sheets: Some(all),
                    not_in_merge: true,
                    ..CellViewOptions::default()
                },
            )
        };
        let default = sheet.default_row_height;
        let mut next = sheet.fitted.clone();
        for (row, fit) in &mut next.0 {
            let need = row_need(sheet, index, *row, &view_of).points;
            let same = (need - fit.stored.unwrap_or(default)).abs() <= HEIGHT_TOLERANCE_PT;
            fit.shown = (!same).then_some(need);
        }
        changed |= next != sheet.fitted;
        host.sheets[at].fitted = next;
    }
    changed
}

/// The `autoFitRowHeight` command: `{"sheet": n, "rows": [row, ...], "spans": [[first, last], ...]}` with 0-based
/// rows; at least one row or span. A malformed list is refused and nothing changes.
pub fn autofit_command(host: &mut XlsxHost, args: &Value) -> Result<(), EditError> {
    let bad = |what: &str| EditError::Other {
        message: format!("autoFitRowHeight: {what}"),
    };
    let row_of = |v: &Value| -> Result<u32, EditError> {
        v.as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| bad("rows must be non-negative integers"))
    };
    let list = |key: &str| -> Result<&[Value], EditError> {
        match args.get(key) {
            None => Ok(&[]),
            Some(v) => v
                .as_array()
                .map(Vec::as_slice)
                .ok_or_else(|| bad(&format!("{key} must be an array"))),
        }
    };
    let sheet = arg_u32(args, "sheet")?;
    let rows = list("rows")?
        .iter()
        .map(row_of)
        .collect::<Result<Vec<_>, _>>()?;
    let spans = list("spans")?
        .iter()
        .map(|s| match s.as_array().map(Vec::as_slice) {
            Some([a, b]) => {
                let (a, b) = (row_of(a)?, row_of(b)?);
                Ok((a.min(b), a.max(b)))
            }
            _ => Err(bad("each span must be [first, last]")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if rows.is_empty() && spans.is_empty() {
        return Err(bad("name at least one row or span"));
    }
    autofit_rows(host, sheet, &rows, &spans)?;
    Ok(())
}

/// AutoFit Row Height: each named row (`rows`, plus every row holding a cell or a row record inside `spans`, so a
/// whole-sheet selection costs what the data costs) is fitted to its content and made automatic again: `customHeight`
/// is cleared, and `ht` is written only when the fit differs from the sheet's default height, as Excel writes it.
/// Hidden rows stay as they are. Returns whether any row changed.
pub fn autofit_rows(
    host: &mut XlsxHost,
    sheet_index: u32,
    rows: &[u32],
    spans: &[(u32, u32)],
) -> Result<bool, EditError> {
    let fits: BTreeMap<u32, Need> = {
        let sheet = host
            .sheet(sheet_index)
            .map_err(|message| EditError::Other { message })?;
        let built;
        let index: &CellIndex = if sheet.cell_pos.synced_len() == sheet.cells.len() {
            &sheet.cell_pos
        } else {
            built = CellIndex::build(sheet);
            &built
        };
        let mut wanted: BTreeSet<u32> = rows.iter().copied().collect();
        let in_spans = |row: u32| {
            spans
                .iter()
                .any(|&(first, last)| first <= row && row <= last)
        };
        if !spans.is_empty() {
            wanted.extend(sheet.cells.iter().map(|c| c.row).filter(|&r| in_spans(r)));
            wanted.extend(sheet.row_info.keys().copied().filter(|&r| in_spans(r)));
        }
        let all = AllSheetsRef::Dense(&host.sheets);
        let view_of = |row: u32, col: u32| {
            cell_view(
                &host.workbook,
                sheet,
                index,
                row,
                col,
                CellViewOptions {
                    sheet_index: Some(sheet_index as usize),
                    all_sheets: Some(all),
                    not_in_merge: true,
                    ..CellViewOptions::default()
                },
            )
        };
        wanted
            .into_iter()
            .map(|row| (row, row_need(sheet, index, row, &view_of)))
            .collect()
    };
    let sheet = host
        .sheet_mut(sheet_index)
        .map_err(|message| EditError::Other { message })?;
    let default = sheet.default_row_height;
    let mut changed = false;
    for (row, need) in fits {
        let existing = sheet.row_info.get(&row).cloned().unwrap_or_default();
        if existing.hidden == Some(true) {
            continue;
        }
        let mut info = existing.clone();
        info.custom_height = None;
        info.height = stored_height(need.points, default);
        note_fit(sheet, row, need, info.height);
        if info == existing {
            continue;
        }
        if info == RowInfo::default() {
            sheet.row_info.remove(&row);
        } else {
            sheet.row_info.insert(row, info);
        }
        changed = true;
    }
    if changed {
        host.dirty_sheets.insert(sheet_index);
    }
    Ok(changed)
}

/// The second look at a typed formula, once its result is known: `=TODAY()` in a narrow column widens it, as a typed date
/// does. `None` when the entry `plan` was made for holds no formula.
pub fn result_plan(host: &XlsxHost, plan: &AutoSize) -> Option<AutoSize> {
    if !plan.widen || plan.results {
        return None;
    }
    let sheet = host.sheet(plan.sheet).ok()?;
    let formula = match &plan.target {
        Target::Cell { row, col } => sheet
            .find_cell_pos(*row, *col)
            .is_some_and(|p| sheet.cells[p].formula.is_some()),
        Target::Range(r) => sheet
            .find_cell_pos(r.start.row, r.start.col)
            .is_some_and(|p| sheet.cells[p].formula.is_some()),
    };
    formula.then(|| AutoSize {
        results: true,
        rows: RowFit::Off,
        ..plan.clone()
    })
}

/// A new table's header names keep clear of their filter buttons: each column that was never sized by hand widens to its
/// name in bold plus the button, as Excel does.
pub fn fit_headers(
    host: &mut XlsxHost,
    sheet_index: u32,
    range: &CellRange,
) -> Result<(), EditError> {
    const BUTTON_PX: f64 = 18.0;
    let wants: Vec<(u32, f64)> = {
        let sheet = host
            .sheet(sheet_index)
            .map_err(|message| EditError::Other { message })?;
        let index = CellIndex::build(sheet);
        (range.start.col..=range.end.col)
            .filter(|&col| !column_is_custom(sheet, col) && column_px(sheet, col) > 0)
            .map(|col| {
                let view = cell_view(
                    &host.workbook,
                    sheet,
                    &index,
                    range.start.row,
                    col,
                    CellViewOptions {
                        sheet_index: Some(sheet_index as usize),
                        all_sheets: Some(AllSheetsRef::Dense(&host.sheets)),
                        ..CellViewOptions::default()
                    },
                );
                let bold = FontView {
                    bold: true,
                    ..(*view.font).clone()
                };
                let need = text_width(&view.text, &bold).ceil() + 2.0 * PADDING_PX + BUTTON_PX;
                (col, need)
            })
            .filter(|&(col, need)| need > f64::from(column_px(sheet, col)))
            .collect()
    };
    let sheet = host
        .sheet_mut(sheet_index)
        .map_err(|message| EditError::Other { message })?;
    for (col, need) in wants {
        let width = pixels_to_width(need).min(MAX_WIDTH);
        edit_columns(sheet, &[col], |info| {
            info.width = Some(width);
            info.best_fit = Some(true);
        });
    }
    Ok(())
}

/// The columns of a PivotTable widen to what it holds: Excel's "Autofit column widths on update". A column sized by
/// hand keeps its width, and none gets narrower.
pub fn fit_pivot(
    host: &mut XlsxHost,
    sheet_index: u32,
    range: &CellRange,
) -> Result<(), EditError> {
    /// The button of a header or a filter.
    const BUTTON_PX: f64 = 18.0;
    /// A long report is measured by its first rows.
    const ROWS: u32 = 500;
    let sheet = host
        .sheet(sheet_index)
        .map_err(|message| EditError::Other { message })?;
    let index = CellIndex::build(sheet);
    let last = range.end.row.min(range.start.row + ROWS);
    let mut wants: Vec<(u32, f64)> = Vec::new();
    for col in range.start.col..=range.end.col {
        if column_is_custom(sheet, col) || column_px(sheet, col) == 0 {
            continue;
        }
        let mut need = 0.0_f64;
        for row in range.start.row..=last {
            if index.get(sheet, row, col).is_none() {
                continue;
            }
            let view = cell_view(
                &host.workbook,
                sheet,
                &index,
                row,
                col,
                CellViewOptions {
                    sheet_index: Some(sheet_index as usize),
                    all_sheets: Some(AllSheetsRef::Dense(&host.sheets)),
                    ..CellViewOptions::default()
                },
            );
            need = need.max(text_width(&view.text, &view.font).ceil() + 2.0 * PADDING_PX);
        }
        if need > 0.0 {
            need += BUTTON_PX;
            if need > f64::from(column_px(sheet, col)) {
                wants.push((col, need));
            }
        }
    }
    let sheet = host
        .sheet_mut(sheet_index)
        .map_err(|message| EditError::Other { message })?;
    for (col, need) in wants {
        let width = pixels_to_width(need).min(MAX_WIDTH);
        edit_columns(sheet, &[col], |info| {
            info.width = Some(width);
            info.best_fit = Some(true);
        });
    }
    Ok(())
}

/// Sizes columns and rows for an edit that has just been applied. Returns whether any size changed.
pub fn apply(host: &mut XlsxHost, plan: &AutoSize) -> Result<bool, EditError> {
    let Computed { widths, heights } = compute(host, plan)?;
    let sheet = host
        .sheet_mut(plan.sheet)
        .map_err(|message| EditError::Other { message })?;
    let mut changed = false;
    for (col, need_px) in widths {
        if column_is_custom(sheet, col) {
            continue;
        }
        let current = column_px(sheet, col);
        // A hidden column stays hidden; a column already wide enough stays as it is.
        if current == 0 || f64::from(current) >= need_px {
            continue;
        }
        let width = pixels_to_width(need_px).min(MAX_WIDTH);
        edit_columns(sheet, &[col], |info| {
            info.width = Some(width);
            info.best_fit = Some(true);
        });
        changed = true;
    }
    let default = sheet.default_row_height;
    for (row, need) in heights {
        let existing = sheet.row_info.get(&row).cloned().unwrap_or_default();
        if existing.custom_height == Some(true) || existing.hidden == Some(true) {
            continue;
        }
        let current = sheet
            .shown_height(row)
            .or(existing.height)
            .unwrap_or(default);
        let diff = need.points - current;
        let moves = match plan.rows {
            RowFit::Off => false,
            RowFit::Grow => diff > HEIGHT_TOLERANCE_PT,
            RowFit::Fit => diff.abs() > HEIGHT_TOLERANCE_PT,
        };
        if !moves {
            continue;
        }
        let mut info = existing;
        info.height = stored_height(need.points, default);
        note_fit(sheet, row, need, info.height);
        if info == RowInfo::default() {
            sheet.row_info.remove(&row);
        } else {
            sheet.row_info.insert(row, info);
        }
        changed = true;
    }
    if changed {
        host.dirty_sheets.insert(plan.sheet);
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use crate::editor::{EditorSession, SelectionTarget};
    use crate::model::{ActiveWorksheet, ColumnInfo};
    use serde_json::json;
    use std::path::Path;

    const ROW: u32 = 3000;
    const COL: u32 = 40;
    const AT: &str = "AO3001";

    fn bytes() -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    fn open() -> EditorSession {
        EditorSession::open(&bytes()).expect("open")
    }

    fn type_into(s: &mut EditorSession, text: &str) {
        s.apply_raw(
            "setCellInput",
            json!({"sheet": 0, "row": ROW, "col": COL, "text": text, "typed": true}),
        )
        .expect("type");
    }

    fn style(s: &mut EditorSession, patch: serde_json::Value) {
        s.apply_raw(
            "applyStyle",
            json!({"sheet": 0, "range": AT, "patch": patch}),
        )
        .expect("style");
    }

    fn sheet(s: &EditorSession) -> &ActiveWorksheet {
        &s.host().sheets[0]
    }

    fn column(s: &EditorSession) -> Option<ColumnInfo> {
        sheet(s)
            .columns
            .iter()
            .find(|c| c.min <= COL && COL <= c.max)
            .cloned()
    }

    fn undo(s: &mut EditorSession) {
        s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
            .expect("undo");
    }

    #[test]
    fn catches_date_entry_leaving_a_default_column_at_hashes() {
        // Catches: a date typed into a column nobody sized staying `########`, and the automatic width being
        // stored as a hand-set one (`customWidth`), which would stop later entries widening it.
        let mut s = open();
        assert!(column(&s).is_none(), "fixture column starts unsized");
        type_into(&mut s, "2024-01-15");
        let c = column(&s).expect("column widened");
        assert!(c.width.expect("width") > 9.0, "{c:?}");
        assert_ne!(c.custom_width, Some(true));
        assert_eq!(c.best_fit, Some(true));
    }

    #[test]
    fn catches_a_host_write_resizing_columns_like_typing() {
        // Catches: `applyEdit setCellInput` (a script writing a value, not a person typing) widening the column, which
        // Excel's `Range.Value` never does, and a malformed `typed` flag being read as false.
        let mut s = open();
        s.apply_raw(
            "setCellInput",
            json!({"sheet": 0, "row": ROW, "col": COL, "text": "2024-01-15"}),
        )
        .expect("host write");
        assert!(column(&s).is_none());
        let bad = s.apply_raw(
            "setCellInput",
            json!({"sheet": 0, "row": ROW, "col": COL, "text": "1", "typed": "yes"}),
        );
        assert!(bad.is_err());
    }

    #[test]
    fn catches_number_format_change_not_widening_the_column() {
        // Catches: Ctrl+Shift+4 on a number that no longer fits leaving `########`, and a General decimal
        // (which Excel shows rounded, never widening) widening the column on entry.
        let mut s = open();
        type_into(&mut s, "1234567.5");
        assert!(column(&s).is_none(), "General decimals do not widen");
        style(&mut s, json!({"numFmt": "#,##0.00"}));
        assert!(column(&s).expect("widened by the format").width.is_some());
    }

    #[test]
    fn catches_a_hand_sized_column_being_widened() {
        // Catches: autowidth overriding a width the user or file set (customWidth), which Excel leaves at `########`.
        let mut s = open();
        s.apply_raw(
            "setColumnWidth",
            json!({"sheet": 0, "cols": [COL], "width": 8.43}),
        )
        .expect("set width");
        type_into(&mut s, "2024-01-15");
        let c = column(&s).expect("column");
        assert_eq!((c.width, c.custom_width), (Some(8.43), Some(true)));
    }

    #[test]
    fn catches_indent_flattening_levels_and_turned_text_cut_off_by_its_row() {
        // Catches: Increase Indent giving every selected row the active cell's level (a model's outline is lost),
        // Decrease going below zero, centred text keeping its alignment, a second pick of the same angle not turning
        // the text level, and turned text left in a one-line row.
        let mut s = open();
        let at = |row: u32| SelectionTarget::cell(0, row, COL);
        for (row, patch) in [
            (ROW, json!({ "indent": 2, "horizontal": "left" })),
            (ROW + 1, json!({ "horizontal": "center" })),
        ] {
            let range = format!("AO{}", row + 1);
            let args = json!({"sheet": 0, "range": range, "patch": { "alignment": patch }});
            s.apply_raw("applyStyle", args).expect("style");
        }
        let look = |s: &EditorSession, row: u32| {
            let styles = &s.host().workbook.styles;
            let cells = &sheet(s).cells;
            let cell = cells.iter().find(|c| c.row == row && c.col == COL);
            let style = crate::styles::style_at(styles, cell.and_then(|c| c.style_id));
            let a = style.alignment.clone();
            a.map(|a| (a.horizontal, a.indent.unwrap_or(0.0), a.text_rotation))
        };
        let left = |n: f64| Some((Some("left".to_owned()), n, None));
        let both = SelectionTarget {
            range: format!("AO{}:AO{}", ROW + 1, ROW + 3),
            ..at(ROW)
        };
        s.dispatch_chrome("home.indent-increase", &both)
            .expect("in");
        assert_eq!(look(&s, ROW), left(3.0));
        assert_eq!(look(&s, ROW + 1), left(1.0));
        assert_eq!(look(&s, ROW + 2), left(1.0), "an empty cell takes it too");
        for _ in 0..2 {
            s.dispatch_chrome("home.indent-decrease", &both)
                .expect("out");
        }
        assert_eq!(look(&s, ROW), left(1.0));
        assert_eq!(look(&s, ROW + 1), left(0.0));

        type_into(&mut s, "Year ended December");
        s.dispatch_chrome("home.orientation=up", &at(ROW))
            .expect("up");
        assert_eq!(look(&s, ROW).and_then(|a| a.2), Some(90.0));
        let grown = sheet(&s).row_info.get(&ROW).and_then(|r| r.height);
        assert!(grown.is_some_and(|h| h > 60.0), "{grown:?}");
        s.dispatch_chrome("home.orientation=up", &at(ROW))
            .expect("level");
        assert_eq!(look(&s, ROW).and_then(|a| a.2), None);
        assert_eq!(sheet(&s).row_info.get(&ROW).and_then(|r| r.height), None);
        let odd = s.dispatch_chrome("home.orientation=sideways", &at(ROW));
        assert!(!matches!(
            odd,
            Ok(crate::editor::ChromeEffect::Applied { .. })
        ));
    }

    #[test]
    fn catches_wrap_text_leaving_the_row_at_one_line() {
        // Catches: Wrap Text on a long cell leaving the row at 20px so only the last line shows, and a hand-set
        // row height (customHeight) being grown anyway.
        let mut s = open();
        type_into(&mut s, "one\ntwo\nthree");
        style(&mut s, json!({"alignment": {"wrapText": true}}));
        let r = sheet(&s).row_info.get(&ROW).cloned().expect("row grown");
        assert_eq!(r.height, Some(45.0));
        assert_ne!(r.custom_height, Some(true));

        let mut s = open();
        s.apply_raw(
            "setRowHeight",
            json!({"sheet": 0, "rows": [ROW], "height": 15.0}),
        )
        .expect("row height");
        type_into(&mut s, "one\ntwo\nthree");
        style(&mut s, json!({"alignment": {"wrapText": true}}));
        let r = sheet(&s).row_info.get(&ROW).cloned().expect("row");
        assert_eq!((r.height, r.custom_height), (Some(15.0), Some(true)));
    }

    fn calibri(size_px: f64) -> crate::view::types::FontView {
        crate::view::types::FontView {
            family: "Calibri".into(),
            size_px,
            bold: false,
            italic: false,
            underline: None,
            strike: false,
            color: String::new(),
            vert_align: None,
        }
    }

    #[test]
    fn catches_a_six_line_wrapped_cell_fitted_for_nine_or_ten_lines() {
        // Catches: Wrap Text / AutoFit sizing a cell that paints on 6 lines as if it needed 9 or 10, because line breaks were
        // counted with a flat 0.52 em per character (spaces included) instead of Calibri's advances; checked at two sizes.
        for px in [14.667, 26.667] {
            let font = calibri(px);
            let word = "wordwordword";
            let one = super::text_width(word, &font);
            let text = [word; 6].join(" ");
            // Room for one word and its space but not for a second word: six words, six lines.
            let inner = one * 1.5;
            assert_eq!(super::wrapped_lines(&text, inner, &font), 6, "{px}px");
            // Room for two words a line: three lines. The flat estimate (spaces at 0.52 em) saw too little room here.
            let two = one * 2.0 + super::text_width(" ", &font) + 1.0;
            assert_eq!(super::wrapped_lines(&text, two, &font), 3, "{px}px");
        }
    }

    #[test]
    fn catches_six_wrapped_lines_not_getting_six_lines_of_height_at_two_font_sizes() {
        // Catches: a 6-line wrapped cell getting a row of 9 or 10 lines (or padding added once per line on top of the line
        // height): 6 lines of 11 pt Calibri are 6 x 15 pt = 90 pt, and of 20 pt 6 x 26.25 pt = 157.5 pt.
        for (size, want) in [(11.0, 90.0), (20.0, 157.5)] {
            let mut s = open();
            type_into(&mut s, "one\ntwo\nthree\nfour\nfive\nsix");
            style(&mut s, json!({"font": {"size": size}}));
            style(&mut s, json!({"alignment": {"wrapText": true}}));
            assert_eq!(row_height(&s, ROW), (Some(want), None), "{size} pt");
            // AutoFit (header double-click, Home > Format) agrees with Wrap Text's own fit.
            hand_set(&mut s, &[ROW], 15.0);
            autofit(&mut s, &[ROW]);
            assert_eq!(row_height(&s, ROW), (Some(want), None), "{size} pt autofit");
        }
    }

    #[test]
    fn catches_a_committed_line_break_not_wrapping_or_not_undoing_as_one_step() {
        // Catches: Alt+Enter text committing without Wrap Text, the row staying one line, and the wrap or row
        // height being a second undo step.
        let mut s = open();
        let target = SelectionTarget::cell(0, ROW, COL);
        s.begin_edit(&target, Some("a\nb\nc".into()))
            .expect("begin");
        assert!(s.commit_edit().expect("commit"));
        let wrap = |s: &EditorSession| {
            let id = sheet(s)
                .cells
                .iter()
                .find(|c| c.row == ROW && c.col == COL)
                .and_then(|c| c.style_id);
            crate::styles::style_at(&s.host().workbook.styles, id)
                .alignment
                .as_ref()
                .and_then(|a| a.wrap_text)
        };
        assert_eq!(wrap(&s), Some(true));
        assert_eq!(
            sheet(&s).row_info.get(&ROW).and_then(|r| r.height),
            Some(45.0)
        );
        undo(&mut s);
        assert!(sheet(&s)
            .cells
            .iter()
            .all(|c| !(c.row == ROW && c.col == COL)));
        assert!(!sheet(&s).row_info.contains_key(&ROW));
        assert!(column(&s).is_none());
    }

    #[test]
    fn catches_the_automatic_width_not_undoing_or_redoing_with_the_value() {
        // Catches: Ctrl+Z restoring the value but leaving the widened column (a second undo step), and Redo
        // bringing back the value without the width.
        let mut s = open();
        type_into(&mut s, "2024-01-15");
        let widened = column(&s).expect("widened");
        undo(&mut s);
        assert!(column(&s).is_none(), "one undo takes the width back");
        s.dispatch_chrome("edit.redo", &SelectionTarget::cell(0, 0, 0))
            .expect("redo");
        assert_eq!(column(&s), Some(widened));
    }

    #[test]
    fn catches_automatic_sizes_saved_as_hand_set_sizes() {
        // Catches: `<col width>` and `<row ht>` written with customWidth / customHeight for an automatic size (Excel
        // would then never re-fit them), or not written at all.
        let original = bytes();
        let mut s = EditorSession::open(&original).expect("open");
        type_into(&mut s, "2024-01-15");
        style(&mut s, json!({"alignment": {"wrapText": true}}));
        type_into(&mut s, "x\ny");
        let saved = s.save(&original).expect("save");
        let reopened = EditorSession::open(&saved).expect("reopen");
        let c = column(&reopened).expect("col saved");
        assert!(c.width.is_some());
        assert_ne!(c.custom_width, Some(true));
        let r = sheet(&reopened).row_info.get(&ROW).expect("row saved");
        assert_eq!(r.height, Some(30.0));
        assert_ne!(r.custom_height, Some(true));
    }

    fn style_cell(s: &mut EditorSession, range: &str, patch: serde_json::Value) {
        s.apply_raw(
            "applyStyle",
            json!({"sheet": 0, "range": range, "patch": patch}),
        )
        .expect("style");
    }

    fn hand_set(s: &mut EditorSession, rows: &[u32], height: f64) {
        s.apply_raw(
            "setRowHeight",
            json!({"sheet": 0, "rows": rows, "height": height}),
        )
        .expect("hand-set height");
    }

    fn autofit(s: &mut EditorSession, rows: &[u32]) {
        s.apply_raw("autoFitRowHeight", json!({"sheet": 0, "rows": rows}))
            .expect("autofit");
    }

    fn row_height(s: &EditorSession, row: u32) -> (Option<f64>, Option<bool>) {
        sheet(s)
            .row_info
            .get(&row)
            .map_or((None, None), |r| (r.height, r.custom_height))
    }

    #[test]
    fn catches_autofit_ignoring_the_font_or_leaving_the_row_hand_set() {
        // Catches: AutoFit Row Height sizing a 20 pt row to the 15 pt default (it fits one line of the default font),
        // and keeping `customHeight` so Excel would never re-fit the row after the next edit.
        let mut s = open();
        type_into(&mut s, "big");
        style(&mut s, json!({"font": {"size": 20}}));
        hand_set(&mut s, &[ROW], 15.0);
        assert_eq!(row_height(&s, ROW), (Some(15.0), Some(true)));
        autofit(&mut s, &[ROW]);
        assert_eq!(row_height(&s, ROW), (Some(26.25), None));
    }

    #[test]
    fn catches_a_row_fitted_before_the_font_loaded_keeping_its_height_or_the_refit_being_an_edit() {
        // Catches: #1316, a row AutoFit in the moment before a web font loads staying at the lines the fallback font
        // took; the new height being saved, marking the file changed or adding an undo step; and it outliving a
        // height set by hand or landing on another row once rows are inserted.
        use crate::edit::wrap_metrics::{set_measured_advances, MeasuredSize};
        let shown = |s: &EditorSession, row: u32| {
            crate::view::metrics::create_grid_metrics(sheet(s), Default::default()).row_height(row)
        };
        let font = |px: f64| {
            set_measured_advances(&[MeasuredSize {
                px: 16.0,
                regular: vec![px; 95],
                bold: vec![px; 95],
            }])
            .expect("a table");
        };
        font(6.0);
        let mut s = open();
        type_into(&mut s, "alpha beta gamma delta epsilon zeta eta theta");
        style(&mut s, json!({"alignment": {"wrapText": true}}));
        autofit(&mut s, &[ROW]);
        let (stored, before) = (row_height(&s, ROW), shown(&s, ROW));
        assert!(!super::refit_shown(s.host_mut()), "the same font again");
        let saved = s.save(&bytes()).expect("save");

        font(12.0);
        let steps = s.history_labels().expect("labels").0.len();
        assert!(super::refit_shown(s.host_mut()));
        let after = shown(&s, ROW);
        assert!(after > before, "{after} {before}");
        assert_eq!(row_height(&s, ROW), stored);
        assert_eq!(s.history_labels().expect("labels").0.len(), steps);
        assert_eq!(s.save(&bytes()).expect("save"), saved);

        // Rows above push it down; undo brings both back.
        s.apply_raw("insertRows", json!({"sheet": 0, "at": 0, "count": 2}))
            .expect("insert");
        assert_eq!(shown(&s, ROW + 2), after);
        assert_ne!(shown(&s, ROW), after);
        undo(&mut s);
        assert_eq!(shown(&s, ROW), after);
        assert_ne!(shown(&s, ROW + 2), after);
        hand_set(&mut s, &[ROW], 20.0);
        assert_eq!(shown(&s, ROW), 27);
        undo(&mut s);
        assert_eq!(shown(&s, ROW), after);
        // The next AutoFit stores what was shown.
        autofit(&mut s, &[ROW]);
        assert_eq!(shown(&s, ROW), after);
        assert_ne!(row_height(&s, ROW), stored);
        assert!(!super::refit_shown(s.host_mut()));
    }

    #[test]
    fn catches_autofit_wrapping_to_the_default_column_instead_of_the_cells_own() {
        // Catches: wrapped text fitted at a fixed width (rows that never change with the column), and a row that has
        // become one line again keeping a stale `ht`.
        let mut s = open();
        type_into(&mut s, "alpha beta gamma delta epsilon zeta eta theta");
        style(&mut s, json!({"alignment": {"wrapText": true}}));
        s.apply_raw(
            "setColumnWidth",
            json!({"sheet": 0, "cols": [COL], "width": 10.0}),
        )
        .expect("narrow");
        hand_set(&mut s, &[ROW], 15.0);
        autofit(&mut s, &[ROW]);
        let (height, custom) = row_height(&s, ROW);
        assert!(height.expect("grown") >= 45.0, "{height:?}");
        assert_eq!(custom, None);

        s.apply_raw(
            "setColumnWidth",
            json!({"sheet": 0, "cols": [COL], "width": 255.0}),
        )
        .expect("wide");
        hand_set(&mut s, &[ROW], 60.0);
        autofit(&mut s, &[ROW]);
        assert_eq!(row_height(&s, ROW), (None, None));
    }

    #[test]
    fn catches_autofit_taking_the_first_cell_instead_of_the_tallest() {
        // Catches: a row fitted to one of its cells: a 36 pt cell next to a three-line wrapped one is 47.25 pt, and
        // a 28 pt cell next to the same three lines is 45 pt (the wrapped cell wins). Merged cells are left out.
        let mut s = open();
        type_into(&mut s, "one\ntwo\nthree");
        style(&mut s, json!({"alignment": {"wrapText": true}}));
        s.apply_raw(
            "setCellInput",
            json!({"sheet": 0, "row": ROW, "col": COL + 1, "text": "tall"}),
        )
        .expect("neighbour");
        style_cell(&mut s, "AP3001", json!({"font": {"size": 36}}));
        hand_set(&mut s, &[ROW], 15.0);
        autofit(&mut s, &[ROW]);
        assert_eq!(row_height(&s, ROW), (Some(47.25), None));

        style_cell(&mut s, "AP3001", json!({"font": {"size": 28}}));
        hand_set(&mut s, &[ROW], 15.0);
        autofit(&mut s, &[ROW]);
        assert_eq!(row_height(&s, ROW), (Some(45.0), None));

        s.apply_raw("mergeCells", json!({"sheet": 0, "range": "AO3001:AO3002"}))
            .expect("merge");
        hand_set(&mut s, &[ROW], 15.0);
        autofit(&mut s, &[ROW]);
        assert_eq!(row_height(&s, ROW), (Some(36.75), None));
    }

    #[test]
    fn catches_a_font_change_not_growing_an_automatic_row_or_growing_a_hand_set_one() {
        // Catches: a font size increase leaving the row too short for the text, and the same increase overriding a
        // row the user sized by hand.
        let mut s = open();
        type_into(&mut s, "x");
        style(&mut s, json!({"font": {"size": 20}}));
        assert_eq!(row_height(&s, ROW), (Some(26.25), None));

        let mut s = open();
        type_into(&mut s, "x");
        hand_set(&mut s, &[ROW], 15.0);
        style(&mut s, json!({"font": {"size": 20}}));
        assert_eq!(row_height(&s, ROW), (Some(15.0), Some(true)));
    }

    #[test]
    fn catches_autofit_of_several_rows_taking_more_than_one_undo_step() {
        // Catches: a multi-row AutoFit run row by row (one Ctrl+Z per row), and Ctrl+Z not putting the hand-set heights back.
        let mut s = open();
        hand_set(&mut s, &[ROW, ROW + 1, ROW + 2], 40.0);
        // The Format menu's command with three whole rows selected.
        let target = SelectionTarget {
            range: format!("{}:{}", ROW + 1, ROW + 3),
            ..SelectionTarget::cell(0, ROW, COL)
        };
        s.dispatch_chrome("format.autofit-rows", &target)
            .expect("autofit");
        for r in ROW..ROW + 3 {
            assert_eq!(row_height(&s, r), (None, None), "row {r}");
        }
        undo(&mut s);
        for r in ROW..ROW + 3 {
            assert_eq!(row_height(&s, r), (Some(40.0), Some(true)), "row {r}");
        }
    }

    #[test]
    fn catches_autofit_writing_heights_for_rows_it_did_not_change() {
        // Catches: `ht` written for untouched rows on save, `customHeight` kept on an auto-fitted row (Excel writes an
        // auto row's `ht` alone), and a row fitted back to the default keeping its `ht`.
        let original = bytes();
        let ht = |saved: &[u8]| {
            let mut package = nitro_xml_opc::opc::Package::open(saved).expect("package");
            package
                .text("xl/worksheets/sheet1.xml")
                .expect("text")
                .expect("sheet part")
                .to_owned()
        };
        let before = ht(&original).matches(" ht=\"").count();
        let mut s = EditorSession::open(&original).expect("open");
        type_into(&mut s, "x\ny");
        style(&mut s, json!({"alignment": {"wrapText": true}}));
        hand_set(&mut s, &[ROW + 1], 40.0);
        autofit(&mut s, &[ROW + 1]);
        let saved = s.save(&original).expect("save");
        let xml = ht(&saved);
        assert_eq!(
            xml.matches(" ht=\"").count(),
            before + 1,
            "only the typed row gains an ht"
        );
        let at = xml.find("<row r=\"3001\"").expect("typed row written");
        let tag = &xml[at..at + xml[at..].find('>').expect("tag end")];
        assert!(tag.contains(" ht=\"30\""), "{tag}");
        assert!(!tag.contains("customHeight"), "{tag}");
        if let Some(at) = xml.find("<row r=\"3002\"") {
            let tag = &xml[at..at + xml[at..].find('>').expect("tag end")];
            assert!(
                !tag.contains(" ht=") && !tag.contains("customHeight"),
                "{tag}"
            );
        }
    }

    #[test]
    fn catches_a_malformed_autofit_being_accepted_silently() {
        // Catches: AutoFit with no rows, a negative or non-integer row, or a malformed span being read as "nothing to
        // do" and leaving the user with no message.
        let mut s = open();
        for args in [
            json!({"sheet": 0}),
            json!({"sheet": 0, "rows": []}),
            json!({"sheet": 0, "rows": [-1]}),
            json!({"sheet": 0, "rows": ["a"]}),
            json!({"sheet": 0, "spans": [[1]]}),
            json!({"rows": [1]}),
        ] {
            assert!(
                s.apply_raw("autoFitRowHeight", args.clone()).is_err(),
                "{args}"
            );
        }
    }

    #[test]
    fn catches_clock_text_wrong_at_a_leap_day_or_noon() {
        // Catches: Ctrl+; / Ctrl+Shift+: text off by a day after Feb 29, or showing 0:xx / 12 PM wrongly.
        assert_eq!(crate::clock::date_text(0), "1/1/1970");
        assert_eq!(crate::clock::date_text(951_782_400), "2/29/2000");
        assert_eq!(crate::clock::time_text(0), "12:00 AM");
        assert_eq!(crate::clock::time_text(12 * 3600 + 7 * 60), "12:07 PM");
        assert_eq!(crate::clock::time_text(13 * 3600 + 5 * 60), "1:05 PM");
    }
}
