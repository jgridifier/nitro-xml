// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/edit/format-lines.ts and the whole-row and
// whole-column branch of patchRangeWith in src/core/xlsx/edit/format.ts; changes listed in PROVENANCE.md.
//! Formatting whole rows and whole columns the way Excel stores it: the row or column style is
//! set (`<row s customFormat>`, `<col style>`) instead of every cell, and the cells already stored
//! in those lines take the change too, merged into each cell's own style.
//!
//! A cell with no record of its own takes its row's style, else its column's. So formatting a
//! column across a row that has a style (or a row across styled columns) must create the cells
//! where the two meet, or that cell would show only one of the two formats.

use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::small_sort::SmallSort;

use crate::address::{MAX_COL, MAX_ROW};
use crate::model::{ActiveWorksheet, CellRange, DumpCell, DumpCellValue, RowInfo};

use super::cells::base_style_id;
use super::structure::edit_columns;

/// Which sides of the selection a cell touches. Row and column styles have only the sides their
/// line shares with the selection's edge; interior sides decide `All` and `None` borders only.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub(super) struct Sides {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

/// The cells at the outer edge of a whole-line selection that must exist to carry a border: a
/// whole column's top edge lives on row 1, its bottom edge on the last row, a whole row's left
/// edge on column A and its right edge on the last column.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) struct Boundary {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

/// New style id for a style id (`None` is the default style) on a cell or line with these sides.
/// `0` means the default style.
pub(super) type Patcher<'a> = dyn FnMut(Option<u32>, Sides) -> u32 + 'a;

/// Most blank cells one whole-line format creates where rows and columns with styles meet.
const MAX_CREATED_CELLS: usize = 100_000;

pub(super) fn is_whole_columns(r: &CellRange) -> bool {
    r.start.row == 0 && r.end.row >= MAX_ROW
}

pub(super) fn is_whole_rows(r: &CellRange) -> bool {
    r.start.col == 0 && r.end.col >= MAX_COL
}

pub(super) fn is_whole_line(r: &CellRange) -> bool {
    is_whole_columns(r) || is_whole_rows(r)
}

/// Whether a range, however its corners are ordered, covers whole rows or whole columns.
pub fn is_whole_line_range(range: &CellRange) -> bool {
    let top = range.start.row.min(range.end.row);
    let bottom = range.start.row.max(range.end.row);
    let left = range.start.col.min(range.end.col);
    let right = range.start.col.max(range.end.col);
    (top == 0 && bottom >= MAX_ROW) || (left == 0 && right >= MAX_COL)
}

fn some(id: u32) -> Option<u32> {
    (id != 0).then_some(id)
}

/// The sheet's columns as runs covering every column, with their style (0 when unstyled).
fn column_runs(sheet: &ActiveWorksheet) -> Vec<(u32, u32, u32)> {
    let mut sorted: Vec<_> = sheet.columns.iter().collect();
    sorted.small_sort_by_key(|c| c.min);
    let mut runs = Vec::new();
    let mut next = 0u32;
    for c in sorted {
        if c.min > next {
            runs.push((next, c.min - 1, 0));
        }
        runs.push((c.min, c.max, c.style_id.unwrap_or(0)));
        next = c.max + 1;
    }
    if next <= MAX_COL {
        runs.push((next, MAX_COL, 0));
    }
    runs
}

/// The style an unformatted row starts from. When one column entry covers most of the sheet (as
/// after formatting every column) Excel bases a new row style on it and only writes cells where
/// other columns differ; otherwise rows start from the default style.
fn row_base_style(sheet: &ActiveWorksheet, row: u32) -> u32 {
    if let Some(own) = sheet.row_info.get(&row).and_then(|i| i.style_id) {
        return own;
    }
    sheet
        .columns
        .iter()
        .find(|c| c.max - c.min + 1 > MAX_COL.div_ceil(2))
        .and_then(|c| c.style_id)
        .unwrap_or(0)
}

struct Builder<'a> {
    sheet: &'a mut ActiveWorksheet,
    touched: Vec<(u32, u32)>,
    created: usize,
}

impl Builder<'_> {
    /// A blank cell at a position with no record of its own, holding `style` (the style it
    /// shows now, before the patch).
    fn add_cell(&mut self, row: u32, col: u32, style: Option<u32>) -> Result<(), EditError> {
        self.sheet.ensure_cell_pos();
        if self.sheet.find_cell_pos(row, col).is_some() {
            return Ok(());
        }
        self.created += 1;
        if self.created > MAX_CREATED_CELLS {
            return Err(EditError::refused(
                "format_range_too_large",
                format!(
                    "Formatting these rows and columns would need more than {MAX_CREATED_CELLS} cells of their own where styled rows and columns cross. Format fewer rows or columns."
                ),
            ));
        }
        self.sheet.push_cell(DumpCell {
            row,
            col,
            value: DumpCellValue::Null,
            type_tag: None,
            formula: None,
            style_id: style.filter(|s| *s != 0),
            ext: None,
        });
        self.touched.push((row, col));
        Ok(())
    }

    /// Stored cells in the range take the patch, merged into each cell's own style.
    fn patch_stored(&mut self, r: &CellRange, patcher: &mut Patcher) {
        for cell in self.sheet.cells.iter_mut().filter(|c| {
            c.row >= r.start.row && c.row <= r.end.row && c.col >= r.start.col && c.col <= r.end.col
        }) {
            let sides = Sides {
                top: cell.row == r.start.row,
                bottom: cell.row == r.end.row,
                left: cell.col == r.start.col,
                right: cell.col == r.end.col,
            };
            cell.style_id = some(patcher(cell.style_id, sides));
            self.touched.push((cell.row, cell.col));
        }
    }
}

