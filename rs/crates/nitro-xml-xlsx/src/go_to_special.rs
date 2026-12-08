// SPDX-License-Identifier: MIT
//! Excel's Go To Special (#1126): which cells of a sheet a kind of cell names, as the rectangles a multi-range
//! selection holds.
//!
//! Scope, as in Excel: a selection of more than one cell is searched within itself, a single cell stands for the
//! sheet's used range. The answer is sorted by top-left corner in row-major order, so the first rectangle starts at
//! the first match, which becomes the active cell. Adjacent matched cells are coalesced into rectangles. A result of
//! more than [`MAX_AREAS`] rectangles is refused rather than truncated.
//!
//! Constants and Formulas are told apart by whether the cell has a formula; the type of a cell is the type of its
//! value, so a formula that returns an error is a formula of type Errors. The matching works on the model's cell
//! list and never on the grid, so a sheet with a million blank cells costs one pass over its rows, not a million
//! cells.

use std::collections::{BTreeMap, HashMap};

use crate::model::{ActiveWorksheet, CellAddress, CellRange, DumpCell, DumpCellValue, DumpTypeTag};

/// Most rectangles one Go To Special may select. The selection overlay paints, hit-tests and writes into the Name Box
/// every range on every frame, so this keeps a result well inside one frame and its address under about 15 KB.
pub const MAX_AREAS: usize = 1000;
/// Excel's message when nothing matched.
pub const NO_CELLS: &str = "No cells were found.";

/// Which value types a Constants or Formulas search takes in; Excel's four sub-checkboxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueKinds {
    pub numbers: bool,
    pub text: bool,
    pub logicals: bool,
    pub errors: bool,
}

impl ValueKinds {
    pub const ALL: Self = Self {
        numbers: true,
        text: true,
        logicals: true,
        errors: true,
    };

    fn any(self) -> bool {
        self.numbers || self.text || self.logicals || self.errors
    }

    fn takes(self, value: ValueKind) -> bool {
        match value {
            ValueKind::Number => self.numbers,
            ValueKind::Text => self.text,
            ValueKind::Logical => self.logicals,
            ValueKind::Error => self.errors,
        }
    }
}

/// The kinds of cell Go To Special can select.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Special {
    Blanks,
    Constants(ValueKinds),
    Formulas(ValueKinds),
    CurrentRegion,
    LastCell,
    /// Every cell not in a hidden row or column.
    VisibleCells,
}

/// A refusal: `code` is `no_cells`, `too_many_areas` or `bad_argument`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecialError {
    pub code: &'static str,
    pub message: String,
}

fn no_cells() -> SpecialError {
    SpecialError {
        code: "no_cells",
        message: NO_CELLS.to_owned(),
    }
}

