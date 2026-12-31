// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/cells.ts (getCell, usedRange, mergeAt);
// changes listed in PROVENANCE.md.

use crate::fast_hash::FastMap;

use crate::model::{ActiveWorksheet, CellRange, DumpCell, DumpCellValue};

/// The cells of one row: column to index into `cells`, by ascending column.
#[derive(Debug, Clone)]
enum RowSlots {
    /// `len` neighbouring columns from `col` on, whose cells follow each other in `cells` from `at` on. That is what a
    /// sheet read from a file has, and it takes the same few bytes however long the row is.
    Run {
        col: u32,
        at: u32,
        len: u32,
    },
    List(Vec<(u32, u32)>),
}

impl Default for RowSlots {
    fn default() -> Self {
        Self::List(Vec::new())
    }
}

impl RowSlots {
    fn len(&self) -> usize {
        match self {
            Self::Run { len, .. } => *len as usize,
            Self::List(slots) => slots.len(),
        }
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `(col, index)` of the `n`th cell; `n` is below [`Self::len`].
    fn nth(&self, n: usize) -> (u32, u32) {
        match self {
            Self::Run { col, at, .. } => (col + n as u32, at + n as u32),
            Self::List(slots) => slots[n],
        }
    }

    fn find(&self, col: u32) -> Option<u32> {
        match self {
            Self::Run {
                col: first,
                at,
                len,
            } => {
                let n = col.checked_sub(*first)?;
                (n < *len).then(|| at + n)
            }
            Self::List(slots) => {
                let n = slots.binary_search_by_key(&col, |&(c, _)| c).ok()?;
                Some(slots[n].1)
            }
        }
    }

    fn list(&mut self) -> &mut Vec<(u32, u32)> {
        if let Self::Run { .. } = self {
            *self = Self::List((0..self.len()).map(|n| self.nth(n)).collect());
        }
        match self {
            Self::List(slots) => slots,
            Self::Run { .. } => unreachable!("made a list above"),
        }
    }

    /// Insert or overwrite `col`. Sheet XML order makes the append case the norm.
    fn set(&mut self, col: u32, idx: usize) {
        let idx = u32::try_from(idx).expect("cell index fits u32");
        match self {
            Self::Run {
                col: first,
                at,
                len,
            } => {
                if col == *first + *len && idx == *at + *len {
                    *len += 1;
                    return;
                }
            }
            Self::List(slots) if slots.is_empty() => {
                *self = Self::Run {
                    col,
                    at: idx,
                    len: 1,
                };
                return;
            }
            Self::List(_) => {}
        }
        let slots = self.list();
        match slots.last() {
            Some(&(last, _)) if last >= col => {
                match slots.binary_search_by_key(&col, |&(c, _)| c) {
                    Ok(n) => slots[n].1 = idx,
                    Err(n) => slots.insert(n, (col, idx)),
                }
            }
            _ => slots.push((col, idx)),
        }
    }

    fn remove(&mut self, col: u32) {
        if self.find(col).is_none() {
            return;
        }
        let slots = self.list();
        if let Ok(n) = slots.binary_search_by_key(&col, |&(c, _)| c) {
            slots.remove(n);
        }
    }

    /// The cell at `i` left `cells`: every index above it is one lower.
    fn close_gap(&mut self, i: u32) {
        match self {
            Self::Run { at, len, .. } if *at > i || *at + *len <= i + 1 => {
                if *at > i {
                    *at -= 1;
                }
            }
            _ => {
                for (_, idx) in self.list() {
                    if *idx > i {
                        *idx -= 1;
                    }
                }
            }
        }
    }
}

/// Row-major cell index built from [`ActiveWorksheet::cells`].
///
/// `PartialEq` is always true: this is a cache, not part of sheet identity.
#[derive(Debug, Default, Clone)]
pub struct CellIndex {
    /// Row -> where its cells are in `cells`.
    rows: FastMap<u32, RowSlots>,
    /// `cells.len()` when this index was last fully synced.
    len: usize,
    /// Cached bounding box; maintained on insert / full rebuild.
    used: Option<CellRange>,
}

impl PartialEq for CellIndex {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for CellIndex {}

impl CellIndex {
    pub fn build(sheet: &ActiveWorksheet) -> Self {
        let mut rows: FastMap<u32, RowSlots> = FastMap::default();
        let mut min_row = u32::MAX;
        let mut max_row = 0u32;
        let mut min_col = u32::MAX;
        let mut max_col = 0u32;
        for (idx, cell) in sheet.cells.iter().enumerate() {
            rows.entry(cell.row).or_default().set(cell.col, idx);
            min_row = min_row.min(cell.row);
            max_row = max_row.max(cell.row);
            min_col = min_col.min(cell.col);
            max_col = max_col.max(cell.col);
        }
        let used = if sheet.cells.is_empty() {
            None
        } else {
            Some(CellRange {
                start: crate::model::CellAddress {
                    row: min_row,
                    col: min_col,
                },
                end: crate::model::CellAddress {
                    row: max_row,
                    col: max_col,
                },
            })
        };
        Self {
            rows,
            len: sheet.cells.len(),
            used,
        }
    }

