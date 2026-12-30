// SPDX-License-Identifier: MIT
//! Excel's Go To Special (#1126): which cells of a sheet a kind of cell names, as the rectangles a multi-range
//! selection holds.
//!
//! Scope, as in Excel: a selection of more than one cell is searched within itself, a single cell stands for the
//! sheet's used range. Notes, conditional formats and data validation instead take a single cell to mean the whole
//! sheet, since they can sit on blank cells below the data; Precedents and Dependents work on the selection itself;
//! Current array on the active cell alone. The answer is sorted by top-left corner in row-major order, so the first rectangle starts at
//! the first match, which becomes the active cell. Adjacent matched cells are coalesced into rectangles. A result of
//! more than [`MAX_AREAS`] rectangles is refused rather than truncated.
//!
//! Constants and Formulas are told apart by whether the cell has a formula; the type of a cell is the type of its
//! value, so a formula that returns an error is a formula of type Errors. The matching works on the model's cell
//! list and never on the grid, so a sheet with a million blank cells costs one pass over its rows, not a million
//! cells.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::{BTreeMap, HashMap};

use crate::address::{MAX_COL, MAX_ROW};
use crate::formula::CalcEngine;
use crate::formula_translate::translate_formula;
use crate::model::{
    ActiveWorksheet, CellAddress, CellRange, ConditionalRule, DumpCell, DumpCellValue, DumpTypeTag,
};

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
    /// Cells with a note (a legacy comment).
    Notes,
    /// Cells under a conditional format: all, or those with the active cell's rules (#1060).
    ConditionalFormats(Match),
    /// Cells under data validation: all, or those with the active cell's rule.
    DataValidation(Match),
    /// In each row of the scope, the cells that differ from the cell in the active cell's column.
    RowDifferences,
    /// In each column of the scope, the cells that differ from the cell in the active cell's row.
    ColumnDifferences,
    /// The cells the formulas in the selection read.
    Precedents(Depth),
    /// The cells whose formulas read the selection.
    Dependents(Depth),
    /// The array formula range holding the active cell.
    CurrentArray,
}

/// Excel's All / Same option of Conditional formats and Data validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    All,
    Same,
}

/// Excel's "Direct only" / "All levels" option of Precedents and Dependents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    Direct,
    AllLevels,
}

/// The workbook's dependency graph, built by [`crate::editor::link_graph`], and the index of the sheet searched.
/// Precedents and Dependents need it; every other kind ignores it.
pub struct Links<'a> {
    pub engine: &'a CalcEngine,
    pub sheet: u32,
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
    rects.small_sort_by_key(key);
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
/// `selection` is the current selection (every range) and `active` its active cell. Precedents and Dependents are
/// refused here (`unsupported`): they need [`go_to_special_linked`].
pub fn go_to_special(
    sheet: &ActiveWorksheet,
    selection: &[CellRange],
    active: CellAddress,
    what: Special,
) -> Result<Vec<CellRange>, SpecialError> {
    go_to_special_linked(sheet, selection, active, what, None)
}

