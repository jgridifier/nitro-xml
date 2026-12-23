// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/edit/session-calc.ts;
// changes listed in PROVENANCE.md.
//! When an edit session recalculates: incrementally after cell edits, and fully after
//! structural edits. Rust [`CalcEngine`] has no `shift_cells` / `rename_sheet`, so a
//! shift or rename hint reloads the host grid, invalidates, and recalculates everything.

use std::time::Duration;

use serde_json::{json, Value};

use crate::edit::host::XlsxHost;
use crate::formula::{
    lone_formula_value, CalcBookSeed, CalcCellSeed, CalcEngine, CalcSheetSeed, CalcTableSeed,
    CalculatedCell, CellPos, LineShift,
};
use crate::model::{CellAddress, CellRange, DumpCell, DumpCellValue};

/// Row or column shift the upstream engine would apply in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShiftAxis {
    Row,
    Col,
}

/// What the engine must follow for a step. `None` when it cannot (a full rebuild).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalcHint {
    Shift {
        sheet: u32,
        axis: ShiftAxis,
        at: u32,
        count: i32,
    },
    Rename {
        from: String,
        to: String,
    },
}

/// The most cells a formula typed during the build may read for its result to be worked out alone.
const LONE_MAX_CELLS: u64 = 4096;

/// Apply, undo, or redo of one history step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepMode {
    Apply,
    Undo,
    Redo,
}

/// The cells and structure flag the session recorded for one step.
#[derive(Debug, Clone)]
pub struct EditorStep {
    pub structural: bool,
    pub sheet: Option<u32>,
    pub ranges: Vec<String>,
    pub hint: Option<CalcHint>,
    /// The step changed no cell value and nothing a formula reads (a format, a size, the view): it needs
    /// no recalculation, however many cells it covers.
    pub values_unchanged: bool,
    /// The step changed only sizes and hidden rows or columns: no formula and no cell, so the graph stands and
    /// only formulas that read a row shown or hidden are recalculated.
    pub layout_only: bool,
    /// The step changed a sheet's tables (a range, a name, a column): the formulas that name one are read again.
    pub tables: bool,
    /// Every formula value was current when the step began (see `ChangeSet::calculated_before`).
    pub calculated_before: bool,
}

/// Recalculates the workbook after edit steps and copies formula values back.
pub struct SessionCalculator {
    engine: CalcEngine,
    /// False when the session was created with `recalc: false`.
    enabled: bool,
    /// Structural edits the engine could not follow leave the dependency graph stale.
    stale_graph: bool,
    /// Cells changed in manual mode since the last calculation.
    dirty: Vec<CellPos>,
    /// Settings at the last calculation; `None` before the first.
    calculated: Option<String>,
    /// The engine is still being built from the host, a slice at a time.
    warming: Option<Warming>,
    /// The next write-back copies every formula value, not only the changed ones. The engine of
    /// [`Self::open`] is seeded from the file, not from the host, so the two may differ cell by cell.
    export_all: bool,
    /// Cells edited while the engine was still being built, in order. The edits are in the host
    /// and not yet in the engine; [`Self::take_pending`] hands them over when the build is done.
    pending: Vec<CellPos>,
    /// Set while [`Self::calculate_on_open`] runs: its results are not edits, so save does not
    /// patch them into parts it keeps.
    opening: bool,
    /// A formula reads the clock (`NOW`, `TODAY`) and the values the file was saved with have not been
    /// replaced yet: [`Self::settle_clock`] does it once the engine is built, or any calculation does it first.
    clock_pending: bool,
}

/// Where a background engine build stands: the grid is copied cell by cell, then the dependency
/// graph is built formula by formula.
struct Warming {
    sheet: usize,
    cell: usize,
    /// Cells copied so far, over all sheets.
    seeded: usize,
    total_cells: usize,
    grid_done: bool,
    /// Edits the host took before the build began: the stored values cannot be trusted.
    trust_stored: bool,
    /// The graph is built once the grid is complete, unless calculation is manual.
    graph: bool,
}

impl Warming {
    /// Seeding the grid is the first 60 percent, the dependency graph the rest.
    fn percent(&self, engine: &CalcEngine) -> u8 {
        let done = if !self.grid_done {
            self.seeded * 60 / self.total_cells.max(1)
        } else {
            let (built, total) = engine.prepare_progress();
            60 + built * 39 / total.max(1)
        };
        u8::try_from(done.min(99)).unwrap_or(99)
    }
}

/// How far a background build has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarmProgress {
    /// Nothing left to build.
    Ready,
    /// Nothing left to build, and edits made meanwhile were calculated just now: repaint.
    Applied,
    /// Percent complete, 0 to 99.
    Working(u8),
}

impl SessionCalculator {
    /// Load a calc engine from the same package bytes as the edit host.
    pub fn open(bytes: &[u8], enabled: bool) -> Result<Self, String> {
        let mut engine = CalcEngine::load(bytes)?;
        engine.track_changes(true);
        Ok(Self {
            engine,
            enabled,
            stale_graph: false,
            dirty: Vec::new(),
            calculated: None,
            warming: None,
            export_all: true,
            pending: Vec::new(),
            opening: false,
            clock_pending: false,
        })
    }

    /// Seed from the live editor, including edits made before calculation, in one go.
    pub fn from_host(host: &XlsxHost) -> Self {
        let mut calc = Self::begin(host);
        calc.finish_warm(host);
        calc
    }