    #[inline]
    pub fn index_of(&self, row: u32, col: u32) -> Option<usize> {
        Some(self.rows.get(&row)?.find(col)? as usize)
    }

    pub fn get<'a>(&self, sheet: &'a ActiveWorksheet, row: u32, col: u32) -> Option<&'a DumpCell> {
        let idx = self.index_of(row, col)?;
        sheet.cells.get(idx)
    }

    /// Stored columns of `row`, ascending.
    pub fn row_cols(&self, row: u32) -> Option<impl Iterator<Item = u32> + '_> {
        self.rows
            .get(&row)
            .map(|slots| (0..slots.len()).map(|n| slots.nth(n).0))
    }

    pub fn synced_len(&self) -> usize {
        self.len
    }

    /// Bounding box of indexed cells, or `None` when empty.
    pub fn used_range(&self) -> Option<CellRange> {
        self.used.clone()
    }

    pub fn insert(&mut self, row: u32, col: u32, idx: usize) {
        self.rows.entry(row).or_default().set(col, idx);
        match &mut self.used {
            None => {
                self.used = Some(CellRange {
                    start: crate::model::CellAddress { row, col },
                    end: crate::model::CellAddress { row, col },
                });
            }
            Some(u) => {
                u.start.row = u.start.row.min(row);
                u.start.col = u.start.col.min(col);
                u.end.row = u.end.row.max(row);
                u.end.col = u.end.col.max(col);
            }
        }
    }

    pub fn clear_at(&mut self, row: u32, col: u32) {
        let mut empty = false;
        if let Some(slots) = self.rows.get_mut(&row) {
            slots.remove(col);
            empty = slots.is_empty();
        }
        if empty {
            self.rows.remove(&row);
        }
        // Shrink only when the removed cell sat on the cached edge.
        if let Some(u) = &self.used {
            if row == u.start.row || row == u.end.row || col == u.start.col || col == u.end.col {
                self.recompute_used();
            }
        }
    }

    fn recompute_used(&mut self) {
        if self.rows.is_empty() {
            self.used = None;
            return;
        }
        let mut min_row = u32::MAX;
        let mut max_row = 0u32;
        let mut min_col = u32::MAX;
        let mut max_col = 0u32;
        for (&row, slots) in &self.rows {
            min_row = min_row.min(row);
            max_row = max_row.max(row);
            if let Some(last) = slots.len().checked_sub(1) {
                min_col = min_col.min(slots.nth(0).0);
                max_col = max_col.max(slots.nth(last).0);
            }
        }
        self.used = Some(CellRange {
            start: crate::model::CellAddress {
                row: min_row,
                col: min_col,
            },
            end: crate::model::CellAddress {
                row: max_row,
                col: max_col,
            },
        });
    }

    /// After `cells.remove(i)`: drop the removed key and shift indices above `i`.
    pub fn remove_shifting(&mut self, removed_row: u32, removed_col: u32, i: usize) {
        self.clear_at(removed_row, removed_col);
        for slots in self.rows.values_mut() {
            slots.close_gap(i as u32);
        }
        self.len = self.len.saturating_sub(1);
    }
}