fn too_many() -> SpecialError {
    SpecialError {
        code: "too_many_areas",
        message: format!(
            "Go To Special found more than {MAX_AREAS} separate areas, more than a selection can hold. Select a smaller range and try again."
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueKind {
    Number,
    Text,
    Logical,
    Error,
}

/// The type of what a cell holds. A formula with no stored result has not been evaluated; it counts as a number, the
/// type Excel gives a formula before it has calculated.
fn kind_of(cell: &DumpCell) -> ValueKind {
    match (&cell.value, cell.type_tag) {
        (DumpCellValue::Error(_), _) | (_, Some(DumpTypeTag::Error)) => ValueKind::Error,
        (DumpCellValue::Bool(_), _) => ValueKind::Logical,
        (DumpCellValue::String(_), _) => ValueKind::Text,
        _ => ValueKind::Number,
    }
}

/// A blank cell has neither a value nor a formula; one that only carries formatting is blank.
fn is_blank(cell: &DumpCell) -> bool {
    cell.formula.is_none() && matches!(cell.value, DumpCellValue::Null)
}

fn in_range(r: &CellRange, row: u32, col: u32) -> bool {
    row >= r.start.row && row <= r.end.row && col >= r.start.col && col <= r.end.col
}

/// The rectangle of every stored cell, or `A1` for an empty sheet.
pub fn used_range(sheet: &ActiveWorksheet) -> CellRange {
    let mut it = sheet.cells.iter();
    let Some(first) = it.next() else {
        let a1 = CellAddress { row: 0, col: 0 };
        return CellRange { start: a1, end: a1 };
    };
    let (mut r0, mut c0, mut r1, mut c1) = (first.row, first.col, first.row, first.col);
    for c in it {
        r0 = r0.min(c.row);
        c0 = c0.min(c.col);
        r1 = r1.max(c.row);
        c1 = c1.max(c.col);
    }
    CellRange {
        start: CellAddress { row: r0, col: c0 },
        end: CellAddress { row: r1, col: c1 },
    }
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

fn intersect(a: &CellRange, b: &CellRange) -> Option<CellRange> {
    let (r0, c0) = (a.start.row.max(b.start.row), a.start.col.max(b.start.col));
    let (r1, c1) = (a.end.row.min(b.end.row), a.end.col.min(b.end.col));
    (r0 <= r1 && c0 <= c1).then_some(CellRange {
        start: CellAddress { row: r0, col: c0 },
        end: CellAddress { row: r1, col: c1 },
    })
}

/// The ranges a search covers: the selection when it is more than one cell, else the used range.
fn scope_of(sheet: &ActiveWorksheet, selection: &[CellRange]) -> Vec<CellRange> {
    let ranges: Vec<CellRange> = selection.iter().map(normalized).collect();
    match ranges.as_slice() {
        [one] if one.start == one.end => vec![used_range(sheet)],
        [] => vec![used_range(sheet)],
        _ => ranges,
    }
}

/// Joins runs of cells into rectangles, one row at a time, top to bottom.
struct Coalescer {
    /// Rectangles that ended on the row before the one being added, by columns, with their first row.
    open: HashMap<(u32, u32), u32>,
    last_row: Option<u32>,
    done: Vec<CellRange>,
}

impl Coalescer {
    fn new() -> Self {
        Self {
            open: HashMap::new(),
            last_row: None,
            done: Vec::new(),
        }
    }

    fn rect(c0: u32, c1: u32, r0: u32, r1: u32) -> CellRange {
        CellRange {
            start: CellAddress { row: r0, col: c0 },
            end: CellAddress { row: r1, col: c1 },
        }
    }

    /// Rows must come in increasing order; `runs` are disjoint `(first col, last col)` pairs.
    fn row(&mut self, row: u32, runs: &[(u32, u32)]) -> Result<(), SpecialError> {
        let continues = self.last_row.is_some_and(|l| l + 1 == row);
        let mut next = HashMap::with_capacity(runs.len());
        for &(c0, c1) in runs {
            let first = match continues.then(|| self.open.remove(&(c0, c1))).flatten() {
                Some(first) => first,
                None => row,
            };
            next.insert((c0, c1), first);
        }
        self.close_open();
        self.open = next;
        self.last_row = Some(row);
        if self.done.len() + self.open.len() > MAX_AREAS {
            return Err(too_many());
        }
        Ok(())
    }

    fn close_open(&mut self) {
        if let Some(last) = self.last_row {
            for ((c0, c1), first) in self.open.drain() {
                self.done.push(Self::rect(c0, c1, first, last));
            }
        }
    }

    fn finish(mut self) -> Vec<CellRange> {
        self.close_open();
        self.done
    }
}

/// Matched cells as sorted unique `(row, col)`, coalesced.
fn rects_of_cells(mut cells: Vec<(u32, u32)>) -> Result<Vec<CellRange>, SpecialError> {
    cells.sort_unstable();
    cells.dedup();
    let mut co = Coalescer::new();
    let mut i = 0;
    while i < cells.len() {
        let row = cells[i].0;
        let mut runs: Vec<(u32, u32)> = Vec::new();
        while i < cells.len() && cells[i].0 == row {
            let col = cells[i].1;
            match runs.last_mut() {
                Some(last) if last.1 + 1 == col => last.1 = col,
                _ => runs.push((col, col)),
            }
            i += 1;
        }
        co.row(row, &runs)?;
    }
    Ok(co.finish())
}

/// Sort row-major by top-left, drop duplicates and rectangles inside another.
fn tidy(mut rects: Vec<CellRange>) -> Vec<CellRange> {
    let key = |r: &CellRange| (r.start.row, r.start.col, r.end.row, r.end.col);
    rects.sort_by_key(key);
    rects.dedup();
    let inside = |a: &CellRange, b: &CellRange| {
        a != b
            && a.start.row >= b.start.row
            && a.start.col >= b.start.col
            && a.end.row <= b.end.row
            && a.end.col <= b.end.col
    };
    let all = rects.clone();
    rects.retain(|r| !all.iter().any(|o| inside(r, o)));
    rects
}

/// The cells that are not blank, as sorted columns per row.
fn filled_by_row(sheet: &ActiveWorksheet) -> BTreeMap<u32, Vec<u32>> {
    let mut by_row: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for c in sheet.cells.iter().filter(|c| !is_blank(c)) {
        by_row.entry(c.row).or_default().push(c.col);
    }
    for cols in by_row.values_mut() {
        cols.sort_unstable();
        cols.dedup();
    }
    by_row
}

fn blanks_in(
    by_row: &BTreeMap<u32, Vec<u32>>,
    range: &CellRange,
) -> Result<Vec<CellRange>, SpecialError> {
    let (c0, c1) = (range.start.col, range.end.col);
    let mut co = Coalescer::new();
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for row in range.start.row..=range.end.row {
        runs.clear();
        let mut from = c0;
        if let Some(cols) = by_row.get(&row) {
            for &col in &cols[cols.partition_point(|&c| c < c0)..] {
                if col > c1 {
                    break;
                }
                if col > from {
                    runs.push((from, col - 1));
                }
                from = col + 1;
            }
        }
        if from <= c1 {
            runs.push((from, c1));
        }
        co.row(row, &runs)?;
    }
    Ok(co.finish())
}

/// Sorted `(first, last)` stretches of `lo..=hi` that are not hidden.
fn visible_stretches(lo: u32, hi: u32, hidden: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut from = lo;
    for &(h0, h1) in hidden {
        if h1 < from || h0 > hi {
            continue;
        }
        if h0 > from {
            out.push((from, h0 - 1));
        }
        from = from.max(h1.saturating_add(1));
        if from > hi {
            return out;
        }
    }
    if from <= hi {
        out.push((from, hi));
    }
    out
}

fn hidden_rows(sheet: &ActiveWorksheet, lo: u32, hi: u32) -> Vec<(u32, u32)> {
    sheet
        .row_info
        .range(lo..=hi)
        .filter(|(_, info)| info.hidden == Some(true))
        .map(|(&r, _)| (r, r))
        .collect()
}

fn hidden_cols(sheet: &ActiveWorksheet) -> Vec<(u32, u32)> {
    let mut cols: Vec<(u32, u32)> = sheet
        .columns
        .iter()
        .filter(|c| c.hidden == Some(true))
        .map(|c| (c.min, c.max))
        .collect();
    cols.sort_unstable();
    cols
}

fn visible_in(sheet: &ActiveWorksheet, range: &CellRange) -> Result<Vec<CellRange>, SpecialError> {
    let rows = visible_stretches(
        range.start.row,
        range.end.row,
        &hidden_rows(sheet, range.start.row, range.end.row),
    );
    let cols = visible_stretches(range.start.col, range.end.col, &hidden_cols(sheet));
    if rows.len().saturating_mul(cols.len()) > MAX_AREAS {
        return Err(too_many());
    }
    let mut out = Vec::with_capacity(rows.len() * cols.len());
    for &(r0, r1) in &rows {
        for &(c0, c1) in &cols {
            out.push(Coalescer::rect(c0, c1, r0, r1));
        }
    }
    Ok(out)
}

/// The block of non-blank cells around `active`, grown a ring at a time until nothing touches it, diagonals included.
fn current_region(sheet: &ActiveWorksheet, active: CellAddress) -> CellRange {
    let by_row = filled_by_row(sheet);
    let mut by_col: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (&row, cols) in &by_row {
        for &col in cols {
            by_col.entry(col).or_default().push(row);
        }
    }
    // Both maps list their lines in increasing order, so by_col's rows are already sorted.
    let any = |line: Option<&Vec<u32>>, lo: u32, hi: u32| {
        line.is_some_and(|v| {
            let at = v.partition_point(|&x| x < lo);
            v.get(at).is_some_and(|&x| x <= hi)
        })
    };
    let (mut r0, mut c0, mut r1, mut c1) = (active.row, active.col, active.row, active.col);
    loop {
        let (lo_c, hi_c) = (c0.saturating_sub(1), c1.saturating_add(1));
        let (lo_r, hi_r) = (r0.saturating_sub(1), r1.saturating_add(1));
        let mut grew = false;
        if r0 > 0 && any(by_row.get(&(r0 - 1)), lo_c, hi_c) {
            r0 -= 1;
            grew = true;
        }
        if any(by_row.get(&(r1 + 1)), lo_c, hi_c) {
            r1 += 1;
            grew = true;
        }
        if c0 > 0 && any(by_col.get(&(c0 - 1)), lo_r, hi_r) {
            c0 -= 1;
            grew = true;
        }
        if any(by_col.get(&(c1 + 1)), lo_r, hi_r) {
            c1 += 1;
            grew = true;
        }
        if !grew {
            return Coalescer::rect(c0, c1, r0, r1);
        }
    }
}

/// The rectangles `what` selects, sorted row-major by top-left corner; the first starts at the first match.
/// `selection` is the current selection (every range) and `active` its active cell.
pub fn go_to_special(
    sheet: &ActiveWorksheet,
    selection: &[CellRange],
    active: CellAddress,
    what: Special,
) -> Result<Vec<CellRange>, SpecialError> {
    match what {
        Special::LastCell => {
            let used = used_range(sheet);
            let last = CellAddress {
                row: used.end.row,
                col: used.end.col,
            };
            return Ok(vec![CellRange {
                start: last,
                end: last,
            }]);
        }
        Special::CurrentRegion => return Ok(vec![current_region(sheet, active)]),
        Special::Constants(k) | Special::Formulas(k) if !k.any() => {
            return Err(SpecialError {
                code: "bad_argument",
                message: "choose at least one of numbers, text, logicals and errors".to_owned(),
            })
        }
        _ => {}
    }
    let scope = scope_of(sheet, selection);
    let mut found: Vec<CellRange> = Vec::new();
    match what {
        Special::Blanks => {
            // Blanks beyond the used range are not offered: a selected column has a million of them.
            let used = used_range(sheet);
            let by_row = filled_by_row(sheet);
            for range in scope.iter().filter_map(|r| intersect(r, &used)) {
                found.extend(blanks_in(&by_row, &range)?);
                if found.len() > MAX_AREAS {
                    return Err(too_many());
                }
            }
        }
        Special::Constants(k) | Special::Formulas(k) => {
            let formulas = matches!(what, Special::Formulas(_));
            let cells: Vec<(u32, u32)> = sheet
                .cells
                .iter()
                .filter(|c| c.formula.is_some() == formulas && !is_blank(c))
                .filter(|c| k.takes(kind_of(c)))
                .filter(|c| scope.iter().any(|r| in_range(r, c.row, c.col)))
                .map(|c| (c.row, c.col))
                .collect();
            found = rects_of_cells(cells)?;
        }
        Special::VisibleCells => {
            for range in &scope {
                found.extend(visible_in(sheet, range)?);
                if found.len() > MAX_AREAS {
                    return Err(too_many());
                }
            }
        }
        Special::LastCell | Special::CurrentRegion => {}
    }
    let found = tidy(found);
    if found.is_empty() {
        return Err(no_cells());
    }
    if found.len() > MAX_AREAS {
        return Err(too_many());
    }
    Ok(found)
}