/// [`go_to_special`] with the dependency graph for Precedents and Dependents.
pub fn go_to_special_linked(
    sheet: &ActiveWorksheet,
    selection: &[CellRange],
    active: CellAddress,
    what: Special,
    links: Option<&Links>,
) -> Result<Vec<CellRange>, SpecialError> {
    match what {
        Special::CurrentArray => return Ok(vec![current_array(sheet, active)?]),
        Special::Precedents(depth) | Special::Dependents(depth) => {
            let links = links.ok_or_else(|| SpecialError {
                code: "unsupported",
                message: "Precedents and Dependents need the workbook's dependency graph"
                    .to_owned(),
            })?;
            return linked(selection, active, what, depth, links);
        }
        _ => {}
    }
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
        Special::Notes => {
            let wide = scope_wide(selection);
            let cells: Vec<(u32, u32)> = sheet
                .notes
                .iter()
                .filter(|a| wide.iter().any(|r| in_range(r, a.row, a.col)))
                .map(|a| (a.row, a.col))
                .collect();
            found = rects_of_cells(cells)?;
        }
        Special::ConditionalFormats(m) => {
            found = clip(
                &conditional_formats(sheet, active, m)?,
                &scope_wide(selection),
            );
        }
        Special::DataValidation(m) => {
            found = clip(&data_validations(sheet, active, m)?, &scope_wide(selection));
        }
        Special::RowDifferences | Special::ColumnDifferences => {
            found = differences(sheet, &scope, active, what == Special::ColumnDifferences)?;
        }
        Special::LastCell
        | Special::CurrentRegion
        | Special::CurrentArray
        | Special::Precedents(_)
        | Special::Dependents(_) => {}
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

fn whole_sheet() -> CellRange {
    CellRange {
        start: CellAddress { row: 0, col: 0 },
        end: CellAddress {
            row: MAX_ROW,
            col: MAX_COL,
        },
    }
}

/// Like [`scope_of`], but a single cell stands for the whole sheet: notes, formats and validation can sit on blank
/// cells far below the data, so the used range would hide them.
fn scope_wide(selection: &[CellRange]) -> Vec<CellRange> {
    let ranges: Vec<CellRange> = selection.iter().map(normalized).collect();
    match ranges.as_slice() {
        [one] if one.start == one.end => vec![whole_sheet()],
        [] => vec![whole_sheet()],
        _ => ranges,
    }
}

fn clip(found: &[CellRange], scope: &[CellRange]) -> Vec<CellRange> {
    found
        .iter()
        .flat_map(|f| {
            scope
                .iter()
                .filter_map(move |s| intersect(&normalized(f), s))
        })
        .collect()
}

fn contains(r: &CellRange, a: CellAddress) -> bool {
    let r = normalized(r);
    in_range(&r, a.row, a.col)
}

fn zero_priority(rule: &mut ConditionalRule) {
    use ConditionalRule::*;
    match rule {
        CellIs { priority, .. }
        | Expression { priority, .. }
        | ColorScale { priority, .. }
        | DataBar { priority, .. }
        | IconSet { priority, .. }
        | Text { priority, .. }
        | Top10 { priority, .. }
        | AboveAverage { priority, .. }
        | UniqueDup { priority, .. }
        | Other { priority, .. } => *priority = 0,
    }
}

/// A rule's identity: everything but its priority, which differs between two otherwise identical rules.
fn rule_key(rule: &ConditionalRule) -> String {
    let mut r = rule.clone();
    zero_priority(&mut r);
    format!("{r:?}")
}

/// Most conditional-format ranges a Same search compares; it walks the grid their edges cut.
const MAX_CF_RANGES: usize = 200;

fn conditional_formats(
    sheet: &ActiveWorksheet,
    active: CellAddress,
    m: Match,
) -> Result<Vec<CellRange>, SpecialError> {
    let blocks: Vec<(Vec<String>, &[CellRange])> = sheet
        .conditional_formats
        .iter()
        .filter(|b| !b.rules.is_empty())
        .map(|b| (b.rules.iter().map(rule_key).collect(), b.ranges.as_slice()))
        .collect();
    if m == Match::All {
        return Ok(blocks
            .iter()
            .flat_map(|(_, r)| r.iter().map(normalized))
            .collect());
    }
    let signature = |at: CellAddress| -> Vec<&String> {
        let mut keys: Vec<&String> = blocks
            .iter()
            .filter(|(_, ranges)| ranges.iter().any(|r| contains(r, at)))
            .flat_map(|(k, _)| k.iter())
            .collect();
        keys.small_sort();
        keys.dedup();
        keys
    };
    let target = signature(active);
    if target.is_empty() {
        return Err(no_cells());
    }
    let ranges: Vec<CellRange> = blocks
        .iter()
        .flat_map(|(_, r)| r.iter().map(normalized))
        .collect();
    if ranges.len() > MAX_CF_RANGES {
        return Err(SpecialError {
            code: "too_many_areas",
            message: format!(
                "The sheet has more than {MAX_CF_RANGES} conditional-format ranges, more than Same can compare. Select a smaller range or use All."
            ),
        });
    }
    let edges = |pick: &dyn Fn(&CellRange) -> (u32, u32)| -> Vec<u32> {
        let mut e: Vec<u32> = ranges
            .iter()
            .flat_map(|r| {
                let (a, b) = pick(r);
                [a, b + 1]
            })
            .collect();
        e.sort_unstable();
        e.dedup();
        e
    };
    let rows = edges(&|r| (r.start.row, r.end.row));
    let cols = edges(&|r| (r.start.col, r.end.col));
    let mut out = Vec::new();
    for rw in rows.windows(2) {
        for cw in cols.windows(2) {
            let at = CellAddress {
                row: rw[0],
                col: cw[0],
            };
            if signature(at) == target {
                out.push(Coalescer::rect(cw[0], cw[1] - 1, rw[0], rw[1] - 1));
            }
        }
    }
    Ok(merge_rects(out))
}

fn data_validations(
    sheet: &ActiveWorksheet,
    active: CellAddress,
    m: Match,
) -> Result<Vec<CellRange>, SpecialError> {
    let rule = |dv: &crate::model::DataValidation| {
        let mut d = dv.clone();
        d.ranges.clear();
        d.from_ext = false;
        d
    };
    let all = sheet.data_validations.iter();
    if m == Match::All {
        return Ok(all.flat_map(|d| d.ranges.iter().map(normalized)).collect());
    }
    let target = sheet
        .data_validations
        .iter()
        .find(|d| d.ranges.iter().any(|r| contains(r, active)))
        .map(rule)
        .ok_or_else(no_cells)?;
    Ok(all
        .filter(|d| rule(d) == target)
        .flat_map(|d| d.ranges.iter().map(normalized))
        .collect())
}

fn number_of(v: &DumpCellValue) -> Option<f64> {
    match v {
        DumpCellValue::Number(n) => Some(*n),
        DumpCellValue::NumberRaw(s) => s.parse().ok(),
        _ => None,
    }
}

/// Whether two cells hold the same thing. Formulas compare as relative formulas (as in R1C1): `a`'s is moved to
/// `b`'s position first. Constants compare by value, exactly (text is case-sensitive).
fn same_content(
    a: Option<&DumpCell>,
    at: (u32, u32),
    b: Option<&DumpCell>,
    bt: (u32, u32),
) -> bool {
    let a = a.filter(|c| !is_blank(c));
    let b = b.filter(|c| !is_blank(c));
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => match (&a.formula, &b.formula) {
            (Some(fa), Some(fb)) => {
                let d_row = i32::try_from(i64::from(bt.0) - i64::from(at.0)).unwrap_or(i32::MAX);
                let d_col = i32::try_from(i64::from(bt.1) - i64::from(at.1)).unwrap_or(i32::MAX);
                translate_formula(fa, d_row, d_col) == *fb
            }
            (None, None) => match (number_of(&a.value), number_of(&b.value)) {
                (Some(x), Some(y)) => x == y,
                _ => a.value == b.value,
            },
            _ => false,
        },
        _ => false,
    }
}