impl ActiveWorksheet {
    pub fn find_cell_pos(&self, row: u32, col: u32) -> Option<usize> {
        if self.cell_pos.synced_len() == self.cells.len() {
            return self.cell_pos.index_of(row, col);
        }
        // Stale cache (bulk replace forgot rebuild) — linear fallback.
        self.cells.iter().position(|c| c.row == row && c.col == col)
    }

    pub fn ensure_cell_pos(&mut self) {
        if self.cell_pos.synced_len() != self.cells.len() {
            self.rebuild_cell_pos();
        }
    }

    pub fn rebuild_cell_pos(&mut self) {
        self.cell_pos = CellIndex::build(self);
    }

    pub fn push_cell(&mut self, cell: DumpCell) {
        let row = cell.row;
        let col = cell.col;
        self.cells.push(cell);
        let idx = self.cells.len() - 1;
        self.cell_pos.insert(row, col, idx);
        self.cell_pos.len += 1;
    }

    pub fn remove_cell_pos(&mut self, i: usize) {
        let removed = self.cells.remove(i);
        self.cell_pos.remove_shifting(removed.row, removed.col, i);
    }

    pub fn upsert_dump_cell(&mut self, cell: DumpCell) {
        self.ensure_cell_pos();
        if let Some(i) = self.cell_pos.index_of(cell.row, cell.col) {
            self.cells[i] = cell;
        } else {
            self.push_cell(cell);
        }
    }

    pub fn remove_cell_at_coord(&mut self, row: u32, col: u32) {
        self.ensure_cell_pos();
        if let Some(i) = self.cell_pos.index_of(row, col) {
            self.remove_cell_pos(i);
        }
    }

    pub fn replace_cells(&mut self, cells: Vec<DumpCell>) {
        self.cells = cells;
        self.rebuild_cell_pos();
    }
}

pub fn get_cell<'a>(
    sheet: &'a ActiveWorksheet,
    index: &'a CellIndex,
    row: u32,
    col: u32,
) -> Option<&'a DumpCell> {
    index.get(sheet, row, col)
}

pub fn used_range(sheet: &ActiveWorksheet) -> Option<CellRange> {
    // Prefer `<dimension>` (lazy first-view / explicit) — O(1).
    if let Some(dim) = &sheet.dimension {
        return Some(dim.clone());
    }
    // Maintained index: O(occupied rows), not O(cells). Scanning cells_1m here
    // cost ~4ms+ per paint and raised edit-cell L median after ensure_edit.
    if sheet.cell_pos.synced_len() == sheet.cells.len() {
        return sheet.cell_pos.used_range();
    }
    let mut min_row = u32::MAX;
    let mut max_row = 0u32;
    let mut min_col = u32::MAX;
    let mut max_col = 0u32;
    let mut any = false;
    for cell in &sheet.cells {
        any = true;
        min_row = min_row.min(cell.row);
        max_row = max_row.max(cell.row);
        min_col = min_col.min(cell.col);
        max_col = max_col.max(cell.col);
    }
    if !any {
        return None;
    }
    Some(CellRange {
        start: crate::model::CellAddress {
            row: min_row,
            col: min_col,
        },
        end: crate::model::CellAddress {
            row: max_row,
            col: max_col,
        },
    })
}