    /// Start building an engine from the live editor. Drive it with [`Self::warm_step`], or let
    /// the first edit finish it ([`Self::finish_warm`]).
    pub fn begin(host: &XlsxHost) -> Self {
        let mut engine = CalcEngine::from_book(book_meta(host));
        engine.track_changes(true);
        for (index, sheet) in host.sheets.iter().enumerate() {
            engine.reserve_cells(index as u32, sheet.cells.len());
        }
        Self {
            engine,
            enabled: true,
            stale_graph: false,
            dirty: Vec::new(),
            calculated: None,
            warming: Some(Warming {
                sheet: 0,
                cell: 0,
                seeded: 0,
                grid_done: false,
                total_cells: host.sheets.iter().map(|sheet| sheet.cells.len()).sum(),
                trust_stored: !host.is_dirty(),
                graph: !is_manual(host),
            }),
            export_all: false,
            pending: Vec::new(),
            opening: false,
            clock_pending: reads_clock(host),
        }
    }

    /// Give every formula that reads `NOW` or `TODAY`, directly, through a name or through a cell that does,
    /// today's value, on the engine that is already built (no second build). Nothing is marked dirty, so an
    /// unedited save still returns the original bytes. Does nothing while the engine is still being built, or
    /// when uncalculated edits wait (manual calculation): returns whether any value was calculated.
    pub fn settle_clock(&mut self, host: &mut XlsxHost) -> bool {
        if !self.clock_pending || self.warming.is_some() || !self.pending.is_empty() {
            return false;
        }
        self.clock_pending = false;
        // Manual calculation: nothing is recalculated until the user asks (Excel does not on open either).
        if !self.enabled || !self.dirty.is_empty() || is_manual(host) {
            return false;
        }
        self.calculate_on_open(host);
        true
    }

    /// Build for about `budget` more, then yield. The host must not change in between; the
    /// first edit calls [`Self::finish_warm`] before it touches the host.
    pub fn warm_step(&mut self, host: &XlsxHost, budget: Duration) -> WarmProgress {
        let Some(mut warming) = self.warming.take() else {
            return WarmProgress::Ready;
        };
        let deadline_ms = crate::clock::now_ms() + budget.as_secs_f64() * 1000.0;
        let sheets = &host.sheets;
        while warming.sheet < sheets.len() {
            let cells = &sheets[warming.sheet].cells;
            while warming.cell < cells.len() {
                self.engine
                    .seed_cell(warming.sheet as u32, &cells[warming.cell]);
                warming.cell += 1;
                warming.seeded += 1;
                if warming.seeded.is_multiple_of(4096) && crate::clock::now_ms() >= deadline_ms {
                    let percent = warming.percent(&self.engine);
                    self.warming = Some(warming);
                    return WarmProgress::Working(percent);
                }
            }
            warming.sheet += 1;
            warming.cell = 0;
        }
        if !warming.grid_done {
            self.engine.finish_seeding(warming.trust_stored);
            warming.grid_done = true;
        }
        if warming.graph {
            let remaining = || deadline_ms - crate::clock::now_ms();
            if !self.engine.prepare(Some(&remaining)) {
                let percent = warming.percent(&self.engine);
                self.warming = Some(warming);
                return WarmProgress::Working(percent);
            }
        }
        WarmProgress::Ready
    }

    /// Complete a build in progress now. Returns whether the engine was still being built.
    pub fn finish_warm(&mut self, host: &XlsxHost) -> bool {
        let was = self.warming.is_some();
        while self.warm_step(host, Duration::from_secs(3600)) != WarmProgress::Ready {}
        was
    }

    /// Whether edits taken during the build are waiting for it.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Every formula value in the host is what the engine calculated from the cells as they are now:
    /// calculation is on, the build is done, no edit waits for it, and manual mode holds no
    /// uncalculated change. Formulas the host marked stale (for the save's `calcPr`) are then
    /// current, so the grid has nothing to flag.
    pub fn values_current(&self) -> bool {
        self.enabled
            && self.warming.is_none()
            && self.pending.is_empty()
            && self.dirty.is_empty()
            && !self.stale_graph
    }

    /// [`Self::values_current`], and no formula still holds a value from the file that opening was to
    /// recalculate: a step that begins now can keep every stored result.
    pub fn results_current(&self) -> bool {
        self.values_current() && !self.clock_pending
    }

    /// Whether the engine is still being built.
    /// See [`CalcEngine::goal_seek`].
    pub(crate) fn goal_seek(
        &mut self,
        sheet: u32,
        goal: CellAddress,
        target: f64,
        input: CellAddress,
    ) -> Option<crate::formula::goal_seek::Found> {
        self.engine.prepare(None);
        self.engine.goal_seek(sheet, goal, target, input)
    }

    pub fn is_warming(&self) -> bool {
        self.warming.is_some()
    }

    /// Take an edit step without waiting for the build. The cells it touched are calculated once
    /// the build is done ([`Self::take_pending`]); until then the host holds the new values and
    /// the formulas that read them hold their old ones. Returns false when the step cannot be
    /// deferred (it touches more cells than can be listed): the caller recalculates as usual.
    pub fn defer_step(&mut self, step: &EditorStep) -> Option<Vec<CellPos>> {
        if self.warming.is_none() || step.structural {
            return None;
        }
        let cells = touched_cells(step)?;
        self.pending.extend(cells.iter().copied());
        Some(cells)
    }