/// Row or column differences over `scope`, within the used range (a blank is only a difference where something is).
fn differences(
    sheet: &ActiveWorksheet,
    scope: &[CellRange],
    active: CellAddress,
    by_column: bool,
) -> Result<Vec<CellRange>, SpecialError> {
    let used = used_range(sheet);
    let at: HashMap<(u32, u32), &DumpCell> =
        sheet.cells.iter().map(|c| ((c.row, c.col), c)).collect();
    let mut found = Vec::new();
    for range in scope.iter().filter_map(|r| intersect(r, &used)) {
        let mut co = Coalescer::new();
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for row in range.start.row..=range.end.row {
            runs.clear();
            for col in range.start.col..=range.end.col {
                let cmp = if by_column {
                    (active.row, col)
                } else {
                    (row, active.col)
                };
                if (row, col) != cmp
                    && !same_content(
                        at.get(&(row, col)).copied(),
                        (row, col),
                        at.get(&cmp).copied(),
                        cmp,
                    )
                {
                    match runs.last_mut() {
                        Some(last) if last.1 + 1 == col => last.1 = col,
                        _ => runs.push((col, col)),
                    }
                }
            }
            co.row(row, &runs)?;
        }
        found.extend(co.finish());
        if found.len() > MAX_AREAS {
            return Err(too_many());
        }
    }
    Ok(found)
}