/// Applies `patcher` to the row or column styles of `range` (a whole-row or whole-column
/// selection, normalized) and to the cells stored in it. Returns the cell positions it wrote.
/// Nothing is pruned: a blank cell with no style of its own may be what keeps a row's style
/// from showing through.
pub(super) fn patch_lines(
    sheet: &mut ActiveWorksheet,
    r: &CellRange,
    boundary: Boundary,
    patcher: &mut Patcher,
) -> Result<Vec<(u32, u32)>, EditError> {
    let whole_cols = is_whole_columns(r);
    let whole_rows = is_whole_rows(r);
    let whole_sheet = whole_cols && whole_rows;
    let mut b = Builder {
        sheet,
        touched: Vec::new(),
        created: 0,
    };
    let col_sides = |c: u32| Sides {
        top: false,
        bottom: false,
        left: c == r.start.col,
        right: c == r.end.col,
    };
    let row_sides = |row: u32| Sides {
        top: row == r.start.row,
        bottom: row == r.end.row,
        left: false,
        right: false,
    };

    if !whole_sheet && whole_cols {
        // Rows with a style cover the column: where the patch changes what they show, the cell
        // where they cross the column must hold the row's current style, to be patched below.
        let styled_rows: Vec<(u32, u32)> = b
            .sheet
            .row_info
            .iter()
            .filter_map(|(row, info)| info.style_id.map(|s| (*row, s)))
            .collect();
        for (row, style) in styled_rows {
            for col in r.start.col..=r.end.col {
                if patcher(Some(style), col_sides(col)) != style {
                    b.add_cell(row, col, Some(style))?;
                }
            }
        }
        for col in r.start.col..=r.end.col {
            for (edge, row) in [(boundary.top, 0), (boundary.bottom, MAX_ROW)] {
                if edge {
                    let base = base_style_id(b.sheet, row, col);
                    b.add_cell(row, col, base)?;
                }
            }
        }
        let cols: Vec<u32> = (r.start.col..=r.end.col).collect();
        edit_columns(b.sheet, &cols, |info| {
            info.style_id = some(patcher(info.style_id, col_sides(info.min)));
        });
    } else if !whole_sheet && whole_rows {
        let runs = column_runs(b.sheet);
        for row in r.start.row..=r.end.row {
            if b.sheet
                .row_info
                .get(&row)
                .and_then(|i| i.style_id)
                .is_some()
            {
                continue;
            }
            let base = row_base_style(b.sheet, row);
            let target = patcher(some(base), row_sides(row));
            for &(min, max, style) in &runs {
                if patcher(some(style), row_sides(row)) == target {
                    continue;
                }
                for col in min..=max {
                    b.add_cell(row, col, some(style))?;
                }
            }
            for (edge, col) in [(boundary.left, 0), (boundary.right, MAX_COL)] {
                if edge {
                    let base = base_style_id(b.sheet, row, col);
                    b.add_cell(row, col, base)?;
                }
            }
        }
        for row in r.start.row..=r.end.row {
            let own = b.sheet.row_info.get(&row).and_then(|i| i.style_id);
            let from = own.or_else(|| some(row_base_style(b.sheet, row)));
            let next = some(patcher(from, row_sides(row)));
            let mut info: RowInfo = b.sheet.row_info.get(&row).cloned().unwrap_or_default();
            info.style_id = next;
            if info == RowInfo::default() {
                b.sheet.row_info.remove(&row);
            } else {
                b.sheet.row_info.insert(row, info);
            }
        }
    } else {
        // The whole sheet: every column, and the rows that have a style of their own (they
        // override the columns), are patched. No row or cell has to be created.
        let cols: Vec<u32> = (0..=MAX_COL).collect();
        edit_columns(b.sheet, &cols, |info| {
            info.style_id = some(patcher(info.style_id, col_sides(info.min)));
        });
        let styled: Vec<u32> = b
            .sheet
            .row_info
            .iter()
            .filter(|(_, i)| i.style_id.is_some())
            .map(|(row, _)| *row)
            .collect();
        for row in styled {
            if let Some(info) = b.sheet.row_info.get_mut(&row) {
                info.style_id = some(patcher(info.style_id, row_sides(row)));
            }
        }
    }
    b.patch_stored(r, patcher);
    Ok(b.touched)
}