    /// A formula typed during the build shows its own result when that is known without the
    /// engine: every cell it reads is a plain host value no queued edit has touched. Otherwise
    /// it keeps showing what it showed until the build is done.
    pub fn show_lone_results(&self, host: &mut XlsxHost, cells: &[CellPos]) {
        let meta = book_meta(host);
        let queued: std::collections::BTreeSet<(u32, u32, u32)> = self
            .pending
            .iter()
            .map(|cell| (cell.sheet, cell.row, cell.col))
            .collect();
        for at in cells {
            let Some(grid) = host.sheets.get_mut(at.sheet as usize) else {
                continue;
            };
            grid.ensure_cell_pos();
            let Some(found) = grid.find_cell_pos(at.row, at.col) else {
                continue;
            };
            let cell = grid.cells[found].clone();
            if cell.formula.is_none() {
                continue;
            }
            let value = lone_formula_value(
                || meta.clone(),
                at.sheet,
                &cell,
                |sheet, range| {
                    let cells = (range.end.row - range.start.row + 1) as u64
                        * (range.end.col - range.start.col + 1) as u64;
                    if cells > LONE_MAX_CELLS {
                        return None;
                    }
                    let grid = host.sheets.get_mut(sheet as usize)?;
                    grid.ensure_cell_pos();
                    let mut found = Vec::new();
                    for row in range.start.row..=range.end.row {
                        for col in range.start.col..=range.end.col {
                            let Some(i) = grid.find_cell_pos(row, col) else {
                                continue;
                            };
                            let held = &grid.cells[i];
                            if held.formula.is_some() || queued.contains(&(sheet, row, col)) {
                                return None;
                            }
                            found.push(held.clone());
                        }
                    }
                    Some(found)
                },
            );
            if let Some(value) = value {
                if let Some(grid) = host.sheets.get_mut(at.sheet as usize) {
                    if let Some(i) = grid.find_cell_pos(at.row, at.col) {
                        grid.cells[i].value = value;
                    }
                }
            }
        }
    }

    /// The edits deferred during the build, each cell once, in the order first edited.
    pub fn take_pending(&mut self) -> Vec<CellPos> {
        let mut seen = std::collections::BTreeSet::new();
        std::mem::take(&mut self.pending)
            .into_iter()
            .filter(|cell| seen.insert((cell.sheet, cell.row, cell.col)))
            .collect()
    }

