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

use std::collections::BTreeMap;

use nitro_xml_opc::edit::EditError;
use serde_json::Value;

use super::cells::{arg_u32, parse_style_args};
use super::host::XlsxHost;
use super::structure::edit_columns;
use crate::model::{ActiveWorksheet, CellAddress, CellRange, RowInfo};
use crate::sheet_access::CellIndex;
use crate::styles::style_at;
use crate::view::cell_paint::css_font;
use crate::view::cell_view::{cell_view, effective_style_id, CellViewOptions};
use crate::view::fake_measure::estimate_width;
use crate::view::sheets_ref::AllSheetsRef;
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

/// Lines `text` takes when wrapped to `inner` pixels: each explicit line break starts a line, and words move
/// to the next line when they no longer fit; a word wider than a line is cut.
fn wrapped_lines(text: &str, inner: f64, font: &str) -> u32 {
    let space = estimate_width(" ", font);
    let mut lines = 0u32;
    for segment in text.split('\n') {
        lines += 1;
        let mut used = 0.0f64;
        let mut first = true;
        for word in segment.split(' ') {
            let w = estimate_width(word, font);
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

struct Computed {
    /// Pixel width each column needs for its numbers.
    widths: BTreeMap<u32, f64>,
    /// Points each row needs for its cells.
    heights: BTreeMap<u32, f64>,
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
            // A formula's value is calculated after the edit; its width is not known here.
            if cell.formula.is_some() {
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
            if num_fmt == "General" && view.text.contains(['.', 'E']) {
                continue;
            }
            let font = css_font(&view.font, 100.0);
            let need = estimate_width(&view.text, &font).ceil() + AUTOFIT_PAD_PX;
            let entry = widths.entry(col).or_insert(0.0);
            *entry = entry.max(need);
        }
    }
    let mut heights: BTreeMap<u32, f64> = BTreeMap::new();
    if plan.rows != RowFit::Off {
        let mut rows: Vec<u32> = cells.iter().map(|c| c.0).collect();
        rows.sort_unstable();
        rows.dedup();
        for row in rows {
            let mut need = sheet.default_row_height;
            if let Some(cols) = index.row_cols(row) {
                for col in cols.collect::<Vec<_>>() {
                    if merged(sheet, row, col) {
                        continue;
                    }
                    let view = view_of(row, col);
                    if view.text.is_empty() || view.rotation != 0.0 || view.vertical_text {
                        continue;
                    }
                    let line = line_height_pt(view.font.size_px);
                    let lines = if view.wrap && !view.is_number {
                        let inner =
                            f64::from(column_px(sheet, col)) - 2.0 * PADDING_PX - view.indent_px;
                        if inner <= 0.0 {
                            1
                        } else {
                            wrapped_lines(&view.text, inner, &css_font(&view.font, 100.0))
                        }
                    } else {
                        1
                    };
                    need = need.max(f64::from(lines) * line);
                }
            }
            heights.insert(row, need);
        }
    }
    Ok(Computed { widths, heights })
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
        let current = existing.height.unwrap_or(default);
        let diff = need - current;
        let moves = match plan.rows {
            RowFit::Off => false,
            RowFit::Grow => diff > HEIGHT_TOLERANCE_PT,
            RowFit::Fit => diff.abs() > HEIGHT_TOLERANCE_PT,
        };
        if !moves {
            continue;
        }
        let mut info = existing;
        info.height = if (need - default).abs() <= HEIGHT_TOLERANCE_PT {
            None
        } else {
            Some(need)
        };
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
