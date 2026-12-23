// SPDX-License-Identifier: MIT
//! The calc engine's copy of a sheet's cells. A cell is 32 bytes and a column index 4, laid out
//! per row in column order: the engine used to hold every cell in a hash map of 112-byte
//! entries plus a second ordered set of the columns, about 5 times the loaded sheet itself.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::calc::Scalar;
use crate::model::{CellAddress, CellRange};

/// A cell's value. Text shares the allocation of the loaded sheet's string.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum HostValue {
    Empty,
    Number(f64),
    Bool(bool),
    Text(Arc<str>),
    Error(Arc<str>),
}

impl HostValue {
    pub(super) fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    pub(super) fn to_scalar(&self) -> Scalar {
        match self {
            Self::Empty => Scalar::Empty,
            Self::Number(n) => Scalar::Number(*n),
            Self::Bool(b) => Scalar::Bool(*b),
            Self::Text(t) => Scalar::Text(t.to_string()),
            Self::Error(e) => Scalar::Error(e.to_string()),
        }
    }

    pub(super) fn from_scalar(value: Scalar) -> Self {
        match value {
            Scalar::Empty => Self::Empty,
            Scalar::Number(n) => Self::Number(n),
            Scalar::Bool(b) => Self::Bool(b),
            Scalar::Text(t) => Self::Text(t.into()),
            Scalar::Error(e) => Self::Error(e.into()),
        }
    }
}

/// What only formula, spill and array cells carry.
#[derive(Debug, Clone, Default)]
struct HostExt {
    formula: Option<String>,
    spill_anchor: Option<CellAddress>,
    legacy: bool,
    array_range: Option<CellRange>,
}

#[derive(Debug, Clone)]
pub(super) struct HostCell {
    pub(super) value: HostValue,
    ext: Option<Box<HostExt>>,
}

impl HostCell {
    pub(super) fn new(
        value: HostValue,
        formula: Option<String>,
        spill_anchor: Option<CellAddress>,
        legacy: bool,
        array_range: Option<CellRange>,
    ) -> Self {
        let mut cell = Self { value, ext: None };
        if formula.is_some() || spill_anchor.is_some() || legacy || array_range.is_some() {
            cell.ext = Some(Box::new(HostExt {
                formula,
                spill_anchor,
                legacy,
                array_range,
            }));
        }
        cell
    }

    pub(super) fn formula(&self) -> Option<&str> {
        self.ext.as_ref()?.formula.as_deref()
    }

    pub(super) fn spill_anchor(&self) -> Option<CellAddress> {
        self.ext.as_ref()?.spill_anchor
    }

    pub(super) fn legacy(&self) -> bool {
        self.ext.as_ref().is_some_and(|ext| ext.legacy)
    }

    pub(super) fn array_range(&self) -> Option<&CellRange> {
        self.ext.as_ref()?.array_range.as_ref()
    }

    fn ext_mut(&mut self) -> &mut HostExt {
        self.ext.get_or_insert_with(Box::default)
    }

    fn drop_empty_ext(&mut self) {
        if self.ext.as_ref().is_some_and(|ext| {
            ext.formula.is_none()
                && ext.spill_anchor.is_none()
                && !ext.legacy
                && ext.array_range.is_none()
        }) {
            self.ext = None;
        }
    }

    pub(super) fn set_formula(&mut self, formula: Option<String>) {
        if formula.is_some() || self.ext.is_some() {
            self.ext_mut().formula = formula;
            self.drop_empty_ext();
        }
    }

    pub(super) fn set_spill_anchor(&mut self, anchor: Option<CellAddress>) {
        if anchor.is_some() || self.ext.is_some() {
            self.ext_mut().spill_anchor = anchor;
            self.drop_empty_ext();
        }
    }

    pub(super) fn set_legacy(&mut self, legacy: bool) {
        if legacy || self.ext.is_some() {
            self.ext_mut().legacy = legacy;
            self.drop_empty_ext();
        }
    }

    pub(super) fn set_array_range(&mut self, range: Option<CellRange>) {
        if range.is_some() || self.ext.is_some() {
            self.ext_mut().array_range = range;
            self.drop_empty_ext();
        }
    }
}