    /// A build begun from a host that has changed since cannot be completed from it: the
    /// first recalculation rebuilds the engine instead.
    fn settle(&mut self, host: &XlsxHost) {
        if self.warming.is_none() {
            return;
        }
        if host.is_dirty() {
            self.warming = None;
            self.pending.clear();
            self.stale_graph = true;
        } else {
            // Undone back to the workbook the build began from: nothing is left to calculate.
            self.pending.clear();
            self.finish_warm(host);
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Recalculates after an applied, undone, or redone step.
    pub fn after_step(&mut self, host: &mut XlsxHost, step: &EditorStep, mode: StepMode) {
        self.settle(host);
        if !self.enabled {
            self.engine.discard_preparation();
            return;
        }
        // Excel does not recalculate for a format, a column width or the zoom either. Bold on a whole column
        // used to rebuild and recalculate the whole workbook: seconds on a large one.
        if step.values_unchanged {
            return;
        }
        if step.layout_only && !self.stale_graph && !is_manual(host) {
            self.warming = None;
            for (index, sheet) in host.sheets.iter().enumerate() {
                let hidden = sheet
                    .row_info
                    .iter()
                    .filter(|(_, info)| info.hidden == Some(true))
                    .map(|(row, _)| *row)
                    .collect();
                let filtered = filtered_rows_of(host, index);
                self.engine
                    .recalculate_hidden_rows(index as u32, hidden, filtered);
            }
            self.finish(host);
            return;
        }
        if step.calculated_before
            && !self.stale_graph
            && !is_manual(host)
            && host.workbook.iterate.is_none()
        {
            let restored_whole = std::mem::take(&mut host.restored_whole);
            match (mode, &step.hint) {
                // Every cell is back as it was when the step began, when every value was current: keep them
                // and recalculate only the volatile formulas (an undone row insert recalculated all of them).
                (StepMode::Undo, hint) if restored_whole => {
                    // Undoing an insert deletes the lines it added; undoing a delete inserts them again.
                    let shift = hint.as_ref().and_then(|hint| line_shift(hint, true));
                    self.reloaded(host, &[], &|_| false, shift);
                    return;
                }
                // Cells moved with their values: only formulas that read the inserted or deleted lines, or
                // that report where a cell is, can have another result.
                (StepMode::Apply | StepMode::Redo, Some(CalcHint::Shift { .. })) => {
                    let hint = step.hint.clone().expect("matched");
                    let areas = shift_areas(&hint);
                    let shift = line_shift(&hint, false);
                    self.reloaded(host, &areas, &reads_position, shift);
                    return;
                }
                _ => {}
            }
        }
        if step.tables && !step.structural && !self.stale_graph {
            match touched_cells(step) {
                Some(cells) if !is_manual(host) => return self.tables_changed(host, cells),
                _ => self.stale_graph = true,
            }
        }
        let structural = step.structural;
        let hint = if structural {
            hint_for(step, mode)
        } else {
            None
        };
        if is_manual(host) {
            if hint.is_some() && !self.stale_graph && self.dirty.is_empty() {
                self.follow(host);
                return;
            }
            self.engine.discard_preparation();
            if structural {
                self.stale_graph = true;
            } else if let Some(cells) = touched_cells(step) {
                self.dirty.extend(cells);
            } else {
                self.stale_graph = true;
            }
            return;
        }
        if hint.is_some() && !self.stale_graph {
            self.follow(host);
            let cells = touched_cells(step).unwrap_or_default();
            self.engine.recalculate_from(&cells);
            self.finish(host);
            return;
        }
        if self.stale_graph || structural || touched_cells(step).is_none() {
            self.full(host);
            return;
        }
        let cells = touched_cells(step).unwrap_or_default();
        self.incremental(host, &cells);
    }

    /// Recalculates after a change applied outside the history.
    pub fn after_external(&mut self, host: &mut XlsxHost, structural: bool, cells: &[CellPos]) {
        self.settle(host);
        if !self.enabled || is_manual(host) {
            self.engine.discard_preparation();
            if !self.enabled {
                return;
            }
            if structural {
                self.stale_graph = true;
            } else {
                self.dirty.extend(cells.iter().copied());
            }
            return;
        }
        if self.stale_graph || structural {
            self.full(host);
        } else {
            self.incremental(host, cells);
        }
    }

    /// Builds the dependency graph ahead of the first edit.
    pub fn prepare(&mut self, host: &XlsxHost) -> bool {
        self.settle(host);
        if !self.enabled || is_manual(host) || self.stale_graph {
            return true;
        }
        self.engine.prepare(None)
    }

    /// Before a structural edit: finish a graph being prepared while it still matches.
    pub fn before_structural(&mut self, host: &XlsxHost) {
        if !self.enabled || is_manual(host) || self.stale_graph {
            return;
        }
        let _ = self.prepare(host);
    }

    /// Rebuilds the dependency graph and recalculates every formula.
    pub fn full(&mut self, host: &mut XlsxHost) {
        self.warming = None;
        self.pending.clear();
        self.stale_graph = false;
        self.dirty.clear();
        self.reload(host);
        self.engine.invalidate();
        self.engine.recalculate_all();
        self.finish(host);
    }

    /// Compute formula values on open (#680): every formula when the workbook asks for
    /// `fullCalcOnLoad`, otherwise only formulas without a cached value. Writes results
    /// into the host without marking anything dirty, so an unedited save still returns
    /// the original bytes (#68).
    pub fn calculate_on_open(&mut self, host: &mut XlsxHost) {
        self.settle(host);
        if !self.enabled {
            return;
        }
        self.opening = true;
        if host.workbook.full_calc_on_load == Some(true) {
            self.full(host);
        } else {
            self.stale_graph = false;
            self.dirty.clear();
            self.engine.recalculate_unvalued();
            self.finish(host);
        }
        self.opening = false;
    }

    /// Calculate Now (F9): dirty cells since the last calculation and every volatile formula, or
    /// everything when `full`.
    pub fn now(&mut self, host: &mut XlsxHost, full: bool) {
        self.settle(host);
        if !self.enabled {
            return;
        }
        if full
            || self.stale_graph
            || self.calculated.as_deref() != Some(settings_of(host).as_str())
        {
            self.full(host);
            return;
        }
        let changed = std::mem::take(&mut self.dirty);
        for cell in &changed {
            sync_host_cell(&mut self.engine, host, *cell);
        }
        // Volatile formulas (`NOW`, `TODAY`) recalculate on every calculation, even with nothing dirty.
        self.engine.recalculate_from(&changed);
        self.finish(host);
    }

    /// Recalculates one sheet's formulas and their dependents.
    pub fn sheet(&mut self, host: &mut XlsxHost, sheet: u32) -> Result<(), String> {
        self.settle(host);
        if host.sheets.get(sheet as usize).is_none() {
            return Err(format!("No sheet at index {sheet}"));
        }
        if self.stale_graph {
            self.full(host);
            return Ok(());
        }
        let mut cells = Vec::new();
        if let Some(grid) = host.sheets.get(sheet as usize) {
            for cell in &grid.cells {
                if cell.formula.is_some() {
                    cells.push(CellPos {
                        sheet,
                        row: cell.row,
                        col: cell.col,
                    });
                }
            }
        }
        if !cells.is_empty() {
            self.incremental(host, &cells);
        }
        Ok(())
    }

    /// Shift/rename cannot move the Rust graph. Reload and invalidate instead.
    fn follow(&mut self, host: &mut XlsxHost) {
        self.warming = None;
        self.reload(host);
        self.engine.invalidate();
    }

    /// Recalculates after a step that changed `cells` and a sheet's tables: the formulas that name a table are read
    /// again with the tables as they are now, and everything else keeps its place in the graph.
    fn tables_changed(&mut self, host: &mut XlsxHost, mut cells: Vec<CellPos>) {
        let tables = host.sheets.iter().map(table_seeds).collect();
        cells.extend(self.engine.set_tables(tables));
        self.incremental(host, &cells);
    }

    fn incremental(&mut self, host: &mut XlsxHost, cells: &[CellPos]) {
        for cell in cells {
            sync_host_cell(&mut self.engine, host, *cell);
        }
        if cells.is_empty() {
            self.calculated = Some(settings_of(host));
            return;
        }
        self.engine.recalculate_from(cells);
        self.finish(host);
    }

    /// Reload the engine from the host and keep its stored values (see `CalcEngine::recalculate_reloaded`);
    /// a workbook with array formulas or spills is recalculated in full.
    fn reloaded(
        &mut self,
        host: &mut XlsxHost,
        areas: &[(u32, CellRange)],
        touched: &dyn Fn(&str) -> bool,
        shift: Option<LineShift>,
    ) {
        self.warming = None;
        match shift {
            Some(shift) => self.engine.replace_book_shifted(book_seed(host), shift),
            None => self.reload(host),
        }
        let arrays = host.sheets.iter().any(|sheet| {
            sheet
                .cells
                .iter()
                .any(|cell| cell.array_range().is_some() || cell.spill_anchor().is_some())
        });
        if arrays {
            self.engine.recalculate_all();
        } else {
            self.engine.recalculate_reloaded(areas, touched);
        }
        self.finish(host);
    }

    fn reload(&mut self, host: &XlsxHost) {
        self.engine.replace_book(book_seed(host));
    }

    fn finish(&mut self, host: &mut XlsxHost) {
        // Only what the recalculation changed is copied back, except where the engine and the host
        // were seeded apart (see `export_all`).
        let changed = self.engine.take_changed();
        if self.export_all {
            self.export_all = false;
            write_results(host, &self.engine.export_calculated(), !self.opening);
        } else {
            write_results(host, &changed, !self.opening);
        }
        for warning in self.engine.warnings() {
            if !host.workbook.warnings.iter().any(|have| have == warning) {
                host.workbook.warnings.push(warning.clone());
            }
        }
        self.stale_graph = false;
        self.dirty.clear();
        self.calculated = Some(settings_of(host));
        // Every calculation recalculates the volatile formulas, so the saved clock values are gone.
        self.clock_pending = false;
    }
}

/// What the engine must follow; `None` when undoing a shift (the graph no longer has those refs).
fn hint_for(step: &EditorStep, mode: StepMode) -> Option<CalcHint> {
    let hint = step.hint.as_ref()?;
    match hint {
        CalcHint::Rename { from, to } => {
            if mode == StepMode::Undo {
                Some(CalcHint::Rename {
                    from: to.clone(),
                    to: from.clone(),
                })
            } else {
                Some(hint.clone())
            }
        }
        CalcHint::Shift { .. } => {
            if mode == StepMode::Undo {
                None
            } else {
                Some(hint.clone())
            }
        }
    }
}

/// `hint` as the engine's [`LineShift`], or the shift that undoes it when `undo`.
fn line_shift(hint: &CalcHint, undo: bool) -> Option<LineShift> {
    let CalcHint::Shift {
        sheet,
        axis,
        at,
        count,
    } = hint
    else {
        return None;
    };
    Some(LineShift {
        sheet: *sheet,
        rows: *axis == ShiftAxis::Row,
        at: *at,
        count: if undo { -*count } else { *count },
        restored: undo && *count < 0,
    })
}

/// The lines a shift inserted, or the lines either side of the ones it deleted: a range that met the change
/// meets these afterwards (a range that ended on a deleted row now ends on the row above it).
fn shift_areas(hint: &CalcHint) -> Vec<(u32, CellRange)> {
    let CalcHint::Shift {
        sheet,
        axis,
        at,
        count,
    } = hint
    else {
        return Vec::new();
    };
    let (first, last) = if *count > 0 {
        (*at, at.saturating_add(*count as u32 - 1))
    } else {
        (at.saturating_sub(1), *at)
    };
    let range = match axis {
        ShiftAxis::Row => CellRange {
            start: CellAddress { row: first, col: 0 },
            end: CellAddress {
                row: last,
                col: crate::address::MAX_COL,
            },
        },
        ShiftAxis::Col => CellRange {
            start: CellAddress { row: 0, col: first },
            end: CellAddress {
                row: crate::address::MAX_ROW,
                col: last,
            },
        },
    };
    vec![(*sheet, range)]
}

/// A formula whose result depends on where a cell is, or that lost a reference: moving cells can change it
/// without changing anything it reads.
fn reads_position(formula: &str) -> bool {
    // Asked of every formula after an inserted row, so without a copy of each one in capitals.
    let text = formula.as_bytes();
    [
        "ROW",
        "COLUMN",
        "CELL(",
        "ADDRESS(",
        "FORMULATEXT(",
        "#REF!",
    ]
    .iter()
    .any(|needle| {
        let needle = needle.as_bytes();
        text.windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
    })
}

fn is_manual(host: &XlsxHost) -> bool {
    host.workbook.calc_mode.as_deref() == Some("manual")
}

/// Whether opening `host` should compute formulas before first paint (#680): the
/// workbook asks for `fullCalcOnLoad`, a formula cell has no cached value, or a formula
/// reads the clock (`NOW`, `TODAY`), whose cached value is as old as the file. This only decides
/// whether to calculate; which cells take a new value is the engine's dependency graph.
pub fn needs_open_calc(host: &XlsxHost) -> bool {
    needs_open_calc_with(host, true)
}

/// [`needs_open_calc`] without the clock: what must be calculated before the first paint. A formula that
/// only reads the clock keeps its cached value until [`SessionCalculator::settle_clock`] has it settled (the
/// background build of the engine does that once it is done).
pub(super) fn needs_open_calc_before_paint(host: &XlsxHost) -> bool {
    needs_open_calc_with(host, false)
}

fn needs_open_calc_with(host: &XlsxHost, clock: bool) -> bool {
    if host.workbook.full_calc_on_load == Some(true) {
        return true;
    }
    if clock && reads_clock(host) {
        return true;
    }
    host.sheets.iter().any(|sheet| {
        sheet
            .cells
            .iter()
            .any(|cell| cell.formula.is_some() && matches!(cell.value, DumpCellValue::Null))
    })
}

/// Whether a formula in `host`, or a defined name a formula may use, calls `NOW` or `TODAY`. Only decides
/// whether to calculate; which cells take a new value is the engine's dependency graph.
fn reads_clock(host: &XlsxHost) -> bool {
    // A name that reads the clock reaches the cells that use it, so any formula may need the calculation.
    let name_reads_clock = host
        .workbook
        .defined_names
        .iter()
        .any(|name| crate::formula::formula_reads_clock(&name.formula));
    host.sheets.iter().any(|sheet| {
        sheet.cells.iter().any(|cell| {
            cell.formula.as_deref().is_some_and(|formula| {
                name_reads_clock || crate::formula::formula_reads_clock(formula)
            })
        })
    })
}

/// Iteration settings and the 1904 date system. A change recalculates everything.
fn settings_of(host: &XlsxHost) -> String {
    let iter = match host.workbook.iterate {
        Some((count, delta)) => format!("{count}:{delta}"),
        None => String::new(),
    };
    format!("{iter}|{}", host.workbook.date1904)
}

/// Cells a non-structural step covers. `None` when the ranges are too large to list.
fn touched_cells(step: &EditorStep) -> Option<Vec<CellPos>> {
    let sheet = step.sheet.unwrap_or(0);
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for range in &step.ranges {
        if let Some((row, col)) = parse_rc(range) {
            if seen.insert((sheet, row, col)) {
                out.push(CellPos { sheet, row, col });
            }
            continue;
        }
        let parsed = crate::address::parse_range(range)?;
        let rows = u64::from(parsed.end.row - parsed.start.row) + 1;
        let cols = u64::from(parsed.end.col - parsed.start.col) + 1;
        if rows.saturating_mul(cols) > 4096 {
            return None;
        }
        for row in parsed.start.row..=parsed.end.row {
            for col in parsed.start.col..=parsed.end.col {
                if seen.insert((sheet, row, col)) {
                    out.push(CellPos { sheet, row, col });
                }
            }
        }
    }
    Some(out)
}

/// `R{row}C{col}` as recorded by the xlsx cell-edit scope (zero-based).
fn parse_rc(text: &str) -> Option<(u32, u32)> {
    let rest = text.strip_prefix('R')?;
    let (row, col) = rest.split_once('C')?;
    if row.is_empty() || col.is_empty() || !row.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if !col.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((row.parse().ok()?, col.parse().ok()?))
}

/// The hidden rows of sheet `index` that its AutoFilter hid.
fn filtered_rows_of(host: &XlsxHost, index: usize) -> std::collections::BTreeSet<u32> {
    crate::edit::filter::filtered_rows(
        &host.workbook,
        &host.sheets[index],
        index,
        Some(crate::view::sheets_ref::AllSheetsRef::Dense(&host.sheets)),
    )
}

/// The sheet's tables as the engine resolves structured references with them.
fn table_seeds(sheet: &crate::model::ActiveWorksheet) -> Vec<CalcTableSeed> {
    crate::table::live_tables(sheet)
        .map(|t| CalcTableSeed {
            name: t.name.clone(),
            display_name: t.display_name.clone(),
            range: t.range.clone(),
            header_row: t.header_row,
            totals_row: t.totals_row,
            columns: t.columns.clone(),
        })
        .collect()
}

/// Everything of the workbook the engine needs apart from its cells, which
/// [`SessionCalculator::warm_step`] copies in slices.
fn book_meta(host: &XlsxHost) -> CalcBookSeed {
    CalcBookSeed {
        sheet_names: host.sheets.iter().map(|sheet| sheet.name.clone()).collect(),
        date1904: host.workbook.date1904,
        iterate: host.workbook.iterate,
        defined: host
            .workbook
            .defined_names
            .iter()
            .map(|name| (name.name.clone(), name.formula.clone(), name.local_sheet))
            .collect(),
        sheets: host
            .sheets
            .iter()
            .enumerate()
            .map(|(index, sheet)| CalcSheetSeed {
                merges: sheet.merges.clone(),
                hidden_rows: sheet
                    .row_info
                    .iter()
                    .filter(|(_, info)| info.hidden == Some(true))
                    .map(|(row, _)| *row)
                    .collect(),
                filtered_rows: filtered_rows_of(host, index).into_iter().collect(),
                tables: table_seeds(sheet),
                data_tables: sheet.data_tables.clone(),
                cells: Vec::new(),
            })
            .collect(),
    }
}

/// A calc engine with the dependency graph of the live workbook built and nothing calculated, for Go To Special's
/// Precedents and Dependents (#1060). Built on demand from the host, so it never trails an edit.
pub fn link_graph(host: &XlsxHost) -> CalcEngine {
    let mut engine = CalcEngine::from_book(book_meta(host));
    for (index, sheet) in host.sheets.iter().enumerate() {
        for cell in &sheet.cells {
            engine.seed_cell(index as u32, cell);
        }
    }
    engine.finish_seeding(true);
    engine.prepare(None);
    engine
}

/// Evaluate Formula for the formula at `at`, on a copy of the workbook as it is now. `None` for a cell without a formula.
pub fn evaluation(
    host: &XlsxHost,
    sheet: u32,
    at: CellAddress,
) -> Option<crate::formula::evaluate::Evaluation> {
    let grid = host.sheets.get(sheet as usize)?;
    let formula = grid.cells[grid.find_cell_pos(at.row, at.col)?]
        .formula
        .clone()?;
    crate::formula::evaluate::Evaluation::new(
        link_graph(host),
        host.sheets.iter().map(|s| s.name.clone()).collect(),
        host.workbook.defined_names.clone(),
        sheet,
        at,
        &formula,
    )
}

/// Every formula's value from a recalculation of the whole workbook as it is now, for tests to check a
/// targeted recalculation against.
#[cfg(test)]
pub(crate) fn full_formula_values(host: &XlsxHost) -> Vec<((u32, u32, u32), DumpCellValue)> {
    let mut engine = CalcEngine::from_book(book_seed(host));
    engine.recalculate_all();
    engine
        .export_calculated()
        .into_iter()
        .filter(|cell| cell.has_formula)
        .map(|cell| ((cell.sheet, cell.row, cell.col), cell.value))
        .collect()
}

fn book_seed(host: &XlsxHost) -> CalcBookSeed {
    let mut seed = book_meta(host);
    for (sheet, grid) in seed.sheets.iter_mut().zip(&host.sheets) {
        sheet.cells = grid
            .cells
            .iter()
            .map(|cell| CalcCellSeed {
                row: cell.row,
                col: cell.col,
                value: cell.value.clone(),
                formula: cell.formula.clone(),
                spill_anchor: cell.spill_anchor().cloned(),
                legacy: cell.legacy_formula() == Some(true) && cell.array_range().is_none(),
                array_range: cell.array_range().cloned(),
            })
            .collect();
    }
    seed
}

fn sync_host_cell(engine: &mut CalcEngine, host: &mut XlsxHost, pos: CellPos) {
    let Some(sheet) = host.sheets.get_mut(pos.sheet as usize) else {
        return;
    };
    // The position index, not a scan: a commit deep in a 100,000-row sheet must not walk the rows above it.
    sheet.ensure_cell_pos();
    let found = sheet
        .find_cell_pos(pos.row, pos.col)
        .map(|at| &sheet.cells[at]);
    let input = match found {
        Some(cell) => CalcCellSeed {
            row: pos.row,
            col: pos.col,
            value: cell.value.clone(),
            formula: cell.formula.clone(),
            spill_anchor: cell.spill_anchor().cloned(),
            legacy: cell.legacy_formula() == Some(true) && cell.array_range().is_none(),
            array_range: cell.array_range().cloned(),
        },
        None => CalcCellSeed {
            row: pos.row,
            col: pos.col,
            value: DumpCellValue::Null,
            formula: None,
            spill_anchor: None,
            legacy: false,
            array_range: None,
        },
    };
    engine.sync_input(pos.sheet, input);
}

fn write_results(host: &mut XlsxHost, cells: &[CalculatedCell], record: bool) {
    for cell in cells {
        let Some(sheet) = host.sheets.get_mut(cell.sheet as usize) else {
            continue;
        };
        // One index lookup per cell: the linear `cells.iter_mut().find` this replaces made every
        // commit O(formula cells x cells) (minutes on the 100,000 x 20 sheet).
        sheet.ensure_cell_pos();
        let mut changed = false;
        if cell.has_formula {
            if let Some(i) = sheet.find_cell_pos(cell.row, cell.col) {
                if sheet.cells[i].value != cell.value {
                    sheet.cells[i].value = cell.value.clone();
                    changed = true;
                }
            }
        } else if cell.data_table {
            // A data table result (#1451): a value, kept on the cell that holds it or a new one.
            if let Some(i) = sheet.find_cell_pos(cell.row, cell.col) {
                if sheet.cells[i].value != cell.value {
                    sheet.cells[i].value = cell.value.clone();
                    changed = true;
                }
            } else {
                changed = true;
                sheet.push_cell(DumpCell::plain(cell.row, cell.col, cell.value.clone()));
            }
        } else if cell.spill_anchor.is_some() {
            if let Some(i) = sheet.find_cell_pos(cell.row, cell.col) {
                let existing = &mut sheet.cells[i];
                changed = existing.value != cell.value
                    || existing.formula.is_some()
                    || existing.spill_anchor() != cell.spill_anchor.as_ref();
                existing.value = cell.value.clone();
                existing.formula = None;
                existing.set_spill_anchor(cell.spill_anchor);
            } else {
                changed = true;
                sheet.push_cell(DumpCell {
                    row: cell.row,
                    col: cell.col,
                    value: cell.value.clone(),
                    type_tag: None,
                    formula: None,
                    style_id: None,
                    ext: cell.spill_anchor.map(|a| {
                        Box::new(crate::model::DumpCellExt {
                            spill_anchor: Some(a),
                            ..Default::default()
                        })
                    }),
                });
            }
        }
        // A save patches these cached values into worksheet parts no edit rewrote (#1077).
        if changed && record {
            host.note_recalculated(cell.sheet, cell.row, cell.col);
        }
    }
}

/// Formula cells in sheet/row/col order, for the editor-recalc differential.
pub fn formula_cells_json(host: &XlsxHost) -> Value {
    let mut cells = Vec::new();
    for (sheet_index, sheet) in host.sheets.iter().enumerate() {
        for cell in &sheet.cells {
            let Some(formula) = &cell.formula else {
                continue;
            };
            // Match TS model numbers (JSON numbers), not gate `__NUM__:` encoding.
            let v = match &cell.value {
                crate::model::DumpCellValue::Number(n) => crate::model::js_num(*n),
                crate::model::DumpCellValue::NumberRaw(s) => s
                    .parse::<f64>()
                    .map(crate::model::js_num)
                    .unwrap_or_else(|_| cell.value.to_json()),
                other => other.to_json(),
            };
            cells.push(json!({
                "sheet": sheet_index,
                "row": cell.row,
                "col": cell.col,
                "f": formula,
                "v": v,
            }));
        }
    }
    cells.sort_by(|a, b| {
        let key = |value: &Value| {
            (
                value.get("sheet").and_then(|v| v.as_u64()).unwrap_or(0),
                value.get("row").and_then(|v| v.as_u64()).unwrap_or(0),
                value.get("col").and_then(|v| v.as_u64()).unwrap_or(0),
            )
        };
        key(a).cmp(&key(b))
    });
    Value::Array(cells)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::cells::write_input;
    use std::fs;
    use std::path::PathBuf;

    fn fixture() -> Vec<u8> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        fs::read(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
    }

    fn openpyxl_fixture() -> Vec<u8> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/agent-generated/openpyxl.xlsx");
        fs::read(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
    }

    fn cell_value(host: &XlsxHost, row: u32, col: u32) -> DumpCellValue {
        host.sheets[0]
            .cells
            .iter()
            .find(|cell| cell.row == row && cell.col == col)
            .map(|cell| cell.value.clone())
            .unwrap_or(DumpCellValue::Null)
    }

    #[test]
    fn catches_manual_mode_leaving_a_typed_formula_null_until_calculate_now() {
        // Catches: manual calculation publishing a formula result on the edit instead of waiting for Calculate Now.
        let bytes = fixture();
        let mut host = XlsxHost::open(&bytes).expect("open");
        host.workbook.calc_mode = Some("manual".to_owned());
        let mut calc = SessionCalculator::open(&bytes, true).expect("calc");
        write_input(&mut host, 0, 0, 2, "=1+2").expect("formula");
        calc.after_step(
            &mut host,
            &EditorStep {
                structural: false,
                sheet: Some(0),
                ranges: vec!["R0C2".to_owned()],
                hint: None,
                values_unchanged: false,
                layout_only: false,
                tables: false,
                calculated_before: false,
            },
            StepMode::Apply,
        );
        assert!(
            matches!(cell_value(&host, 0, 2), DumpCellValue::Null),
            "manual mode must not fill the formula value"
        );
        calc.now(&mut host, false);
        assert!(
            matches!(cell_value(&host, 0, 2), DumpCellValue::Number(n) if n == 3.0),
            "Calculate Now must publish =1+2 as 3, got {:?}",
            cell_value(&host, 0, 2)
        );
    }

    #[test]
    fn catches_open_calc_filling_formula_without_cached_value_without_dirtying() {
        // Catches: formulas without a cached value (openpyxl output, fullCalcOnLoad) opening blank (#680).
        let bytes = openpyxl_fixture();
        let mut host = XlsxHost::open(&bytes).expect("open");
        assert!(
            matches!(cell_value(&host, 2, 1), DumpCellValue::Null),
            "precondition: B3 has no cached value"
        );
        assert!(
            needs_open_calc(&host),
            "fixture must trigger open-time calc"
        );
        let mut calc = SessionCalculator::from_host(&host);
        calc.calculate_on_open(&mut host);
        assert!(
            matches!(cell_value(&host, 2, 1), DumpCellValue::Number(n) if n == 42.0),
            "B3 must compute SUM(B2:B2) to 42 on open, got {:?}",
            cell_value(&host, 2, 1)
        );
        assert!(
            !host.is_dirty(),
            "open-time calc must not mark the host dirty (unedited save stays lossless, #68)"
        );
    }

    #[test]
    fn catches_open_calc_without_full_calc_on_load_filling_only_unvalued() {
        // Catches: open-time calc without fullCalcOnLoad recomputing valued formulas (#680).
        let bytes = openpyxl_fixture();
        let mut host = XlsxHost::open(&bytes).expect("open");
        // Same formulas, no fullCalcOnLoad: only the unvalued leg may run.
        host.workbook.full_calc_on_load = None;
        assert!(
            needs_open_calc(&host),
            "unvalued B3 must still trigger open-time calc"
        );
        let mut calc = SessionCalculator::from_host(&host);
        calc.calculate_on_open(&mut host);
        assert!(
            matches!(cell_value(&host, 2, 1), DumpCellValue::Number(n) if n == 42.0),
            "B3 must compute SUM(B2:B2) to 42 on open, got {:?}",
            cell_value(&host, 2, 1)
        );
    }
}