pub fn merge_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<&CellRange> {
    sheet
        .merges
        .iter()
        .find(|m| row >= m.start.row && row <= m.end.row && col >= m.start.col && col <= m.end.col)
}

pub fn range_contains(range: &CellRange, row: u32, col: u32) -> bool {
    row >= range.start.row && row <= range.end.row && col >= range.start.col && col <= range.end.col
}

pub fn dump_value_to_cell_value(value: &DumpCellValue) -> crate::numfmt::CellValue {
    match value {
        DumpCellValue::Null => crate::numfmt::CellValue::Blank,
        DumpCellValue::Number(n) => crate::numfmt::CellValue::Number(*n),
        DumpCellValue::NumberRaw(s) => s
            .parse::<f64>()
            .map(crate::numfmt::CellValue::Number)
            .unwrap_or(crate::numfmt::CellValue::Text(s.to_string())),
        DumpCellValue::String(s) => crate::numfmt::CellValue::Text(s.to_string()),
        DumpCellValue::Bool(b) => crate::numfmt::CellValue::Bool(*b),
        DumpCellValue::Error(e) => crate::numfmt::CellValue::Error(e.to_string()),
    }
}

pub fn is_cell_error(value: &DumpCellValue) -> bool {
    matches!(value, DumpCellValue::Error(_))
}

#[cfg(test)]
mod tests {
    use super::CellIndex;
    use crate::model::{DumpCell, DumpCellValue};

    #[test]
    fn a_row_stays_found_as_cells_are_added_and_removed_anywhere_in_it() {
        // Catches: a row kept as one run of cells giving the wrong cell once a cell is typed out of order, overwritten
        // or deleted, in this row or in one before it: the edit then lands in (or shows) another cell.
        let mut sheet = crate::edit::structure::empty_worksheet("S".into(), 1);
        let mut model = std::collections::BTreeMap::new();
        let mut n = 0.0;
        let mut put = |sheet: &mut crate::model::ActiveWorksheet,
                       model: &mut std::collections::BTreeMap<(u32, u32), f64>,
                       row,
                       col| {
            n += 1.0;
            sheet.upsert_dump_cell(DumpCell::plain(row, col, DumpCellValue::Number(n)));
            model.insert((row, col), n);
        };
        let check = |sheet: &crate::model::ActiveWorksheet,
                     model: &std::collections::BTreeMap<(u32, u32), f64>| {
            for row in 0..5 {
                for col in 0..9 {
                    let found = sheet.find_cell_pos(row, col).map(|i| &sheet.cells[i].value);
                    let want = model.get(&(row, col)).map(|n| DumpCellValue::Number(*n));
                    assert_eq!(found, want.as_ref(), "{row},{col}");
                }
                let cols: Vec<u32> = sheet
                    .cell_pos
                    .row_cols(row)
                    .map(Iterator::collect)
                    .unwrap_or_default();
                let want: Vec<u32> = model
                    .range((row, 0)..=(row, 99))
                    .map(|(k, _)| k.1)
                    .collect();
                assert_eq!(cols, want);
            }
            assert_eq!(
                sheet.cell_pos.used_range(),
                CellIndex::build(sheet).used_range()
            );
        };
        for row in 0..4 {
            for col in 2..7 {
                put(&mut sheet, &mut model, row, col);
            }
        }
        check(&sheet, &model);
        for (row, col) in [(1, 8), (2, 0), (0, 4), (3, 7), (4, 3)] {
            put(&mut sheet, &mut model, row, col);
            check(&sheet, &model);
        }
        for (row, col) in [
            (3, 7),
            (0, 2),
            (1, 4),
            (2, 6),
            (2, 0),
            (4, 3),
            (3, 2),
            (3, 6),
        ] {
            sheet.remove_cell_at_coord(row, col);
            model.remove(&(row, col));
            check(&sheet, &model);
        }
        put(&mut sheet, &mut model, 3, 2);
        check(&sheet, &model);
    }
}