/// Joins rectangles that touch along a full edge, until none do. Overlapping neighbours join too.
fn merge_rects(mut rects: Vec<CellRange>) -> Vec<CellRange> {
    loop {
        let before = rects.len();
        for by_columns in [true, false] {
            // Group by the span that must match; walk each group along the other axis.
            let key = |r: &CellRange| {
                if by_columns {
                    (r.start.col, r.end.col, r.start.row, r.end.row)
                } else {
                    (r.start.row, r.end.row, r.start.col, r.end.col)
                }
            };
            rects.small_sort_by_key(key);
            let mut out: Vec<CellRange> = Vec::with_capacity(rects.len());
            for r in rects {
                if let Some(last) = out.last_mut() {
                    let (lk, rk) = (key(last), key(&r));
                    if lk.0 == rk.0 && lk.1 == rk.1 && rk.2 <= lk.3.saturating_add(1) {
                        if by_columns {
                            last.end.row = last.end.row.max(r.end.row);
                        } else {
                            last.end.col = last.end.col.max(r.end.col);
                        }
                        continue;
                    }
                }
                out.push(r);
            }
            rects = out;
        }
        if rects.len() == before {
            return rects;
        }
    }
}

/// The array formula range holding `active`: a legacy array, or the spill of a dynamic array.
fn current_array(sheet: &ActiveWorksheet, active: CellAddress) -> Result<CellRange, SpecialError> {
    if let Some(r) = sheet
        .cells
        .iter()
        .filter_map(DumpCell::array_range)
        .find(|r| contains(r, active))
    {
        return Ok(normalized(r));
    }
    let here = sheet
        .cells
        .iter()
        .find(|c| c.row == active.row && c.col == active.col);
    let anchor = match here.and_then(|c| c.spill_anchor()) {
        Some(a) => *a,
        None => active,
    };
    let spill: Vec<&DumpCell> = sheet
        .cells
        .iter()
        .filter(|c| c.spill_anchor() == Some(&anchor))
        .collect();
    if spill.is_empty() {
        return Err(no_cells());
    }
    let rows = spill.iter().map(|c| c.row).chain([anchor.row]);
    let cols = spill.iter().map(|c| c.col).chain([anchor.col]);
    Ok(Coalescer::rect(
        cols.clone().min().unwrap_or(anchor.col),
        cols.max().unwrap_or(anchor.col),
        rows.clone().min().unwrap_or(anchor.row),
        rows.max().unwrap_or(anchor.row),
    ))
}

/// Most areas a Precedents or Dependents search gathers before merging; beyond it the answer cannot be a selection.
const MAX_LINKED: usize = 20_000;

/// Precedents or Dependents of the selection itself (a single cell is just that cell), on the searched sheet only:
/// Excel selects on the active sheet.
fn linked(
    selection: &[CellRange],
    active: CellAddress,
    what: Special,
    depth: Depth,
    links: &Links,
) -> Result<Vec<CellRange>, SpecialError> {
    let mut from: Vec<CellRange> = selection.iter().map(normalized).collect();
    if from.is_empty() {
        from.push(CellRange {
            start: active,
            end: active,
        });
    }
    let all = depth == Depth::AllLevels;
    let areas = if matches!(what, Special::Precedents(_)) {
        links.engine.precedent_areas(links.sheet, &from, all)
    } else {
        links.engine.dependent_areas(links.sheet, &from, all)
    };
    let here: Vec<CellRange> = areas
        .into_iter()
        .filter(|(s, _)| *s == links.sheet)
        .map(|(_, r)| r)
        .collect();
    if here.len() > MAX_LINKED {
        return Err(too_many());
    }
    let found = tidy(merge_rects(here));
    if found.is_empty() {
        return Err(no_cells());
    }
    if found.len() > MAX_AREAS {
        return Err(too_many());
    }
    Ok(found)
}