/// The cells of one row, by ascending column.
#[derive(Debug, Default, Clone)]
pub(super) struct RowCells {
    cols: Vec<u32>,
    cells: Vec<HostCell>,
}

impl RowCells {
    pub(super) fn is_empty(&self) -> bool {
        self.cols.is_empty()
    }

    pub(super) fn last_col(&self) -> Option<u32> {
        self.cols.last().copied()
    }

    /// Cells in column order.
    pub(super) fn iter(&self) -> impl DoubleEndedIterator<Item = (u32, &HostCell)> {
        self.cols.iter().copied().zip(self.cells.iter())
    }

    /// Cells whose column lies in `start..=end`.
    pub(super) fn range(&self, start: u32, end: u32) -> impl Iterator<Item = (u32, &HostCell)> {
        let from = self.cols.partition_point(|&c| c < start);
        let to = self.cols.partition_point(|&c| c <= end);
        self.cols[from..to]
            .iter()
            .copied()
            .zip(self.cells[from..to].iter())
    }
}

#[derive(Debug, Clone)]
pub(super) struct SheetGrid {
    pub(super) rows: BTreeMap<u32, RowCells>,
    pub(super) merges: Vec<CellRange>,
    pub(super) tables: Vec<super::calc::TableMeta>,
    pub(super) hidden: BTreeSet<u32>,
    /// Hidden rows that an AutoFilter hid (SUBTOTAL skips them whatever its function number).
    pub(super) filtered: BTreeSet<u32>,
    /// The row cells were last added to. Seeding fills a row at a time, so a row is shrunk to
    /// fit when the next one is started, rather than carrying a doubled `Vec` for the rest of
    /// the session.
    open_row: Option<u32>,
}

impl SheetGrid {
    pub(super) fn new(
        merges: Vec<CellRange>,
        tables: Vec<super::calc::TableMeta>,
        hidden: BTreeSet<u32>,
    ) -> Self {
        Self {
            rows: BTreeMap::new(),
            merges,
            tables,
            hidden,
            filtered: BTreeSet::new(),
            open_row: None,
        }
    }

    pub(super) fn get(&self, row: u32, col: u32) -> Option<&HostCell> {
        let cells = self.rows.get(&row)?;
        let at = cells.cols.binary_search(&col).ok()?;
        Some(&cells.cells[at])
    }

    pub(super) fn get_mut(&mut self, row: u32, col: u32) -> Option<&mut HostCell> {
        let cells = self.rows.get_mut(&row)?;
        let at = cells.cols.binary_search(&col).ok()?;
        Some(&mut cells.cells[at])
    }

    pub(super) fn insert(&mut self, row: u32, col: u32, cell: HostCell) {
        if self.open_row != Some(row) {
            if let Some(done) = self.open_row.and_then(|open| self.rows.get_mut(&open)) {
                done.cols.shrink_to_fit();
                done.cells.shrink_to_fit();
            }
            self.open_row = Some(row);
        }
        let cells = self.rows.entry(row).or_default();
        if cells.cols.last().is_none_or(|&last| last < col) {
            cells.cols.push(col);
            cells.cells.push(cell);
            return;
        }
        match cells.cols.binary_search(&col) {
            Ok(at) => cells.cells[at] = cell,
            Err(at) => {
                cells.cols.insert(at, col);
                cells.cells.insert(at, cell);
            }
        }
    }

    pub(super) fn remove_at(&mut self, row: u32, col: u32) {
        let Some(cells) = self.rows.get_mut(&row) else {
            return;
        };
        if let Ok(at) = cells.cols.binary_search(&col) {
            cells.cols.remove(at);
            cells.cells.remove(at);
        }
        if cells.is_empty() {
            self.rows.remove(&row);
        }
    }

    /// Every cell with its position, in row-major order.
    pub(super) fn iter(&self) -> impl Iterator<Item = (u32, u32, &HostCell)> {
        self.rows
            .iter()
            .flat_map(|(&row, cells)| cells.iter().map(move |(col, cell)| (row, col, cell)))
    }
}
