// SPDX-License-Identifier: MIT
//! Mutable xlsx edit host: workbook slice + parsed worksheets (#66).

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use nitro_xml_opc::edit::{EditError, EditHost, EditScope, HostSnapshot};
use serde_json::{json, Map, Value};

use crate::cf::author::{self as cf_author, CfOp};
use crate::model::{
    ActiveWorksheet, AutoFilter, AutoFilterValues, CellAddress, CellRange, ColumnInfo,
    CustomFilter, CustomFilters, DataValidation, DefinedName, DrawingAnchor, DrawingObject,
    DumpCell, DumpCellValue, FilterColumn, FreezePane, HyperlinkInfo, RowInfo, SheetSelection,
    SheetView, SortCondition, SortState, WorkbookSlice,
};
use crate::styles::style_at;
use crate::workbook::{load_workbook_meta, parse_all_worksheets};

use super::autosize::{ROW_PART_PREFIX, SIZES_PART};
use super::marks::{CellMarks, Link};
use super::snap::{
    cell_style_from_snap, nullable_bool, nullable_str, object, opt_bool, opt_f64, opt_str, opt_u32,
    req_f64, req_str, rich_text_from_snap,
};

/// One row or column insert/delete, recorded so save can move carried `sqref` markup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxisShiftRecord {
    pub sheet: u32,
    /// True when the shift is along rows.
    pub row: bool,
    pub at: u32,
    /// Positive inserts, negative deletes.
    pub count: i32,
    /// Insert / Delete Cells (#728): only the cells whose position across the axis lies in this inclusive span move.
    /// `None` for a whole row or column.
    pub band: Option<(u32, u32)>,
    /// A cut and paste (#1190): the block that moved and where it went. The fields above are then unused.
    pub rect: Option<super::move_cells::MoveRect>,
}

/// A paste of copied cells onto another sheet (#778): the conditional formats over the copied block were copied with
/// it. Save replays it over the carried markup, in order with the shifts (`at` is how many of them came before it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CfCopyRecord {
    pub at: u32,
    /// The block (`r0..c1`), the sheets (`from`, `to`) and the distance it was copied by (`dr`, `dc`).
    pub rect: super::move_cells::MoveRect,
}

/// A sheet's conditional-format model before and after one Insert / Delete Cells (#728). The model is not part of
/// the undo snapshot (only `cf_ops` is), so the snapshot names the entries in force and restore picks the model.
#[derive(Debug, Clone)]
pub struct CfShiftEntry {
    pub sheet_id: u32,
    pub before: Vec<crate::model::ConditionalFormat>,
    pub after: Vec<crate::model::ConditionalFormat>,
}

/// In-memory xlsx document the cell/style command runners mutate.
#[derive(Debug, Clone)]
pub struct XlsxHost {
    pub workbook: WorkbookSlice,
    pub sheets: Vec<ActiveWorksheet>,
    /// Cells written or styled during this session (for differential dumps).
    pub touched: super::marks::CellMarks,
    /// Style-key → index cache for [`super::style_patch::intern_style`].
    pub style_cache: HashMap<String, usize>,
    /// Sheets whose cells, rows, or columns changed since open (or the last undo to clean).
    pub dirty_sheets: BTreeSet<u32>,
    /// The style table changed (a new xf or a number-format patch).
    pub styles_dirty: bool,
    /// Sheet list, names, or order changed.
    pub workbook_dirty: bool,
    /// Every formula cell is stale after a structure edit.
    pub all_formulas_stale: bool,
    /// A filter changed which rows are shown: SUBTOTAL and AGGREGATE formulas stay stale.
    filter_readers_stale: bool,
    /// See [`Self::set_defer_stale`].
    defer_stale: bool,
    /// Value edits were taken while stale marking was deferred and not yet marked.
    stale_deferred: bool,
    /// While set, value edits are collected here and their readers marked in one pass when the
    /// batch ends ([`Self::end_value_batch`]): a pasted block, rather than one table pass per cell.
    value_batch: Option<Vec<(u32, u32, u32)>>,
    /// Stale marking was deferred at some point, so history snapshots taken since may lack marks.
    deferred_marks_ever: bool,
    /// Value edits. Formula cells that read these addresses are stale.
    pub dirty_precedents: super::marks::CellMarks,
    /// Formula cells marked stale, keyed by sheet index.
    pub stale: BTreeMap<u32, BTreeSet<(u32, u32)>>,
    /// Row/column shifts applied since open, in order. Save uses this to move
    /// conditional-format `sqref`s that are still copied from the source part.
    pub axis_shifts: Vec<AxisShiftRecord>,
    /// Pastes of cells with conditional formats onto another sheet, in order (see [`CfCopyRecord`]).
    pub cf_copies: Vec<CfCopyRecord>,
    /// Conditional-format model per sheet id as opened, kept once a sheet is first authored.
    pub cf_base: BTreeMap<u32, Vec<crate::model::ConditionalFormat>>,
    /// Authored conditional-format edits per sheet id, applied over `cf_base` and at save.
    pub cf_ops: BTreeMap<u32, Vec<CfOp>>,
    /// Sheet ids whose data validations were edited this session: save regenerates their `<dataValidations>`.
    pub dv_authored: BTreeSet<u32>,
    /// Sheet ids whose hyperlinks were edited this session: save regenerates their `<hyperlinks>` from the model.
    pub link_authored: BTreeSet<u32>,
    /// Sheet ids whose sparklines changed this session: save writes them from the model (`edit::sparkline_ops`).
    pub spark_authored: BTreeSet<u32>,
    /// Every conditional-format model change a cell shift made, in order (never truncated; see [`CfShiftEntry`]).
    pub cf_shift_log: Vec<CfShiftEntry>,
    /// Indexes into `cf_shift_log` that are currently applied, in order.
    pub cf_shift_applied: Vec<usize>,
    /// The PivotTables each sheet has had this session (`edit::pivots`).
    pub pivot_log: super::pivots::PivotLog,
    /// Tab colours set this session, by sheet id: `Some("RRGGBB")` sets, `None` clears (#684).
    pub tab_color_edits: BTreeMap<u32, Option<String>>,
    /// Sheet renames this session `(old, new)`, in order. Chart parts and carried hyperlinks are
    /// rewritten from the source at save; the list is part of the undo snapshot (#684).
    pub sheet_renames: Vec<(String, String)>,
    /// Tab colours as read from the file (`RRGGBB`, by sheet id): Duplicate inherits them.
    pub tab_color_base: BTreeMap<u32, String>,
    /// Table and autofilter ranges per sheet id (stable across Delete, Insert and Move Sheet), read from the source package (they are copied, not modelled).
    /// A cell shift refuses to move cells under them. See [`super::carried`].
    /// `None` until [`Self::load_carried`] reads them (it re-reads the sheet parts, so it waits for the first cell shift).
    pub carried: Option<BTreeMap<u32, Vec<super::carried::Carried>>>,
    /// Parsed references per formula text, for the stale scan.
    ref_cache: crate::write::RefCache,
    /// What every formula reads, so one edit marks its readers without a scan of every formula.
    /// Anything that rewrites formulas other than [`Self::note_value_edit`] must reset it.
    stale_table: crate::write::StaleTable,
    /// The slicers of the workbook, those of the file and those made here ([`super::slicers`]).
    pub slicers: super::slicers::Slicers,
    /// Charts made by Insert Chart this session (#606); save writes them as chart parts.
    pub charts: Vec<super::chart::InsertedChart>,
    /// The charts the file came with; their text and anchors are in the sheets' drawings.
    pub file_charts: super::file_charts::FileCharts,
    /// Next id for [`Self::charts`]; ids are never reused within a session.
    pub next_chart_id: u32,
    /// The visible scrolling area `(x, y, w, h)` in plane pixels at 100% zoom, set by the shell just before Insert
    /// Chart so a new chart is placed where it can be seen; `None` (no window, as in a script) places it beside its
    /// source. Not part of the document and never saved.
    pub chart_view_px: Option<(i64, i64, i64, i64)>,
    /// Worksheets that left the workbook (Delete Sheet, or an undo of an Insert), whole and by sheet id.
    /// The undo snapshot lists only what the editor models, so a sheet coming back is taken from here:
    /// that keeps its drawing (charts, pictures), sparklines, extensions and every other field.
    pub removed_sheets: BTreeMap<u32, ActiveWorksheet>,
    /// Formula cells (by sheet id) whose value a recalculation changed this session. Save patches
    /// their cached `<v>` into worksheet parts no edit rewrote (#1077).
    pub recalculated: BTreeMap<u32, BTreeSet<(u32, u32)>>,
    /// A whole-workbook snapshot was restored: it can carry values no recalculation of this
    /// session recorded, so every formula and spill cell is a save candidate. The patch skips the
    /// ones whose part already holds the value, so untouched parts stay byte for byte.
    pub recalc_all: bool,
    /// The last snapshot restored was the whole workbook (not cells, settings or charts): after an undo every
    /// cell is as it was when that step began.
    pub restored_whole: bool,
    /// Sheet ids whose Ignore Error list changed this session: save regenerates their `<ignoredErrors>` from the model.
    /// Not an undo step (Excel's is not either), so no snapshot restores or clears it.
    pub ignored_authored: BTreeSet<u32>,
}

/// Loaded charts' XML and anchor by part name, read from a snapshot before a restore mutates.
type LoadedChartsPlan = std::collections::HashMap<String, (String, crate::model::DrawingAnchor)>;

/// Inserted charts, next chart id and (compact snapshot only) dirty sheets, read before a restore mutates.
type ChartsPlan = (
    Vec<super::chart::InsertedChart>,
    u32,
    Option<BTreeSet<u32>>,
    Vec<crate::slicer::Slicer>,
);

/// Conditional-format ops per sheet id with the blocks they produce, resolved before a restore mutates.
type CfOpsPlan = Vec<(u32, Vec<CfOp>, Vec<crate::model::ConditionalFormat>)>;

impl XlsxHost {
    /// Read the table / autofilter ranges from the source package; a cell shift needs them.
    pub fn load_carried(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.carried = Some(super::carried::scan(bytes, &self.sheets)?);
        Ok(())
    }

    /// Load every worksheet so cell edits can address any sheet index.
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        let mut workbook = load_workbook_meta(bytes)?;
        let parsed = parse_all_worksheets(bytes, &workbook)?;
        crate::page_layout::unlift_print_areas(&mut workbook);
        let mut sheets: Vec<ActiveWorksheet> = parsed
            .into_iter()
            .enumerate()
            .map(|(i, ws)| {
                ws.unwrap_or_else(|| {
                    // Chart / non-worksheet stub — empty grid with workbook sheet metadata.
                    let stub = &workbook.sheets[i];
                    ActiveWorksheet {
                        name: stub.name.clone(),
                        sheet_id: stub.sheet_id,
                        state: stub.state,
                        part_name: stub.part_name.clone(),
                        default_row_height: 15.0,
                        default_col_width: None,
                        format: None,
                        view: crate::sheet_props::default_sheet_view(),
                        columns: Vec::new(),
                        merges: Vec::new(),
                        row_info: Default::default(),
                        cell_store: None,
                        cells: Vec::new(),
                        cell_pos: Default::default(),
                        data_validations: Vec::new(),
                        notes: Vec::new(),
                        hyperlinks: Vec::new(),
                        ext_lst: Vec::new(),
                        sparkline_groups: Vec::new(),
                        drawings: Vec::new(),
                        conditional_formats: Vec::new(),
                        auto_filter: None,
                        pivot_tables: Vec::new(),
                        tables: Vec::new(),
                        data_tables: Vec::new(),
                        dimension: None,
                        ignored_errors: Vec::new(),
                        page_layout: Default::default(),
                    }
                })
            })
            .collect();
        let sst = workbook.shared_strings.clone();
        for sheet in &mut sheets {
            sheet.ensure_dump_cells(&sst);
        }
        let file_charts = super::file_charts::FileCharts::of(&sheets);
        let slicers = super::slicers::Slicers::of(&mut sheets);
        Ok(Self {
            workbook,
            sheets,
            touched: Default::default(),
            style_cache: HashMap::new(),
            dirty_sheets: BTreeSet::new(),
            styles_dirty: false,
            workbook_dirty: false,
            all_formulas_stale: false,
            filter_readers_stale: false,
            defer_stale: false,
            stale_deferred: false,
            value_batch: None,
            deferred_marks_ever: false,
            dirty_precedents: Default::default(),
            stale: BTreeMap::new(),
            axis_shifts: Vec::new(),
            cf_copies: Vec::new(),
            cf_base: BTreeMap::new(),
            cf_ops: BTreeMap::new(),
            dv_authored: BTreeSet::new(),
            link_authored: BTreeSet::new(),
            spark_authored: BTreeSet::new(),
            cf_shift_log: Vec::new(),
            cf_shift_applied: Vec::new(),
            pivot_log: Default::default(),
            tab_color_edits: BTreeMap::new(),
            sheet_renames: Vec::new(),
            tab_color_base: BTreeMap::new(),
            carried: None,
            ref_cache: Default::default(),
            stale_table: Default::default(),
            file_charts,
            slicers,
            charts: Vec::new(),
            next_chart_id: 1,
            chart_view_px: None,
            removed_sheets: BTreeMap::new(),
            recalculated: BTreeMap::new(),
            recalc_all: false,
            restored_whole: false,
            ignored_authored: BTreeSet::new(),
        })
    }

    /// Edit host from an already-materialised workbook + worksheets (lazy soft-share path).
    pub fn from_parts(
        mut workbook: WorkbookSlice,
        sheets: Vec<ActiveWorksheet>,
    ) -> Result<Self, String> {
        let mut sheets = sheets;
        for sheet in &mut sheets {
            sheet.ensure_cell_pos();
        }
        crate::page_layout::unlift_print_areas(&mut workbook);
        let file_charts = super::file_charts::FileCharts::of(&sheets);
        let slicers = super::slicers::Slicers::of(&mut sheets);
        Ok(Self {
            workbook,
            sheets,
            touched: Default::default(),
            style_cache: HashMap::new(),
            dirty_sheets: BTreeSet::new(),
            styles_dirty: false,
            workbook_dirty: false,
            all_formulas_stale: false,
            filter_readers_stale: false,
            defer_stale: false,
            stale_deferred: false,
            value_batch: None,
            deferred_marks_ever: false,
            dirty_precedents: Default::default(),
            stale: BTreeMap::new(),
            axis_shifts: Vec::new(),
            cf_copies: Vec::new(),
            cf_base: BTreeMap::new(),
            cf_ops: BTreeMap::new(),
            dv_authored: BTreeSet::new(),
            link_authored: BTreeSet::new(),
            spark_authored: BTreeSet::new(),
            cf_shift_log: Vec::new(),
            cf_shift_applied: Vec::new(),
            pivot_log: Default::default(),
            tab_color_edits: BTreeMap::new(),
            sheet_renames: Vec::new(),
            tab_color_base: BTreeMap::new(),
            carried: None,
            ref_cache: Default::default(),
            stale_table: Default::default(),
            file_charts,
            slicers,
            charts: Vec::new(),
            next_chart_id: 1,
            chart_view_px: None,
            removed_sheets: BTreeMap::new(),
            recalculated: BTreeMap::new(),
            recalc_all: false,
            restored_whole: false,
            ignored_authored: BTreeSet::new(),
        })
    }

    /// A recalculation changed the cached value of the formula cell at `(row, col)` on sheet `index`.
    pub fn note_recalculated(&mut self, index: u32, row: u32, col: u32) {
        if let Some(sheet) = self.sheets.get(index as usize) {
            self.recalculated
                .entry(sheet.sheet_id)
                .or_default()
                .insert((row, col));
        }
    }

    /// Cells of the sheet at `index` whose cached value a save must check against the part it
    /// keeps; `None` when there are none.
    pub fn recalc_candidates(
        &self,
        index: usize,
    ) -> Option<std::borrow::Cow<'_, BTreeSet<(u32, u32)>>> {
        let sheet = self.sheets.get(index)?;
        if self.recalc_all {
            let all: BTreeSet<(u32, u32)> = sheet
                .cells
                .iter()
                .filter(|c| c.formula.is_some() || c.spill_anchor().is_some())
                .map(|c| (c.row, c.col))
                .collect();
            return if all.is_empty() {
                None
            } else {
                Some(std::borrow::Cow::Owned(all))
            };
        }
        self.recalculated
            .get(&sheet.sheet_id)
            .filter(|w| !w.is_empty())
            .map(std::borrow::Cow::Borrowed)
    }

    pub fn mark_touched(&mut self, sheet: u32, row: u32, col: u32) {
        self.touched.insert((sheet, row, col));
    }

    /// A sheet's cells were edited (a value, a format, a structure change) since the workbook was opened or
    /// last returned to its opened state: chart caches built from the file may no longer match the cells.
    pub fn cells_edited(&self) -> bool {
        !self.dirty_sheets.is_empty()
    }

    /// True when a save must rewrite modeled parts instead of returning the original bytes.
    pub fn is_dirty(&self) -> bool {
        self.styles_dirty
            || self.workbook_dirty
            || self.all_formulas_stale
            || !self.dirty_sheets.is_empty()
            || !self.ignored_authored.is_empty()
    }

    /// Record a value edit and recompute which formula cells read it.
    pub fn note_value_edit(&mut self, sheet: u32, row: u32, col: u32) {
        self.dirty_sheets.insert(sheet);
        self.dirty_precedents.insert((sheet, row, col));
        if self.defer_stale {
            self.stale_deferred = true;
            self.deferred_marks_ever = true;
            return;
        }
        if let Some(batch) = &mut self.value_batch {
            batch.push((sheet, row, col));
            return;
        }
        if self.all_formulas_stale || !self.stale_table.is_complete() {
            self.recompute_stale();
        } else {
            self.mark_readers_stale((sheet, row, col));
        }
    }

    /// Collect value edits until [`Self::end_value_batch`], which marks the formulas that read
    /// them in one pass. Marks come out the same as one [`Self::note_value_edit`] per cell.
    pub fn begin_value_batch(&mut self) {
        if self.value_batch.is_none() {
            self.value_batch = Some(Vec::new());
        }
    }

    /// Mark the readers of the cells edited since [`Self::begin_value_batch`].
    pub fn end_value_batch(&mut self) {
        let Some(edited) = self.value_batch.take() else {
            return;
        };
        if edited.is_empty() {
            return;
        }
        if self.all_formulas_stale || !self.stale_table.is_complete() {
            self.recompute_stale();
            return;
        }
        let edited: BTreeSet<(u32, u32, u32)> = edited.into_iter().collect();
        // Every edited cell first, so no formula that was itself edited is read by its old text.
        let mut restored = Vec::with_capacity(edited.len());
        for &(sheet, row, col) in &edited {
            let formula = self.sheets.get_mut(sheet as usize).and_then(|grid| {
                grid.ensure_cell_pos();
                let found = grid.find_cell_pos(row, col)?;
                grid.cells[found].formula.clone()
            });
            match formula {
                Some(_) => {
                    self.stale.entry(sheet).or_default().insert((row, col));
                }
                None => {
                    if let Some(set) = self.stale.get_mut(&sheet) {
                        set.remove(&(row, col));
                        if set.is_empty() {
                            self.stale.remove(&sheet);
                        }
                    }
                }
            }
            restored.push(((sheet, row, col), formula));
        }
        let names: Vec<&str> = self.sheets.iter().map(|s| s.name.as_str()).collect();
        self.stale_table
            .replace_many(&mut self.ref_cache, &names, &restored);
        let mut readers = Vec::new();
        self.stale_table.readers_of_many(&edited, &mut readers);
        for (sheet, row, col) in readers {
            self.stale.entry(sheet).or_default().insert((row, col));
        }
    }

    /// While set, value edits are recorded as dirty but the formulas that read them are not
    /// marked stale; [`Self::settle_deferred_stale`] does that later. For edits taken while the
    /// calculation engine is still being built, when the table of what formulas read is not yet
    /// complete and scanning every formula would cost the edit seconds.
    pub fn set_defer_stale(&mut self, on: bool) {
        self.defer_stale = on;
    }

    /// After undo or redo: history snapshots of edits taken while marking was deferred hold no
    /// marks, so what the restore brought back is rescanned.
    pub fn restale_after_restore(&mut self) {
        if self.deferred_marks_ever {
            self.recompute_stale();
        }
    }

    /// Mark the readers of the cells edited while stale marking was deferred. With `edited`
    /// empty (the cells are not known) every formula is rescanned.
    pub fn settle_deferred_stale(&mut self, edited: &[(u32, u32, u32)]) {
        if !self.stale_deferred {
            return;
        }
        self.stale_deferred = false;
        if edited.is_empty() || self.all_formulas_stale || !self.stale_table.is_complete() {
            self.recompute_stale();
            return;
        }
        // Every edited cell first, so no formula that was itself edited is read by its old text.
        for at in edited {
            self.refresh_edited(*at);
        }
        for at in edited {
            self.mark_readers(*at);
        }
    }

    /// Build the table of what each formula reads, until the clock ([`crate::clock::now_ms`]) passes `deadline_ms`; true once it is complete.
    /// The idle ticks drive this so the first edit does not pay for it. An edit that finds it
    /// half built finishes it first ([`Self::finish_stale_table`]).
    pub fn warm_stale_table(&mut self, deadline_ms: f64) -> bool {
        if self.stale_table.is_complete() {
            return true;
        }
        let names: Vec<&str> = self.sheets.iter().map(|s| s.name.as_str()).collect();
        let sheets = &self.sheets;
        self.stale_table.build_step(
            &mut self.ref_cache,
            &names,
            sheets.len(),
            |i| &sheets[i].cells,
            deadline_ms,
        )
    }

    /// Forget what each formula reads: formulas changed in a way the table was not told about.
    pub fn reset_stale_table(&mut self) {
        self.stale_table.reset();
    }

    /// Complete a half-built table now, from the workbook as it is.
    pub fn finish_stale_table(&mut self) {
        if self.stale_table.is_partial() {
            while !self.warm_stale_table(f64::INFINITY) {}
        }
    }

    /// The edited cell holds a formula or not; formulas that read it are stale. Equal to
    /// [`Self::recompute_stale`] when the stale set was current before this edit.
    fn mark_readers_stale(&mut self, at: (u32, u32, u32)) {
        self.refresh_edited(at);
        self.mark_readers(at);
    }

    /// The edited cell's own entry in the table and in the stale marks.
    fn refresh_edited(&mut self, at: (u32, u32, u32)) {
        let (sheet, row, col) = at;
        let formula = self.sheets.get_mut(sheet as usize).and_then(|grid| {
            grid.ensure_cell_pos();
            let found = grid.find_cell_pos(row, col)?;
            grid.cells[found].formula.clone()
        });
        let names: Vec<&str> = self.sheets.iter().map(|s| s.name.as_str()).collect();
        self.stale_table
            .replace(&mut self.ref_cache, &names, at, formula.as_deref());
        match formula {
            Some(_) => {
                self.stale.entry(sheet).or_default().insert((row, col));
            }
            None => {
                if let Some(set) = self.stale.get_mut(&sheet) {
                    set.remove(&(row, col));
                    if set.is_empty() {
                        self.stale.remove(&sheet);
                    }
                }
            }
        }
    }

    /// Mark the formulas that read the edited cell.
    fn mark_readers(&mut self, at: (u32, u32, u32)) {
        let mut readers = Vec::new();
        self.stale_table.readers_of(at, &mut readers);
        for (sheet, row, col) in readers {
            self.stale.entry(sheet).or_default().insert((row, col));
        }
    }

    /// Rows of `sheet` were filtered in or out: only SUBTOTAL and AGGREGATE skip filtered rows, so only
    /// they are stale. Marking every formula stale instead made each later typed value rescan them all.
    pub fn mark_filter_readers_stale(&mut self, sheet: u32) {
        self.dirty_sheets.insert(sheet);
        self.filter_readers_stale = true;
        self.mark_filter_readers();
    }

    fn mark_filter_readers(&mut self) {
        if self.all_formulas_stale {
            return;
        }
        for (index, sh) in self.sheets.iter().enumerate() {
            for cell in &sh.cells {
                let Some(formula) = cell.formula.as_deref() else {
                    continue;
                };
                let upper = formula.to_ascii_uppercase();
                if upper.contains("SUBTOTAL(") || upper.contains("AGGREGATE(") {
                    self.stale
                        .entry(index as u32)
                        .or_default()
                        .insert((cell.row, cell.col));
                }
            }
        }
    }

    /// Sheet add, delete, move, or rename: the workbook part is dirty and every formula is stale.
    pub fn mark_structure_dirty(&mut self) {
        self.stale_table.reset();
        self.workbook_dirty = true;
        self.all_formulas_stale = true;
    }

    /// Shift dirty and stale indexes the same way sheet structure commands shift `touched`.
    pub fn remap_sheet_indexes(&mut self, mut map: impl FnMut(u32) -> Option<u32>) {
        self.stale_table.reset();
        self.dirty_sheets = self.dirty_sheets.iter().filter_map(|s| map(*s)).collect();
        self.dirty_precedents = self
            .dirty_precedents
            .iter()
            .filter_map(|(s, r, c)| map(*s).map(|sheet| (sheet, *r, *c)))
            .collect();
        let mut next: BTreeMap<u32, BTreeSet<(u32, u32)>> = BTreeMap::new();
        for (sheet, cells) in &self.stale {
            if let Some(mapped) = map(*sheet) {
                next.entry(mapped)
                    .or_default()
                    .extend(cells.iter().copied());
            }
        }
        self.stale = next;
        let mapped: Vec<Option<AxisShiftRecord>> = self
            .axis_shifts
            .iter()
            .map(|rec| {
                let sheet = map(rec.sheet)?;
                let rect = match rec.rect {
                    Some(m) => Some(super::move_cells::MoveRect {
                        from: map(m.from)?,
                        to: map(m.to)?,
                        ..m
                    }),
                    None => None,
                };
                Some(AxisShiftRecord {
                    sheet,
                    rect,
                    ..*rec
                })
            })
            .collect();
        // A copy is replayed after the shifts recorded before it (`at`): count only the ones that are kept.
        let kept_before = |at: u32| {
            let upto = (at as usize).min(mapped.len());
            mapped[..upto].iter().filter(|m| m.is_some()).count() as u32
        };
        self.cf_copies = self
            .cf_copies
            .iter()
            .filter_map(|rec| {
                Some(CfCopyRecord {
                    at: kept_before(rec.at),
                    rect: super::move_cells::MoveRect {
                        from: map(rec.rect.from)?,
                        to: map(rec.rect.to)?,
                        ..rec.rect
                    },
                })
            })
            .collect();
        self.axis_shifts = mapped.into_iter().flatten().collect();
    }

    /// Formula cells on `sheet` that need a recalc, sorted by row then column.
    pub fn stale_cells(&self, sheet: u32) -> Vec<(u32, u32)> {
        let mut set = self.stale.get(&sheet).cloned().unwrap_or_default();
        if self.all_formulas_stale {
            if let Some(sh) = self.sheets.get(sheet as usize) {
                for cell in &sh.cells {
                    if cell.formula.is_some() {
                        set.insert((cell.row, cell.col));
                    }
                }
            }
        }
        set.into_iter().collect()
    }

    /// The stale marks by scanning every formula, the way [`Self::note_value_edit`] would without
    /// its table. A check for the incremental marks, not a way to read them.
    pub fn stale_by_scan(&self) -> BTreeMap<u32, BTreeSet<(u32, u32)>> {
        let names: Vec<&str> = self.sheets.iter().map(|s| s.name.as_str()).collect();
        let formulas = self.sheets.iter().enumerate().flat_map(|(index, sheet)| {
            sheet.cells.iter().filter_map(move |cell| {
                cell.formula
                    .as_deref()
                    .map(|formula| (index as u32, cell.row, cell.col, formula))
            })
        });
        let found = crate::write::stale_formula_cells(
            &mut Default::default(),
            &names,
            formulas,
            &self.dirty_precedents,
            None,
        );
        let mut out: BTreeMap<u32, BTreeSet<(u32, u32)>> = BTreeMap::new();
        for (sheet, row, col) in found {
            out.entry(sheet).or_default().insert((row, col));
        }
        out
    }

    fn recompute_stale(&mut self) {
        let names: Vec<&str> = self.sheets.iter().map(|s| s.name.as_str()).collect();
        let formulas = self.sheets.iter().enumerate().flat_map(|(index, sheet)| {
            sheet.cells.iter().filter_map(move |cell| {
                cell.formula
                    .as_deref()
                    .map(|formula| (index as u32, cell.row, cell.col, formula))
            })
        });
        let stale = crate::write::stale_formula_cells(
            &mut self.ref_cache,
            &names,
            formulas,
            &self.dirty_precedents,
            // With every formula stale the marks no longer depend on what each reads.
            (!self.all_formulas_stale).then_some(&mut self.stale_table),
        );
        self.stale.clear();
        for (sheet, row, col) in stale {
            self.stale.entry(sheet).or_default().insert((row, col));
        }
        if self.filter_readers_stale {
            self.mark_filter_readers();
        }
    }

    /// Author one conditional-format edit on the sheet at `index`: the painter's model and the
    /// ops saved with the part change together. On error nothing changes.
    pub fn cf_apply(&mut self, index: u32, op: CfOp) -> Result<(), String> {
        let sheet = self.sheet(index)?;
        let id = sheet.sheet_id;
        if sheet
            .conditional_formats
            .iter()
            .any(|b| b.uid >= super::move_cells_cfdv::IMPORTED_UID_BASE)
        {
            return Err("This sheet has conditional formats moved from another sheet in this session, and they cannot be edited yet. Save and reopen the file first.".into());
        }
        // With no edit in force (none yet, or all undone) the model as it stands is the base: cell moves may have changed it.
        let base = match self.cf_base.get(&id) {
            Some(base) if self.cf_authored(id) => base.clone(),
            _ => sheet.conditional_formats.clone(),
        };
        let mut ops = self.cf_ops.get(&id).cloned().unwrap_or_default();
        ops.push(op);
        let blocks = cf_author::apply_ops(&base, &ops)?;
        self.cf_base.insert(id, base);
        self.cf_ops.insert(id, ops);
        self.sheet_mut(index)?.conditional_formats = blocks;
        self.dirty_sheets.insert(index);
        Ok(())
    }

    /// Whether authored conditional-format edits are in force on the sheet `id`. A sheet whose edits were all undone
    /// keeps its (empty) entries but is back to its own markup, so cell moves and shifts may carry its rules again.
    pub fn cf_authored(&self, id: u32) -> bool {
        self.cf_ops.get(&id).is_some_and(|ops| !ops.is_empty())
    }

    /// What a multi-step conditional-format command must put back if one of its steps is refused.
    pub fn cf_checkpoint(&self, index: u32) -> Result<CfCheckpoint, String> {
        let sheet = self.sheet(index)?;
        let id = sheet.sheet_id;
        Ok(CfCheckpoint {
            index,
            id,
            base: self.cf_base.get(&id).cloned(),
            ops: self.cf_ops.get(&id).cloned(),
            model: sheet.conditional_formats.clone(),
            dirty: self.dirty_sheets.contains(&index),
        })
    }

    /// Undo everything since `cp`: nothing of a refused batch stays behind.
    pub fn cf_rollback(&mut self, cp: CfCheckpoint) {
        match cp.base {
            Some(b) => self.cf_base.insert(cp.id, b),
            None => self.cf_base.remove(&cp.id),
        };
        match cp.ops {
            Some(o) => self.cf_ops.insert(cp.id, o),
            None => self.cf_ops.remove(&cp.id),
        };
        if let Some(sheet) = self.sheets.get_mut(cp.index as usize) {
            sheet.conditional_formats = cp.model;
        }
        if !cp.dirty {
            self.dirty_sheets.remove(&cp.index);
        }
    }

    /// Put each sheet's conditional-format model back to what the cell shifts in force left (or, with none in force,
    /// to what it was before the first one).
    ///
    /// Split in two so a restore can validate before it mutates: [`Self::parse_cf_shifts`] is the
    /// only step that can fail (it reads the snapshot and the shift log, neither of which a
    /// restore changes), and this one cannot.
    fn apply_cf_shifts(&mut self, applied: Vec<usize>) {
        let mut ids: Vec<u32> = self.cf_shift_log.iter().map(|e| e.sheet_id).collect();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let model = match applied
                .iter()
                .rev()
                .find(|i| self.cf_shift_log[**i].sheet_id == id)
            {
                Some(i) => self.cf_shift_log[*i].after.clone(),
                None => {
                    // `id` came from the log, so an entry for it always exists.
                    let Some(first) = self.cf_shift_log.iter().find(|e| e.sheet_id == id) else {
                        continue;
                    };
                    // A rule authored after the shift is gone with it, and so is its stale base.
                    if self.cf_ops.get(&id).is_none_or(Vec::is_empty) {
                        self.cf_base.remove(&id);
                        self.cf_ops.remove(&id);
                    }
                    first.before.clone()
                }
            };
            if let Some(sheet) = self.sheets.iter_mut().find(|s| s.sheet_id == id) {
                sheet.conditional_formats = model;
            }
        }
        self.cf_shift_applied = applied;
    }

    /// The cell shifts in force a snapshot records, as indexes into `cf_shift_log`.
    fn parse_cf_shifts(&self, v: &Value) -> Result<Vec<usize>, String> {
        // `state_json` always writes `cfShifts` (empty when none is in force).
        req_array(v, "cfShifts")?
            .iter()
            .map(|x| {
                x.as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .filter(|n| *n < self.cf_shift_log.len())
                    .ok_or_else(|| "cfShifts entry is not a logged cell shift".to_owned())
            })
            .collect()
    }

    /// Snapshot of the authored edits, keyed by sheet id.
    fn cf_ops_json(&self) -> Value {
        Value::Object(
            self.cf_ops
                .iter()
                .map(|(id, ops)| {
                    (
                        id.to_string(),
                        Value::Array(ops.iter().map(CfOp::to_json).collect()),
                    )
                })
                .collect(),
        )
    }

    /// Read authored edits from a snapshot and rebuild each edited sheet's model from them,
    /// without touching the host. [`Self::apply_cf_ops`] puts the result in place and cannot fail.
    fn plan_cf_ops(&self, v: &Value) -> Result<CfOpsPlan, String> {
        // `cfOps` is always written (an empty object when nothing was authored).
        let snap = req(v, "cfOps")?
            .as_object()
            .ok_or("snapshot cfOps is not an object")?;
        let mut ops_by_id: BTreeMap<u32, Vec<CfOp>> = BTreeMap::new();
        for (key, list) in snap {
            let id: u32 = key.parse().map_err(|_| format!("bad cf sheet id {key}"))?;
            let list = list.as_array().ok_or("cf ops must be an array")?;
            ops_by_id.insert(
                id,
                list.iter().map(CfOp::from_json).collect::<Result<_, _>>()?,
            );
        }
        let mut plan = Vec::new();
        for id in self.cf_base.keys().copied() {
            // `cf_ops_json` writes only sheets that have authored edits, so a sheet with a base
            // model and no entry has none.
            let ops = ops_by_id.remove(&id).unwrap_or_default();
            // `apply_ops` reads only the base model, which a restore does not touch.
            let blocks = cf_author::apply_ops(&self.cf_base[&id], &ops)?;
            plan.push((id, ops, blocks));
        }
        if let Some(id) = ops_by_id.keys().next() {
            return Err(format!("cf ops for sheet {id} that was never authored"));
        }
        Ok(plan)
    }

    fn apply_cf_ops(&mut self, plan: CfOpsPlan) {
        for (id, ops, blocks) in plan {
            if let Some(sheet) = self.sheets.iter_mut().find(|s| s.sheet_id == id) {
                sheet.conditional_formats = blocks;
            }
            self.cf_ops.insert(id, ops);
        }
    }

    pub fn sheet_mut(&mut self, index: u32) -> Result<&mut ActiveWorksheet, String> {
        self.sheets
            .get_mut(index as usize)
            .ok_or_else(|| format!("No sheet at index {index}"))
    }

    pub fn sheet(&self, index: u32) -> Result<&ActiveWorksheet, String> {
        self.sheets
            .get(index as usize)
            .ok_or_else(|| format!("No sheet at index {index}"))
    }

    /// Differential model dump: touched cells only, sorted, plus style table size.
    pub fn model_snapshot(&self) -> Value {
        let mut cells = Vec::new();
        for &(sheet, r, c) in &self.touched {
            let entry = match self
                .sheets
                .get(sheet as usize)
                .and_then(|sh| sh.cells.iter().find(|cell| cell.row == r && cell.col == c))
            {
                Some(cell) => {
                    let style = style_at(&self.workbook.styles, cell.style_id).to_json();
                    let mut m = Map::new();
                    m.insert("sheet".into(), json!(sheet));
                    m.insert("r".into(), json!(r));
                    m.insert("c".into(), json!(c));
                    // Match TS model numbers (not gate `__NUM__:` raw encoding).
                    m.insert("v".into(), dump_value_for_edit_snap(&cell.value));
                    if let Some(f) = &cell.formula {
                        m.insert("f".into(), Value::String(f.clone()));
                    }
                    if let Some(s) = cell.style_id {
                        m.insert("s".into(), json!(s));
                    }
                    m.insert("style".into(), style);
                    Value::Object(m)
                }
                None => json!({
                    "sheet": sheet,
                    "r": r,
                    "c": c,
                    "v": null,
                }),
            };
            cells.push(entry);
        }
        let sheets: Vec<Value> = self
            .sheets
            .iter()
            .map(|sh| {
                json!({
                    "name": sh.name,
                    "sheetId": sh.sheet_id,
                    "state": sh.state.as_str(),
                })
            })
            .collect();
        json!({
            "cells": cells,
            "stylesCount": self.workbook.styles.len(),
            "sheets": sheets,
            "activeSheet": self.workbook.active_sheet,
        })
    }

    /// Canonical undo-parity projection — matches `parity/undo/snapshot.mjs` `snapshotXlsx`.
    pub fn undo_parity_snapshot(&self) -> Value {
        let sheets: Vec<Value> = self
            .sheets
            .iter()
            .enumerate()
            .map(|(index, sh)| {
                let mut cells: Vec<Value> = sh
                    .cells
                    .iter()
                    // Match upstream Worksheet.rows: only stored value/formula/style cells.
                    // Skip style-only placeholders with a null value and no formula.
                    .filter(|cell| {
                        !matches!(cell.value, DumpCellValue::Null) || cell.formula.is_some()
                    })
                    .map(|cell| {
                        let mut m = Map::new();
                        m.insert("ref".into(), json!(format!("{}:{}", cell.row, cell.col)));
                        m.insert("v".into(), dump_value_for_edit_snap(&cell.value));
                        // Upstream `Cell` has no `t`/`type` field — snapshot.mjs always yields null.
                        m.insert("t".into(), Value::Null);
                        m.insert(
                            "f".into(),
                            cell.formula
                                .as_ref()
                                .map(|f| Value::String(f.clone()))
                                .unwrap_or(Value::Null),
                        );
                        m.insert(
                            "s".into(),
                            cell.style_id.map(|s| json!(s)).unwrap_or(Value::Null),
                        );
                        Value::Object(m)
                    })
                    .collect();
                cells.sort_by(|a, b| {
                    let ar = a.get("ref").and_then(|x| x.as_str()).unwrap_or("");
                    let br = b.get("ref").and_then(|x| x.as_str()).unwrap_or("");
                    ar.cmp(br)
                });
                json!({
                    "index": index,
                    "name": sh.name,
                    "state": sh.state.as_str(),
                    "cells": cells,
                })
            })
            .collect();
        json!({ "format": "xlsx", "sheets": sheets })
    }

    /// Compact undo snap for cell/format edits: only the addressed cells + style table
    /// and dirty bookkeeping. Avoids serializing every DumpCell on large sheets.
    /// What [`Self::cells_scope_json`] leaves out.
    fn shared_parts(&self, scopes: &[EditScope]) -> SharedParts {
        let mut rows: Vec<(usize, BTreeMap<u32, RowInfo>)> = Vec::new();
        for scope in scopes {
            let EditScope::Parts { sheet, parts } = scope else {
                continue;
            };
            let at = *sheet as usize;
            if !parts.iter().any(|p| p == FILTER_PART || p == LAYOUT_PART)
                || rows.iter().any(|(s, _)| *s == at)
            {
                continue;
            }
            rows.extend(self.sheets.get(at).map(|s| (at, s.row_info.clone())));
        }
        SharedParts {
            touched: self.touched.link(),
            precedents: self.dirty_precedents.link(),
            rows,
        }
    }

    fn cells_scope_json(&self, scopes: &[EditScope]) -> Value {
        let mut patches = Vec::new();
        let mut seen = BTreeSet::new();
        for scope in scopes {
            let EditScope::Cells { sheet, ranges } = scope else {
                continue;
            };
            for range_str in ranges {
                let Some(range) = parse_edit_scope_range(range_str) else {
                    continue;
                };
                // Single-cell scopes (setCellInput): O(sheet) lookup once.
                if range.start == range.end {
                    let key = (*sheet, range.start.row, range.start.col);
                    if !seen.insert(key) {
                        continue;
                    }
                    let cell = self
                        .sheets
                        .get(*sheet as usize)
                        .and_then(|sh| {
                            sh.cells
                                .iter()
                                .find(|c| c.row == range.start.row && c.col == range.start.col)
                        })
                        .map(dump_cell_to_snap);
                    patches.push(json!({
                        "sheet": sheet,
                        "row": range.start.row,
                        "col": range.start.col,
                        "cell": cell,
                    }));
                    continue;
                }
                // Multi-cell (applyStyle ranges): walk stored cells that intersect.
                if let Some(sh) = self.sheets.get(*sheet as usize) {
                    for cell in &sh.cells {
                        if !point_in_edit_range(cell.row, cell.col, &range) {
                            continue;
                        }
                        let key = (*sheet, cell.row, cell.col);
                        if !seen.insert(key) {
                            continue;
                        }
                        patches.push(json!({
                            "sheet": sheet,
                            "row": cell.row,
                            "col": cell.col,
                            "cell": dump_cell_to_snap(cell),
                        }));
                    }
                }
                // Also record absences for coords in a small range so undo can delete
                // cells created by the edit. Cap expansion to avoid huge empty grids.
                let rows = range
                    .end
                    .row
                    .saturating_sub(range.start.row)
                    .saturating_add(1);
                let cols = range
                    .end
                    .col
                    .saturating_sub(range.start.col)
                    .saturating_add(1);
                if rows.saturating_mul(cols) <= 4_096 {
                    for row in range.start.row..=range.end.row {
                        for col in range.start.col..=range.end.col {
                            let key = (*sheet, row, col);
                            if !seen.insert(key) {
                                continue;
                            }
                            patches.push(json!({
                                "sheet": sheet,
                                "row": row,
                                "col": col,
                                "cell": Value::Null,
                            }));
                        }
                    }
                }
            }
        }
        let mut stale_map = Map::new();
        for (sheet, cells) in &self.stale {
            stale_map.insert(
                sheet.to_string(),
                Value::Array(cells.iter().map(|(r, c)| json!([r, c])).collect()),
            );
        }
        // Filter commands touch one sheet's row visibility and AutoFilter, not its cells.
        let sheet_meta: Vec<Value> = scopes
            .iter()
            .filter_map(|s| match s {
                EditScope::Parts { sheet, parts } if parts.iter().any(|p| p == FILTER_PART) => {
                    self.sheets.get(*sheet as usize).map(|sh| {
                        json!({
                            "sheet": sheet,
                            "autoFilter": sh.auto_filter.as_ref().map(auto_filter_to_snap),
                        })
                    })
                }
                _ => None,
            })
            .collect();
        // Validation edits touch one sheet's rules and its authored flag, not its rows.
        let dv_meta: Vec<Value> = scopes
            .iter()
            .filter_map(|s| match s {
                EditScope::Parts { sheet, parts } if parts.iter().any(|p| p == DV_PART) => {
                    self.sheets.get(*sheet as usize).map(|sh| {
                        json!({
                            "sheet": sheet,
                            "dataValidations": sh.data_validations.iter().map(validation_to_snap).collect::<Vec<_>>(),
                            "dvAuthored": self.dv_authored.contains(&sh.sheet_id),
                        })
                    })
                }
                _ => None,
            })
            .collect();
        // A hyperlink edit touches one sheet's links and its authored flag, besides the cell it names.
        let link_meta: Vec<Value> = scopes
            .iter()
            .filter_map(|s| match s {
                EditScope::Parts { sheet, parts } if parts.iter().any(|p| p == LINK_PART) => {
                    self.sheets.get(*sheet as usize).map(|sh| {
                        json!({
                            "sheet": sheet,
                            "hyperlinks": sh.hyperlinks.iter().map(hyperlink_to_snap).collect::<Vec<_>>(),
                            "linkAuthored": self.link_authored.contains(&sh.sheet_id),
                        })
                    })
                }
                _ => None,
            })
            .collect();
        // A sparkline edit carries the sheet's groups and whether a save writes them.
        let spark_meta: Vec<Value> = scopes
            .iter()
            .filter_map(|s| match s {
                EditScope::Parts { sheet, parts } if parts.iter().any(|p| p == SPARK_PART) => {
                    self.sheets.get(*sheet as usize).map(|sh| {
                        json!({
                            "sheet": sheet,
                            "sparklines": super::sparkline_ops::to_snap(sh),
                            "sparkAuthored": self.spark_authored.contains(&sh.sheet_id),
                        })
                    })
                }
                _ => None,
            })
            .collect();
        // Note edits (and a paste that copies notes) carry the notes of the sheet they changed.
        let note_meta: Vec<Value> = scopes
            .iter()
            .filter_map(|s| match s {
                EditScope::Parts { sheet, parts } if parts.iter().any(|p| p == NOTES_PART) => {
                    self.sheets.get(*sheet as usize).map(|sh| {
                        json!({
                            "sheet": sheet,
                            "notes": sh.notes.iter().map(note_to_snap).collect::<Vec<_>>(),
                        })
                    })
                }
                _ => None,
            })
            .collect();
        // A table that grew, or whose options or column names changed: the sheet's list of tables.
        let table_meta: Vec<Value> = scopes
            .iter()
            .filter_map(|s| match s {
                EditScope::Parts { sheet, parts } if parts.iter().any(|p| p == TABLES_PART || p == TABLE_FILTER_PART) => {
                    self.sheets.get(*sheet as usize).map(|sh| {
                        json!({
                            "sheet": sheet,
                            "tables": sh.tables.iter().map(crate::table::Table::to_json).collect::<Vec<_>>(),
                        })
                    })
                }
                _ => None,
            })
            .collect();
        // An edit that may widen columns or grow rows carries the sheet's column widths and the heights of the
        // rows it names (`row:<n>`), so one undo step takes the automatic sizes back with the value.
        let size_meta: Vec<Value> = scopes
            .iter()
            .filter_map(|s| match s {
                EditScope::Parts { sheet, parts } if parts.iter().any(|p| p == SIZES_PART) => {
                    self.sheets.get(*sheet as usize).map(|sh| {
                        let rows: Vec<Value> = parts
                            .iter()
                            .filter_map(|p| p.strip_prefix(ROW_PART_PREFIX))
                            .filter_map(|n| n.parse::<u32>().ok())
                            .map(|row| {
                                json!({
                                    "row": row,
                                    "info": sh.row_info.get(&row).map(|i| i.to_json()),
                                })
                            })
                            .collect();
                        json!({
                            "sheet": sheet,
                            "columns": sh.columns.iter().map(|c| c.to_json()).collect::<Vec<_>>(),
                            "rows": rows,
                        })
                    })
                }
                _ => None,
            })
            .collect();
        // Widths, heights, hidden lines and default sizes: every column and row record of the sheet.
        let layout_meta: Vec<Value> = scopes
            .iter()
            .filter_map(|s| match s {
                EditScope::Parts { sheet, parts } if parts.iter().any(|p| p == LAYOUT_PART) => {
                    self.sheets.get(*sheet as usize).map(|sh| {
                        json!({
                            "sheet": sheet,
                            "columns": sh.columns.iter().map(|c| c.to_json()).collect::<Vec<_>>(),
                            "defaultRowHeight": sh.default_row_height,
                            "defaultColWidth": sh.default_col_width,
                        })
                    })
                }
                _ => None,
            })
            .collect();
        json!({
            "kind": "cells",
            "layoutMeta": layout_meta,
            "sheetMeta": sheet_meta,
            "sizeMeta": size_meta,
            "dvMeta": dv_meta,
            "linkMeta": link_meta,
            "sparkMeta": spark_meta,
            "noteMeta": note_meta,
            "tableMeta": table_meta,
            "cfOps": self.cf_ops_json(),
            "slicers": scopes.iter().any(|s| matches!(s, EditScope::Parts { parts, .. } if parts.iter().any(|p| p == SLICERS_PART))).then(|| self.slicers.to_json()),
            "pivots": self.pivot_log.to_snap(),
            "styles": self.workbook.styles.iter().map(|s| s.to_json()).collect::<Vec<_>>(),
            "activeSheet": self.workbook.active_sheet,
            "cellPatches": patches,
            // Both lists can be long: the snapshot holds them beside the JSON ([`SharedParts`]).
            "touched": Value::Null,
            "dirtySheets": self.dirty_sheets.iter().copied().collect::<Vec<_>>(),
            "stylesDirty": self.styles_dirty,
            "workbookDirty": self.workbook_dirty,
            "allFormulasStale": self.all_formulas_stale,
            "dirtyPrecedents": Value::Null,
            "stale": stale_map,
            "axisShifts": self.axis_shifts.iter().map(|rec| json!({
                "sheet": rec.sheet,
                "row": rec.row,
                "at": rec.at,
                "count": rec.count,
                "band": rec.band.map(|(a, b)| json!([a, b])),
                "rect": rec.rect.map(|m| m.to_json()),
            })).collect::<Vec<_>>(),
            "cfCopies": self.cf_copies.iter().map(|rec| json!({
                "at": rec.at,
                "rect": rec.rect.to_json(),
            })).collect::<Vec<_>>(),
        })
    }

    /// Parses the whole snapshot, including the conditional-format ops, before touching the host,
    /// so a corrupt or partial snapshot is refused without half applying.
    fn apply_cells_scope_json(
        &mut self,
        v: &Value,
        shared: Option<&SharedParts>,
    ) -> Result<(), String> {
        let shared = shared.ok_or("snapshot lacks its lists of cells and rows")?;
        // Every field below is written by `cells_scope_json` (empty when unused), so absence is corruption.
        let styles = req_array(v, "styles")?
            .iter()
            .map(cell_style_from_snap)
            .collect::<Result<Vec<_>, _>>()?;
        let active_sheet = req_u32(v, "activeSheet")?;
        let pivots = self.pivot_log.parse(req(v, "pivots")?)?;
        // Null when no slicer is in scope.
        let slicers = match req(v, "slicers")? {
            Value::Null => None,
            list => Some(super::slicers::Slicers::parse(list)?),
        };
        let mut patches = Vec::new();
        for patch in req_array(v, "cellPatches")? {
            let obj = object(patch, "cell patch")?;
            let sheet = req_u32(patch, "sheet")? as usize;
            let row = req_u32(patch, "row")?;
            let col = req_u32(patch, "col")?;
            if sheet >= self.sheets.len() {
                return Err(format!("cell patch sheet {sheet} out of range"));
            }
            // `cell` is null when the patch removes the cell, and always present.
            let cell = match obj.get("cell").ok_or("cell patch missing cell")? {
                Value::Null => None,
                cell_v => Some(dump_cell_from_snap(cell_v)?),
            };
            patches.push((sheet, row, col, cell));
        }
        let mut metas = Vec::new();
        for meta in req_array(v, "sheetMeta")? {
            let sheet = req_u32(meta, "sheet")? as usize;
            if sheet >= self.sheets.len() {
                return Err(format!("sheetMeta sheet {sheet} out of range"));
            }
            let rows = shared.rows_of(sheet)?;
            // `autoFilter` is null when the sheet has none, and always present.
            let auto_filter = match req(meta, "autoFilter")? {
                af if af.is_null() => None,
                af => Some(auto_filter_from_snap(af)?),
            };
            metas.push((sheet, rows, auto_filter));
        }
        // Written by `cells_scope_json` for every snapshot (empty when no validation edit is in scope).
        let mut dv_metas = Vec::new();
        for meta in req_array(v, "dvMeta")? {
            let sheet = req_u32(meta, "sheet")? as usize;
            if sheet >= self.sheets.len() {
                return Err(format!("dvMeta sheet {sheet} out of range"));
            }
            let rules = req_array(meta, "dataValidations")?
                .iter()
                .map(validation_from_snap)
                .collect::<Result<Vec<_>, _>>()?;
            dv_metas.push((sheet, rules, req_bool(meta, "dvAuthored")?));
        }
        let mut spark_metas = Vec::new();
        for meta in req_array(v, "sparkMeta")? {
            let sheet = req_u32(meta, "sheet")? as usize;
            if sheet >= self.sheets.len() {
                return Err(format!("sparkMeta sheet {sheet} out of range"));
            }
            let groups = super::sparkline_ops::from_snap(req(meta, "sparklines")?)?;
            spark_metas.push((sheet, groups, req_bool(meta, "sparkAuthored")?));
        }
        // Written by `cells_scope_json` for every snapshot (empty when no table edit is in scope).
        let mut table_metas = Vec::new();
        for meta in req_array(v, "tableMeta")? {
            let sheet = req_u32(meta, "sheet")? as usize;
            if sheet >= self.sheets.len() {
                return Err(format!("tableMeta sheet {sheet} out of range"));
            }
            let tables = req_array(meta, "tables")?
                .iter()
                .map(crate::table::Table::from_json)
                .collect::<Result<Vec<_>, _>>()?;
            table_metas.push((sheet, tables));
        }
        // Written by `cells_scope_json` for every snapshot (empty when no hyperlink edit is in scope).
        let mut link_metas = Vec::new();
        for meta in req_array(v, "linkMeta")? {
            let sheet = req_u32(meta, "sheet")? as usize;
            if sheet >= self.sheets.len() {
                return Err(format!("linkMeta sheet {sheet} out of range"));
            }
            let links = req_array(meta, "hyperlinks")?
                .iter()
                .map(hyperlink_from_snap)
                .collect::<Result<Vec<_>, _>>()?;
            link_metas.push((sheet, links, req_bool(meta, "linkAuthored")?));
        }
        // Written by `cells_scope_json` for every snapshot (empty when no note edit is in scope).
        let mut note_metas = Vec::new();
        for meta in req_array(v, "noteMeta")? {
            let sheet = req_u32(meta, "sheet")? as usize;
            if sheet >= self.sheets.len() {
                return Err(format!("noteMeta sheet {sheet} out of range"));
            }
            let notes = req_array(meta, "notes")?
                .iter()
                .map(note_from_snap)
                .collect::<Result<Vec<_>, _>>()?;
            note_metas.push((sheet, notes));
        }
        // Written by `cells_scope_json` for every snapshot (empty when the edit could not resize anything).
        let mut size_metas = Vec::new();
        for meta in req_array(v, "sizeMeta")? {
            let sheet = req_u32(meta, "sheet")? as usize;
            if sheet >= self.sheets.len() {
                return Err(format!("sizeMeta sheet {sheet} out of range"));
            }
            let columns = req_array(meta, "columns")?
                .iter()
                .map(column_info_from_json)
                .collect::<Result<Vec<_>, _>>()?;
            let mut rows = Vec::new();
            for entry in req_array(meta, "rows")? {
                let row = req_u32(entry, "row")?;
                // `info` is null when the row had no stored properties, and always present.
                let info = match req(entry, "info")? {
                    i if i.is_null() => None,
                    i => {
                        let mut with_row = i.clone();
                        if let Some(m) = with_row.as_object_mut() {
                            m.insert("row".into(), json!(row));
                        }
                        Some(row_info_from_json(&with_row)?.1)
                    }
                };
                rows.push((row, info));
            }
            size_metas.push((sheet, columns, rows));
        }
        // Absent from snapshots taken before layout edits had their own scope.
        let mut layout_metas = Vec::new();
        for meta in v
            .get("layoutMeta")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let sheet = req_u32(meta, "sheet")? as usize;
            if sheet >= self.sheets.len() {
                return Err(format!("layoutMeta sheet {sheet} out of range"));
            }
            let columns = req_array(meta, "columns")?
                .iter()
                .map(column_info_from_json)
                .collect::<Result<Vec<_>, _>>()?;
            let rows = shared.rows_of(sheet)?;
            let default_row_height = req(meta, "defaultRowHeight")?
                .as_f64()
                .ok_or("layoutMeta defaultRowHeight is not a number")?;
            let default_col_width = match req(meta, "defaultColWidth")? {
                w if w.is_null() => None,
                w => Some(
                    w.as_f64()
                        .ok_or("layoutMeta defaultColWidth is not a number")?,
                ),
            };
            layout_metas.push((sheet, columns, rows, default_row_height, default_col_width));
        }
        let book = parse_book_state(v, Some(shared))?;
        let cf_plan = self.plan_cf_ops(v)?;
        self.workbook.styles = styles;
        self.workbook.active_sheet = active_sheet;
        // Only these cells change: the table of what each formula reads is updated for them rather than
        // thrown away (its rebuild cost the next edit after every undo tens of milliseconds a 100,000 formulas).
        let restored: Vec<crate::write::RestoredFormula> = patches
            .iter()
            .map(|(sheet, row, col, cell)| {
                (
                    (*sheet as u32, *row, *col),
                    cell.as_ref().and_then(|cell| cell.formula.clone()),
                )
            })
            .collect();
        // Cells to remove are gathered and taken out in one pass per sheet: one at a time, each removal
        // shifts the sheet's cell list, which cost an undo of a 5,000-cell paste seconds.
        let mut removals: BTreeMap<usize, HashSet<(u32, u32)>> = BTreeMap::new();
        for (sheet, row, col, cell) in patches {
            match cell {
                None => {
                    removals.entry(sheet).or_default().insert((row, col));
                }
                Some(cell) => {
                    if let Some(set) = removals.get_mut(&sheet) {
                        set.remove(&(row, col));
                    }
                    self.sheets[sheet].upsert_dump_cell(cell);
                }
            }
        }
        for (sheet, gone) in removals {
            let ws = &mut self.sheets[sheet];
            if gone.len() <= 16 {
                for (row, col) in gone {
                    ws.remove_cell_at_coord(row, col);
                }
            } else {
                let kept: Vec<DumpCell> = std::mem::take(&mut ws.cells)
                    .into_iter()
                    .filter(|c| !gone.contains(&(c.row, c.col)))
                    .collect();
                ws.replace_cells(kept);
            }
        }
        for (sheet, rows, auto_filter) in metas {
            let ws = &mut self.sheets[sheet];
            ws.row_info = rows;
            ws.auto_filter = auto_filter;
        }
        for (sheet, columns, rows) in size_metas {
            let ws = &mut self.sheets[sheet];
            ws.columns = columns;
            for (row, info) in rows {
                match info {
                    Some(info) => {
                        ws.row_info.insert(row, info);
                    }
                    None => {
                        ws.row_info.remove(&row);
                    }
                }
            }
        }
        for (sheet, columns, rows, default_row_height, default_col_width) in layout_metas {
            let ws = &mut self.sheets[sheet];
            ws.columns = columns;
            ws.row_info = rows;
            ws.default_row_height = default_row_height;
            ws.default_col_width = default_col_width;
        }
        for (sheet, rules, authored) in dv_metas {
            let ws = &mut self.sheets[sheet];
            ws.data_validations = rules;
            if authored {
                self.dv_authored.insert(ws.sheet_id);
            } else {
                self.dv_authored.remove(&ws.sheet_id);
            }
        }
        for (sheet, links, authored) in link_metas {
            let ws = &mut self.sheets[sheet];
            ws.hyperlinks = links;
            if authored {
                self.link_authored.insert(ws.sheet_id);
            } else {
                self.link_authored.remove(&ws.sheet_id);
            }
        }
        for (sheet, groups, authored) in spark_metas {
            let ws = &mut self.sheets[sheet];
            ws.sparkline_groups = groups;
            if authored {
                self.spark_authored.insert(ws.sheet_id);
            } else {
                self.spark_authored.remove(&ws.sheet_id);
            }
        }
        for (sheet, notes) in note_metas {
            self.sheets[sheet].notes = notes;
        }
        for (sheet, tables) in table_metas {
            self.sheets[sheet].tables = tables;
        }
        super::pivots::restore(self, pivots);
        if let Some(slicers) = slicers {
            self.put_slicers(slicers);
        }
        self.apply_book_state(book);
        self.restore_stale_table(&restored);
        self.apply_cf_ops(cf_plan);
        Ok(())
    }

    #[cfg(test)]
    fn state_json(&self) -> Value {
        self.state_json_with(true)
    }

    /// [`Self::state_json`], with each sheet's `cells` left null when `inline_cells` is false: an undo
    /// snapshot keeps them as a [`SharedCells`] copy instead (written out as JSON they took most of the
    /// 0.35 s each side of a row insert on 100,000 formulas).
    fn state_json_with(&self, inline_cells: bool) -> Value {
        let mut stale_map = Map::new();
        for (sheet, cells) in &self.stale {
            stale_map.insert(
                sheet.to_string(),
                Value::Array(cells.iter().map(|(r, c)| json!([r, c])).collect()),
            );
        }
        json!({
            "cfOps": self.cf_ops_json(),
            "dvAuthored": self.dv_authored.iter().copied().collect::<Vec<_>>(),
            "linkAuthored": self.link_authored.iter().copied().collect::<Vec<_>>(),
            "sparkAuthored": self.spark_authored.iter().copied().collect::<Vec<_>>(),
            "styles": self.workbook.styles.iter().map(|s| s.to_json()).collect::<Vec<_>>(),
            "activeSheet": self.workbook.active_sheet,
            "sheetRenames": self.sheet_renames.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "cfShifts": self.cf_shift_applied,
            "pivots": self.pivot_log.to_snap(),
            "tabColors": self.tab_color_edits.iter().map(|(id, c)| (id.to_string(), json!(c))).collect::<Map<_, _>>(),
            "definedNames": self.workbook.defined_names.iter().map(|n| n.to_json()).collect::<Vec<_>>(),
            "sheets": self.sheets.iter().map(|sh| {
                json!({
                    "name": sh.name,
                    "sheetId": sh.sheet_id,
                    "state": sh.state.as_str(),
                    "partName": sh.part_name,
                    "defaultRowHeight": sh.default_row_height,
                    "defaultColWidth": sh.default_col_width,
                    "cells": if inline_cells {
                        Value::Array(sh.cells.iter().map(dump_cell_to_snap).collect())
                    } else {
                        Value::Null
                    },
                    "columns": sh.columns.iter().map(|c| c.to_json()).collect::<Vec<_>>(),
                    "rowInfo": sh.row_info.iter().map(|(r, info)| {
                        let mut m = info.to_json().as_object().cloned().unwrap_or_default();
                        m.insert("row".into(), json!(r));
                        Value::Object(m)
                    }).collect::<Vec<_>>(),
                    "merges": sh.merges.iter().map(CellRange::to_json).collect::<Vec<_>>(),
                    "view": view_to_snap(&sh.view),
                    "pageLayout": sh.page_layout.to_snap(),
                    "hyperlinks": sh.hyperlinks.iter().map(hyperlink_to_snap).collect::<Vec<_>>(),
                    "notes": sh.notes.iter().map(note_to_snap).collect::<Vec<_>>(),
                    "dataValidations": sh.data_validations.iter().map(validation_to_snap).collect::<Vec<_>>(),
                    "autoFilter": sh.auto_filter.as_ref().map(auto_filter_to_snap),
                    "sparklines": super::sparkline_ops::to_snap(sh),
                    "tables": sh.tables.iter().map(crate::table::Table::to_json).collect::<Vec<_>>(),
                    "dataTables": sh.data_tables.iter().map(crate::data_table::DataTable::to_json).collect::<Vec<_>>(),
                })
            }).collect::<Vec<_>>(),
            "touched": self.touched.iter().map(|(s, r, c)| json!([s, r, c])).collect::<Vec<_>>(),
            "dirtySheets": self.dirty_sheets.iter().copied().collect::<Vec<_>>(),
            "stylesDirty": self.styles_dirty,
            "workbookDirty": self.workbook_dirty,
            "allFormulasStale": self.all_formulas_stale,
            "dirtyPrecedents": self.dirty_precedents.iter().map(|(s, r, c)| json!([s, r, c])).collect::<Vec<_>>(),
            "stale": stale_map,
            "charts": self.charts_json(),
            "nextChartId": self.next_chart_id,
            "slicers": self.slicers.to_json(),
            "loadedCharts": self.loaded_charts_json(),
            "pictures": self.picture_boxes_json(),
            "axisShifts": self.axis_shifts.iter().map(|rec| json!({
                "sheet": rec.sheet,
                "row": rec.row,
                "at": rec.at,
                "count": rec.count,
                "band": rec.band.map(|(a, b)| json!([a, b])),
                "rect": rec.rect.map(|m| m.to_json()),
            })).collect::<Vec<_>>(),
            "cfCopies": self.cf_copies.iter().map(|rec| json!({
                "at": rec.at,
                "rect": rec.rect.to_json(),
            })).collect::<Vec<_>>(),
        })
    }

    fn apply_state_json(&mut self, v: &Value, shared: Option<&SharedCells>) -> Result<(), String> {
        let styles = v
            .get("styles")
            .and_then(|x| x.as_array())
            .ok_or_else(|| "snapshot missing styles".to_owned())?;
        let new_styles = styles
            .iter()
            .map(cell_style_from_snap)
            .collect::<Result<Vec<_>, _>>()?;
        // Both are written by `state_json` even when empty, so absence or a malformed entry is corruption.
        let new_defined_names = req_array(v, "definedNames")?
            .iter()
            .map(defined_name_from_json)
            .collect::<Result<Vec<_>, _>>()?;
        let active_sheet = req_u32(v, "activeSheet")?;
        let sheet_renames = req_array(v, "sheetRenames")?
            .iter()
            .map(|p| {
                let pair = p
                    .as_array()
                    .filter(|a| a.len() == 2)
                    .ok_or("sheetRenames entry must be [from,to]")?;
                match (pair[0].as_str(), pair[1].as_str()) {
                    (Some(a), Some(b)) => Ok((a.to_owned(), b.to_owned())),
                    _ => Err("sheetRenames entry must be [from,to] strings"),
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        // A null colour is a recorded "cleared" edit.
        let mut tab_colors = BTreeMap::new();
        for (key, colour) in req(v, "tabColors")?
            .as_object()
            .ok_or("snapshot tabColors is not an object")?
        {
            let id: u32 = key
                .parse()
                .map_err(|_| format!("tabColors key {key} is not a sheet id"))?;
            let colour = match colour {
                Value::Null => None,
                Value::String(c) => Some(c.clone()),
                _ => return Err(format!("tabColors entry {key} is not a string or null")),
            };
            tab_colors.insert(id, colour);
        }
        // Written by `state_json` even when empty.
        let dv_authored = req_array(v, "dvAuthored")?
            .iter()
            .map(|n| {
                n.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or("dvAuthored entry is not a sheet id")
            })
            .collect::<Result<BTreeSet<u32>, _>>()?;
        let link_authored = req_array(v, "linkAuthored")?
            .iter()
            .map(|n| {
                n.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or("linkAuthored entry is not a sheet id")
            })
            .collect::<Result<BTreeSet<u32>, _>>()?;
        let spark_authored = req_array(v, "sparkAuthored")?
            .iter()
            .map(|n| {
                n.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or("sparkAuthored entry is not a sheet id")
            })
            .collect::<Result<BTreeSet<u32>, _>>()?;
        let book = parse_book_state(v, None)?;
        let cf_plan = self.plan_cf_ops(v)?;
        let cf_shifts = self.parse_cf_shifts(v)?;
        let pivots = self.pivot_log.parse(req(v, "pivots")?)?;
        let loaded_charts = Self::parse_loaded_charts(v)?;
        let pictures = Self::parse_picture_boxes(v)?;
        let charts = Self::parse_charts(v)?;
        let sheets = req_array(v, "sheets")?;
        let mut restored = Vec::with_capacity(sheets.len());
        for (i, sheet_v) in sheets.iter().enumerate() {
            let obj = sheet_v
                .as_object()
                .ok_or_else(|| format!("snapshot sheet {i} not object"))?;
            let name = obj
                .get("name")
                .and_then(|x| x.as_str())
                .ok_or_else(|| format!("snapshot sheet {i} missing name"))?
                .to_owned();
            let sheet_id =
                req_u32(sheet_v, "sheetId").map_err(|e| format!("snapshot sheet {i}: {e}"))?;
            let state = match req(sheet_v, "state")?.as_str() {
                Some("visible") => crate::model::SheetState::Visible,
                Some("hidden") => crate::model::SheetState::Hidden,
                Some("veryHidden") => crate::model::SheetState::VeryHidden,
                _ => return Err(format!("snapshot sheet {i} has an unknown state")),
            };
            let cells = match (obj.get("cells"), shared) {
                (Some(Value::Array(cells)), _) => cells
                    .iter()
                    .map(dump_cell_from_snap)
                    .collect::<Result<Vec<_>, _>>()?,
                (Some(Value::Null), Some(shared)) => shared
                    .0
                    .get(i)
                    .cloned()
                    .ok_or_else(|| format!("snapshot sheet {i} missing cells"))?,
                _ => return Err(format!("snapshot sheet {i} missing cells")),
            };
            // A live sheet is copied without its cells, which the snapshot replaces.
            let live = self.sheets.iter().position(|s| s.sheet_id == sheet_id);
            let known = if let Some(at) = live {
                let sheet = &mut self.sheets[at];
                let cells = std::mem::take(&mut sheet.cells);
                let pos = std::mem::take(&mut sheet.cell_pos);
                let copy = sheet.clone();
                sheet.cells = cells;
                sheet.cell_pos = pos;
                Some(copy)
            } else {
                self.removed_sheets.get(&sheet_id).cloned()
            };
            let mut ws = if let Some(existing) = known {
                let mut clone = existing;
                clone.name = name;
                clone.sheet_id = sheet_id;
                clone.state = state;
                clone
            } else {
                crate::model::ActiveWorksheet {
                    name,
                    sheet_id,
                    state,
                    // Overwritten from the snapshot just below.
                    part_name: None,
                    default_row_height: 15.0,
                    default_col_width: None,
                    format: None,
                    view: crate::sheet_props::default_sheet_view(),
                    columns: Vec::new(),
                    merges: Vec::new(),
                    row_info: Default::default(),
                    cell_store: None,
                    cells: Vec::new(),
                    cell_pos: Default::default(),
                    data_validations: Vec::new(),
                    notes: Vec::new(),
                    hyperlinks: Vec::new(),
                    ext_lst: Vec::new(),
                    sparkline_groups: Vec::new(),
                    drawings: Vec::new(),
                    conditional_formats: Vec::new(),
                    auto_filter: None,
                    pivot_tables: Vec::new(),
                    tables: Vec::new(),
                    data_tables: Vec::new(),
                    dimension: None,
                    ignored_errors: Vec::new(),
                    page_layout: Default::default(),
                }
            };
            // `state_json` writes every key below for every sheet (null where a value is optional).
            ws.part_name = match req(sheet_v, "partName")? {
                Value::Null => None,
                Value::String(p) => Some(p.clone()),
                _ => return Err(format!("snapshot sheet {i} partName is not a string")),
            };
            ws.default_row_height = req(sheet_v, "defaultRowHeight")?
                .as_f64()
                .ok_or_else(|| format!("snapshot sheet {i} defaultRowHeight is not a number"))?;
            ws.default_col_width = match req(sheet_v, "defaultColWidth")? {
                Value::Null => None,
                n => Some(n.as_f64().ok_or_else(|| {
                    format!("snapshot sheet {i} defaultColWidth is not a number")
                })?),
            };
            ws.replace_cells(cells);
            ws.columns = req_array(sheet_v, "columns")?
                .iter()
                .map(column_info_from_json)
                .collect::<Result<Vec<_>, _>>()?;
            ws.row_info.clear();
            for entry in req_array(sheet_v, "rowInfo")? {
                let (row, info) = row_info_from_json(entry)?;
                ws.row_info.insert(row, info);
            }
            ws.merges = req_array(sheet_v, "merges")?
                .iter()
                .map(cell_range_from_json)
                .collect::<Result<Vec<_>, _>>()?;
            ws.view = view_from_snap(req(sheet_v, "view")?)?;
            ws.page_layout = crate::page_layout::PageLayout::from_snap(req(sheet_v, "pageLayout")?)
                .map_err(|e| format!("snapshot sheet {i}: {e}"))?;
            ws.hyperlinks = req_array(sheet_v, "hyperlinks")?
                .iter()
                .map(hyperlink_from_snap)
                .collect::<Result<Vec<_>, _>>()?;
            ws.notes = req_array(sheet_v, "notes")?
                .iter()
                .map(note_from_snap)
                .collect::<Result<Vec<_>, _>>()?;
            ws.data_validations = req_array(sheet_v, "dataValidations")?
                .iter()
                .map(validation_from_snap)
                .collect::<Result<Vec<_>, _>>()?;
            ws.auto_filter = match req(sheet_v, "autoFilter")? {
                af if af.is_null() => None,
                af => Some(auto_filter_from_snap(af)?),
            };
            ws.sparkline_groups = super::sparkline_ops::from_snap(req(sheet_v, "sparklines")?)
                .map_err(|e| format!("snapshot sheet {i}: {e}"))?;
            ws.tables = req_array(sheet_v, "tables")?
                .iter()
                .map(crate::table::Table::from_json)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("snapshot sheet {i}: {e}"))?;
            ws.data_tables = sheet_v
                .get("dataTables")
                .and_then(Value::as_array)
                .map(|all| {
                    all.iter()
                        .filter_map(crate::data_table::DataTable::from_json)
                        .collect()
                })
                .unwrap_or_default();
            restored.push(ws);
        }
        self.workbook.styles = new_styles;
        self.workbook.active_sheet = active_sheet;
        self.sheet_renames = sheet_renames;
        self.tab_color_edits = tab_colors;
        self.workbook.defined_names = new_defined_names;
        for gone in std::mem::replace(&mut self.sheets, restored) {
            if !self.sheets.iter().any(|s| s.sheet_id == gone.sheet_id) {
                self.removed_sheets.insert(gone.sheet_id, gone);
            }
        }
        self.removed_sheets
            .retain(|id, _| !self.sheets.iter().any(|s| s.sheet_id == *id));
        self.apply_cf_ops(cf_plan);
        self.dv_authored = dv_authored;
        self.link_authored = link_authored;
        self.spark_authored = spark_authored;
        self.apply_cf_shifts(cf_shifts);
        super::pivots::restore(self, pivots);
        self.workbook.sheets = self
            .sheets
            .iter()
            .map(|sh| crate::model::SheetStub {
                name: sh.name.clone(),
                sheet_id: sh.sheet_id,
                state: sh.state,
                part_name: sh.part_name.clone(),
                page_setup: None,
            })
            .collect();
        // The whole workbook was replaced: what each formula reads is rebuilt from scratch.
        self.stale_table.reset();
        self.apply_book_state(book);
        self.apply_loaded_charts(loaded_charts);
        self.apply_picture_boxes(pictures);
        self.apply_charts(charts);
        Ok(())
    }

    /// Charts read from the file keep their XML and anchor in the drawing model, and a row or column shift rewrites
    /// both; the state snapshot carries them (by part name) so undo puts them back exactly.
    fn loaded_charts_json(&self) -> Value {
        let mut out = Vec::new();
        for sheet in &self.sheets {
            for drawing in &sheet.drawings {
                if let crate::model::DrawingObject::Chart {
                    part_name,
                    chart_xml,
                    anchor,
                    ..
                } = drawing
                {
                    if !part_name.starts_with(super::chart::SESSION_PART_PREFIX) {
                        out.push(json!({
                            "part": part_name,
                            "xml": chart_xml,
                            "anchor": super::chart::anchor_to_json(anchor),
                        }));
                    }
                }
            }
        }
        Value::Array(out)
    }

    /// Where the pictures and shapes of each sheet are, in the order of its drawings: they move with the rows and
    /// columns under them.
    fn picture_boxes_json(&self) -> Value {
        let mut out = Map::new();
        for sheet in &self.sheets {
            let boxes: Vec<Value> = sheet
                .drawings
                .iter()
                .filter(|d| {
                    matches!(
                        d,
                        DrawingObject::Image { .. } | DrawingObject::Unsupported { .. }
                    )
                })
                .map(|d| super::chart::anchor_to_json(d.anchor()))
                .collect();
            if !boxes.is_empty() {
                out.insert(sheet.sheet_id.to_string(), Value::Array(boxes));
            }
        }
        Value::Object(out)
    }

    fn parse_picture_boxes(v: &Value) -> Result<BTreeMap<u32, Vec<DrawingAnchor>>, String> {
        let bad = || "snapshot pictures are unreadable".to_owned();
        let sheets = v["pictures"].as_object().ok_or_else(bad)?;
        sheets
            .iter()
            .map(|(id, boxes)| {
                let boxes = boxes.as_array().ok_or_else(bad)?;
                let boxes: Result<Vec<_>, _> =
                    boxes.iter().map(super::chart::anchor_from_json).collect();
                Ok((id.parse().map_err(|_| bad())?, boxes?))
            })
            .collect()
    }

    fn apply_picture_boxes(&mut self, saved: BTreeMap<u32, Vec<DrawingAnchor>>) {
        for sheet in &mut self.sheets {
            let Some(boxes) = saved.get(&sheet.sheet_id) else {
                continue;
            };
            let slots = sheet
                .drawings
                .iter_mut()
                .filter_map(DrawingObject::picture_box_mut);
            for (slot, was) in slots.zip(boxes) {
                slot.clone_from(was);
            }
        }
    }

    fn parse_loaded_charts(v: &Value) -> Result<LoadedChartsPlan, String> {
        let list = v
            .get("loadedCharts")
            .and_then(Value::as_array)
            .ok_or("snapshot missing loadedCharts")?;
        let mut by_part = std::collections::HashMap::new();
        for entry in list {
            let part = entry
                .get("part")
                .and_then(Value::as_str)
                .ok_or("loaded chart snapshot lacks part")?;
            let xml = entry
                .get("xml")
                .and_then(Value::as_str)
                .ok_or("loaded chart snapshot lacks xml")?;
            let anchor = super::chart::anchor_from_json(
                entry
                    .get("anchor")
                    .ok_or("loaded chart snapshot lacks anchor")?,
            )?;
            by_part.insert(part.to_owned(), (xml.to_owned(), anchor));
        }
        Ok(by_part)
    }

    fn apply_loaded_charts(&mut self, by_part: LoadedChartsPlan) {
        self.settle_file_charts(|part| by_part.contains_key(part));
        for sheet in &mut self.sheets {
            for drawing in &mut sheet.drawings {
                if let crate::model::DrawingObject::Chart {
                    part_name,
                    chart_xml,
                    anchor,
                    ..
                } = drawing
                {
                    if let Some((xml, saved)) = by_part.get(part_name.as_str()) {
                        chart_xml.clone_from(xml);
                        *anchor = saved.clone();
                    }
                }
            }
        }
    }

    fn charts_json(&self) -> Value {
        Value::Array(self.charts.iter().map(|c| c.to_json()).collect())
    }

    /// The compact snapshot of a command that only touches charts (Insert Chart, move, delete); the charts of the file are
    /// in it only when the command is about one of them (`loaded`).
    fn charts_scope_json(&self, loaded: bool) -> Value {
        let mut out = json!({
            "kind": "charts",
            "charts": self.charts_json(),
            "nextChartId": self.next_chart_id,
            "slicers": self.slicers.to_json(),
            "dirtySheets": self.dirty_sheets.iter().copied().collect::<Vec<_>>(),
        });
        if loaded {
            out["loadedCharts"] = self.loaded_charts_json();
        }
        out
    }

    /// The compact snapshot of a sheet-settings edit: the named sheets' views and page layouts, and
    /// the dirty-sheet set.
    fn settings_scope_json(&self, scopes: &[EditScope]) -> Value {
        let sheets: Vec<Value> = scopes
            .iter()
            .filter_map(|s| match s {
                EditScope::Parts { sheet, .. } => self.sheets.get(*sheet as usize).map(|sh| {
                    json!({
                        "sheet": sheet,
                        "view": view_to_snap(&sh.view),
                        "pageLayout": sh.page_layout.to_snap(),
                    })
                }),
                _ => None,
            })
            .collect();
        json!({
            "kind": "settings",
            "sheets": sheets,
            "dirtySheets": self.dirty_sheets.iter().copied().collect::<Vec<_>>(),
        })
    }

    /// Put the views, page layouts and the dirty-sheet set back; everything is parsed before the
    /// host changes.
    fn apply_settings_scope_json(&mut self, v: &Value) -> Result<(), String> {
        let mut sheets = Vec::new();
        for entry in req_array(v, "sheets")? {
            let sheet = req_u32(entry, "sheet")? as usize;
            if sheet >= self.sheets.len() {
                return Err(format!("settings sheet {sheet} out of range"));
            }
            let view = view_from_snap(req(entry, "view")?)?;
            let layout = crate::page_layout::PageLayout::from_snap(req(entry, "pageLayout")?)?;
            sheets.push((sheet, view, layout));
        }
        let dirty = req_array(v, "dirtySheets")?
            .iter()
            .map(|x| {
                x.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or("dirtySheets entry is not a number")
            })
            .collect::<Result<BTreeSet<u32>, _>>()?;
        for (sheet, view, layout) in sheets {
            self.sheets[sheet].view = view;
            self.sheets[sheet].page_layout = layout;
        }
        self.dirty_sheets = dirty;
        Ok(())
    }

    /// Put the chart list back from a snapshot; `dirtySheets` is restored only by the compact
    /// chart snapshot (the full one restores it with the rest of the workbook state).
    fn apply_charts_json(&mut self, v: &Value) -> Result<(), String> {
        let plan = Self::parse_charts(v)?;
        if v.get("loadedCharts").is_some() {
            let loaded = Self::parse_loaded_charts(v)?;
            self.apply_loaded_charts(loaded);
        }
        self.apply_charts(plan);
        Ok(())
    }

    /// Read the chart list out of a snapshot without touching the host.
    fn parse_charts(v: &Value) -> Result<ChartsPlan, String> {
        let list = v
            .get("charts")
            .and_then(Value::as_array)
            .ok_or("snapshot missing charts")?
            .iter()
            .map(super::chart::InsertedChart::from_json)
            .collect::<Result<Vec<_>, _>>()?;
        let next = v
            .get("nextChartId")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("snapshot missing nextChartId")?;
        let slicers = super::slicers::Slicers::parse(req(v, "slicers")?)?;
        let dirty = if v.get("kind").and_then(Value::as_str) == Some("charts") {
            Some(
                v.get("dirtySheets")
                    .and_then(Value::as_array)
                    .ok_or("snapshot missing dirtySheets")?
                    .iter()
                    .map(|x| {
                        x.as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .ok_or("snapshot dirtySheets entry is not a number")
                    })
                    .collect::<Result<BTreeSet<u32>, _>>()?,
            )
        } else {
            None
        };
        Ok((list, next, dirty, slicers))
    }

    fn apply_charts(&mut self, (list, next, dirty, slicers): ChartsPlan) {
        if let Some(dirty) = dirty {
            self.dirty_sheets = dirty;
        }
        self.charts = list;
        self.next_chart_id = next;
        self.refresh_charts();
        self.put_slicers(slicers);
    }
}

fn req<'a>(v: &'a Value, key: &str) -> Result<&'a Value, String> {
    v.get(key).ok_or_else(|| format!("snapshot missing {key}"))
}

fn req_array<'a>(v: &'a Value, key: &str) -> Result<&'a [Value], String> {
    req(v, key)?
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("snapshot {key} is not an array"))
}

fn req_bool(v: &Value, key: &str) -> Result<bool, String> {
    req(v, key)?
        .as_bool()
        .ok_or_else(|| format!("snapshot {key} is not a boolean"))
}

fn req_u32(v: &Value, key: &str) -> Result<u32, String> {
    req(v, key)?
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| format!("snapshot {key} is not a number"))
}

/// A `[a, b, c]` triple of numbers.
fn triple(v: &Value, what: &str) -> Result<(u32, u32, u32), String> {
    let bad = || format!("{what} entry must be [sheet,r,c]");
    let arr = v.as_array().filter(|a| a.len() == 3).ok_or_else(bad)?;
    let n = |i: usize| {
        arr[i]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(bad)
    };
    Ok((n(0)?, n(1)?, n(2)?))
}

/// Reads `axisShifts`, which both snapshot writers always emit (possibly empty); a malformed
/// entry or band is an error.
fn parse_axis_shifts(v: &Value) -> Result<Vec<AxisShiftRecord>, String> {
    req_array(v, "axisShifts")?
        .iter()
        .map(|entry| {
            if !entry.is_object() {
                return Err("axisShifts entry must be an object".to_owned());
            }
            let count = req(entry, "count")?
                .as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .ok_or("axisShifts count is not a number")?;
            Ok(AxisShiftRecord {
                sheet: req_u32(entry, "sheet")?,
                row: req_bool(entry, "row")?,
                at: req_u32(entry, "at")?,
                count,
                band: band_from_json(entry.get("band"))?,
                rect: super::move_cells::MoveRect::from_json(req(entry, "rect")?)?,
            })
        })
        .collect()
}

/// Reads `cfCopies`, which both snapshot writers always emit (possibly empty).
fn parse_cf_copies(v: &Value) -> Result<Vec<CfCopyRecord>, String> {
    req_array(v, "cfCopies")?
        .iter()
        .map(|entry| {
            if !entry.is_object() {
                return Err("cfCopies entry must be an object".to_owned());
            }
            Ok(CfCopyRecord {
                at: req_u32(entry, "at")?,
                rect: super::move_cells::MoveRect::from_json(req(entry, "rect")?)?
                    .ok_or("cfCopies rect is null")?,
            })
        })
        .collect()
}

/// The dirty and stale bookkeeping both snapshot kinds carry. Every field is required: both
/// writers emit all of them (empty when there is nothing), so an absent one is a corrupt snapshot.
struct BookState {
    touched: MarksThen,
    dirty_sheets: BTreeSet<u32>,
    styles_dirty: bool,
    workbook_dirty: bool,
    all_formulas_stale: bool,
    dirty_precedents: MarksThen,
    stale: BTreeMap<u32, BTreeSet<(u32, u32)>>,
    axis_shifts: Vec<AxisShiftRecord>,
    cf_copies: Vec<CfCopyRecord>,
}

/// Which cells were marked: a link of the chain, or the whole list (a whole-workbook snapshot).
enum MarksThen {
    Link(Arc<Link>),
    All(CellMarks),
}

impl MarksThen {
    fn parse(v: &Value, key: &str, link: Option<&Arc<Link>>) -> Result<Self, String> {
        if let Some(link) = link {
            return Ok(Self::Link(Arc::clone(link)));
        }
        let all = req_array(v, key)?.iter().map(|t| triple(t, key));
        all.collect::<Result<_, _>>().map(Self::All)
    }

    fn restore(self, marks: &mut CellMarks) {
        match self {
            Self::Link(link) => marks.go_to(&link),
            Self::All(all) => *marks = all,
        }
    }
}

/// What a cell-scoped snapshot holds beside its JSON: lists that can be as long as the sheet.
struct SharedParts {
    touched: Arc<Link>,
    precedents: Arc<Link>,
    /// The row records of the sheets whose rows or filter are in scope.
    rows: Vec<(usize, BTreeMap<u32, RowInfo>)>,
}

impl SharedParts {
    fn rows_of(&self, sheet: usize) -> Result<BTreeMap<u32, RowInfo>, String> {
        let rows = self.rows.iter().find(|(s, _)| *s == sheet);
        rows.map(|(_, r)| r.clone())
            .ok_or_else(|| format!("snapshot lacks the rows of sheet {sheet}"))
    }
}

fn parse_book_state(v: &Value, shared: Option<&SharedParts>) -> Result<BookState, String> {
    let touched = MarksThen::parse(v, "touched", shared.map(|s| &s.touched))?;
    let dirty_sheets = req_array(v, "dirtySheets")?
        .iter()
        .map(|x| {
            x.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or("dirtySheets entry is not a number")
        })
        .collect::<Result<_, _>>()?;
    let dirty_precedents = MarksThen::parse(v, "dirtyPrecedents", shared.map(|s| &s.precedents))?;
    let mut stale = BTreeMap::new();
    for (key, cells) in req(v, "stale")?
        .as_object()
        .ok_or("snapshot stale is not an object")?
    {
        let sheet: u32 = key.parse().map_err(|_| format!("bad stale sheet {key}"))?;
        let set = cells
            .as_array()
            .ok_or("stale entry is not an array")?
            .iter()
            .map(|pair| {
                let bad = || "stale entry must be [row,col]".to_owned();
                let pair = pair.as_array().filter(|p| p.len() == 2).ok_or_else(bad)?;
                let n = |i: usize| {
                    pair[i]
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or_else(bad)
                };
                Ok((n(0)?, n(1)?))
            })
            .collect::<Result<BTreeSet<_>, String>>()?;
        stale.insert(sheet, set);
    }
    Ok(BookState {
        touched,
        dirty_sheets,
        styles_dirty: req_bool(v, "stylesDirty")?,
        workbook_dirty: req_bool(v, "workbookDirty")?,
        all_formulas_stale: req_bool(v, "allFormulasStale")?,
        dirty_precedents,
        stale,
        axis_shifts: parse_axis_shifts(v)?,
        cf_copies: parse_cf_copies(v)?,
    })
}

impl XlsxHost {
    /// After a restore of the cells in `restored`: a complete table takes their formulas, anything else
    /// (a build still under way counts cells by position) starts over.
    fn restore_stale_table(&mut self, restored: &[crate::write::RestoredFormula]) {
        if !self.stale_table.is_complete() {
            self.stale_table.reset();
            return;
        }
        let names: Vec<&str> = self.sheets.iter().map(|s| s.name.as_str()).collect();
        self.stale_table
            .replace_many(&mut self.ref_cache, &names, restored);
    }

    fn apply_book_state(&mut self, book: BookState) {
        book.touched.restore(&mut self.touched);
        self.style_cache.clear();
        self.dirty_sheets = book.dirty_sheets;
        self.styles_dirty = book.styles_dirty;
        self.workbook_dirty = book.workbook_dirty;
        self.all_formulas_stale = book.all_formulas_stale;
        book.dirty_precedents.restore(&mut self.dirty_precedents);
        self.stale = book.stale;
        self.axis_shifts = book.axis_shifts;
        self.cf_copies = book.cf_copies;
    }
}

impl EditHost for XlsxHost {
    fn capture(&self, scopes: &[EditScope]) -> Result<HostSnapshot, EditError> {
        let not_taken = |e: serde_json::Error| {
            EditError::refused(
                "snapshot_failed",
                format!("workbook snapshot not taken: {e}"),
            )
        };
        // ADR 0003: xlsx history is scoped before/after. Full-workbook JSON per
        // setCellInput was ~64MiB×2 on cells_1m and trapped the WASM 4GiB ceiling
        // by edit ~22. Cell-scoped snaps keep undo correct without cloning the grid.
        let json = if scopes_are_chart_only(scopes) {
            let loaded = scopes.iter().any(|s| {
                matches!(s, EditScope::Parts { parts, .. } if parts.iter().any(|p| p == FILE_CHARTS_SCOPE))
            });
            self.charts_scope_json(loaded)
        } else if scopes_are_settings_only(scopes) {
            self.settings_scope_json(scopes)
        } else if scopes_are_cell_local(scopes) {
            let json = self.cells_scope_json(scopes);
            let shared = Arc::new(self.shared_parts(scopes));
            return serde_json::to_vec(&json)
                .map(|bytes| HostSnapshot(bytes, Some(shared)))
                .map_err(not_taken);
        } else {
            let cells = SharedCells(self.sheets.iter().map(|s| s.cells.clone()).collect());
            let json = self.state_json_with(false);
            return serde_json::to_vec(&json)
                .map(|bytes| HostSnapshot(bytes, Some(std::sync::Arc::new(cells))))
                .map_err(not_taken);
        };
        serde_json::to_vec(&json)
            .map(HostSnapshot::bytes)
            .map_err(not_taken)
    }

    fn restore(&mut self, snap: &HostSnapshot) -> Result<(), EditError> {
        let refuse = |what: &str, why: String| {
            EditError::refused(
                "restore_failed",
                format!("{what} snapshot unreadable: {why}"),
            )
        };
        if snap.0.is_empty() {
            return Err(refuse("workbook", "empty snapshot".into()));
        }
        let v = serde_json::from_slice::<Value>(&snap.0)
            .map_err(|e| refuse("workbook", e.to_string()))?;
        self.restored_whole = false;
        match v.get("kind").and_then(|k| k.as_str()) {
            Some("charts") => self.apply_charts_json(&v).map_err(|e| refuse("chart", e)),
            Some("settings") => self
                .apply_settings_scope_json(&v)
                .map_err(|e| refuse("sheet settings", e)),
            Some("cells") => {
                let shared = snap.shared_value();
                let shared = shared.and_then(|value| value.downcast_ref::<SharedParts>());
                self.apply_cells_scope_json(&v, shared)
                    .map_err(|e| refuse("cell", e))
            }
            _ => {
                let shared = snap
                    .shared_value()
                    .and_then(|value| value.downcast_ref::<SharedCells>());
                self.apply_state_json(&v, shared)
                    .map_err(|e| refuse("state", e))?;
                // Only after a successful whole-workbook restore (#1078).
                self.recalc_all = true;
                self.restored_whole = true;
                Ok(())
            }
        }
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }

    fn as_any_ref(&self) -> &dyn Any {
        self
    }
}

/// `EditScope::Parts` entry that selects the compact chart-only snapshot.
pub const CHARTS_SCOPE: &str = "xl/charts";
/// The same for a command on a chart that came with the file.
pub const FILE_CHARTS_SCOPE: &str = "xl/charts/loaded";

/// `EditScope::Parts` tag for a command that also changes the slicers.
pub const SLICERS_PART: &str = "slicers";

/// True when the only scope is the chart set (Insert Chart, move, resize, delete).
fn scopes_are_chart_only(scopes: &[EditScope]) -> bool {
    !scopes.is_empty()
        && scopes.iter().all(
            |s| matches!(s, EditScope::Parts { parts, .. } if parts.iter().all(|p| p == CHARTS_SCOPE || p == FILE_CHARTS_SCOPE)),
        )
}

/// `EditScope::Parts` tag for an edit of one sheet's view or page setup only (View > Show, zoom,
/// freeze panes, the Page Layout tab): the undo snapshot is that sheet's `sheetView` and page
/// layout, not the whole workbook.
pub const SETTINGS_PART: &str = "sheetSettings";

/// True when every scope names only sheet settings.
fn scopes_are_settings_only(scopes: &[EditScope]) -> bool {
    !scopes.is_empty()
        && scopes.iter().all(|s| {
            matches!(s, EditScope::Parts { parts, .. } if !parts.is_empty() && parts.iter().all(|p| p == SETTINGS_PART))
        })
}

/// True when every scope is cell-local (Cells / Meta) — safe for compact snaps.
fn scopes_are_cell_local(scopes: &[EditScope]) -> bool {
    let filter_part = |s: &EditScope| matches!(s, EditScope::Parts { parts, .. } if parts.iter().any(|p| p == FILTER_PART || p == DV_PART || p == SIZES_PART || p == LINK_PART || p == SPARK_PART || p == NOTES_PART || p == LAYOUT_PART || p == TABLES_PART || p == TABLE_FILTER_PART || p == SLICERS_PART));
    !scopes.is_empty()
        && scopes
            .iter()
            .all(|s| matches!(s, EditScope::Cells { .. } | EditScope::Meta) || filter_part(s))
        && scopes
            .iter()
            .any(|s| matches!(s, EditScope::Cells { .. }) || filter_part(s))
}

/// `EditScope::Parts` tag for an edit of one sheet's row visibility and AutoFilter only.
/// See [`XlsxHost::cf_checkpoint`].
pub struct CfCheckpoint {
    index: u32,
    id: u32,
    base: Option<Vec<crate::model::ConditionalFormat>>,
    ops: Option<Vec<CfOp>>,
    model: Vec<crate::model::ConditionalFormat>,
    dirty: bool,
}

pub const FILTER_PART: &str = "autoFilter";

/// `EditScope::Parts` tag for an edit of one sheet's column widths, row heights, hidden rows and columns and
/// default sizes (and, beside a whole row or column `Cells` scope, its row and column styles): the undo snapshot
/// is that sheet's column and row records, not the whole workbook.
pub const LAYOUT_PART: &str = "layout";

/// `EditScope::Parts` tag for an edit of one sheet's data validations only.
pub const DV_PART: &str = "dataValidations";

/// `EditScope::Parts` tag for an edit of one sheet's hyperlinks (with the cell it names).
pub const LINK_PART: &str = "hyperlinks";

/// `EditScope::Parts` tag for an edit of one sheet's sparklines.
pub const SPARK_PART: &str = "sparklines";

/// `EditScope::Parts` tag for an edit of one sheet's notes (insert, edit, delete, show, or a paste that copies them).
pub const NOTES_PART: &str = "notes";

/// `EditScope::Parts` tag for an edit of one sheet's tables: their ranges, names, columns and options.
pub const TABLES_PART: &str = "tables";
/// The same for an edit that changes only what a table filters by: no formula reads that, only which rows it hides.
pub const TABLE_FILTER_PART: &str = "tableFilter";

/// Parses `R{row}C{col}` (replay scopes) or A1-style ranges.
pub(crate) fn parse_edit_scope_range(s: &str) -> Option<CellRange> {
    let trimmed = s.trim();
    if let Some(rest) = trimmed
        .strip_prefix('R')
        .or_else(|| trimmed.strip_prefix('r'))
    {
        if let Some((r, c)) = rest.split_once('C').or_else(|| rest.split_once('c')) {
            let row: u32 = r.parse().ok()?;
            let col: u32 = c.parse().ok()?;
            return Some(CellRange {
                start: CellAddress { row, col },
                end: CellAddress { row, col },
            });
        }
    }
    crate::address::parse_range(trimmed)
}

fn point_in_edit_range(row: u32, col: u32, range: &CellRange) -> bool {
    row >= range.start.row && row <= range.end.row && col >= range.start.col && col <= range.end.col
}

fn dump_value_for_edit_snap(value: &DumpCellValue) -> Value {
    match value {
        DumpCellValue::Number(n) => crate::model::js_num(*n),
        DumpCellValue::NumberRaw(s) => s
            .parse::<f64>()
            .map(crate::model::js_num)
            .unwrap_or_else(|_| Value::String(s.to_string())),
        other => other.to_json(),
    }
}

/// Every sheet's cells, in sheet order, held beside a whole-workbook undo snapshot.
struct SharedCells(Vec<Vec<DumpCell>>);

fn dump_cell_to_snap(cell: &DumpCell) -> Value {
    cell.to_json()
}

fn dump_cell_from_snap(v: &Value) -> Result<DumpCell, String> {
    let obj = object(v, "dump cell")?;
    let row = req_u32(v, "r")?;
    let col = req_u32(v, "c")?;
    // Both writers always emit `v` (null for an empty cell). A number that is not finite is written
    // as null, so null stays accepted.
    let value = match obj.get("v").ok_or("cell missing v")? {
        Value::Null => DumpCellValue::Null,
        Value::Bool(b) => DumpCellValue::Bool(*b),
        Value::Number(n) => {
            DumpCellValue::Number(n.as_f64().ok_or("cell number is not representable")?)
        }
        Value::String(s) => {
            if let Some(raw) = s.strip_prefix("__NUM__:") {
                DumpCellValue::NumberRaw(raw.into())
            } else {
                DumpCellValue::String(s.as_str().into())
            }
        }
        Value::Object(m) if m.contains_key("error") => DumpCellValue::Error(
            m["error"]
                .as_str()
                .ok_or("cell error value is not text")?
                .into(),
        ),
        other => return Err(format!("unsupported cell value {other}")),
    };
    // The keys below are written only when set, so absence is fine and a wrong type is not.
    let array_range = obj
        .get("arrayRange")
        .map(cell_range_from_json)
        .transpose()?;
    let spill_anchor = obj
        .get("spillAnchor")
        .map(cell_address_from_json)
        .transpose()?;
    let type_tag = match opt_str(v, "t")? {
        None => None,
        Some(t) => Some(
            crate::model::DumpTypeTag::from_attr(&t)
                .ok_or_else(|| format!("cell type {t:?} is unknown"))?,
        ),
    };
    // Written only when the cell has runs.
    let rich_text = obj.get("richText").map(rich_text_from_snap).transpose()?;
    Ok(DumpCell {
        row,
        col,
        value,
        type_tag,
        formula: opt_str(v, "f")?,
        style_id: opt_u32(v, "s")?,
        ext: crate::model::DumpCellExt {
            rich_text,
            array_range,
            legacy_formula: opt_bool(v, "legacyFormula")?,
            dynamic_array: opt_bool(v, "dynamicArray")?,
            spill_anchor,
            cell_metadata: opt_u32(v, "cellMetadata")?,
            value_metadata: opt_u32(v, "valueMetadata")?,
        }
        .into_box(),
    })
}

fn view_to_snap(view: &SheetView) -> Value {
    let mut m = Map::new();
    m.insert("showGridLines".into(), Value::Bool(view.show_grid_lines));
    m.insert("showHeaders".into(), Value::Bool(view.show_headers));
    m.insert("showZeros".into(), Value::Bool(view.show_zeros));
    m.insert("rightToLeft".into(), Value::Bool(view.right_to_left));
    m.insert("zoom".into(), crate::model::js_num(view.zoom));
    if let Some(freeze) = &view.freeze {
        m.insert(
            "freeze".into(),
            json!({
                "rows": freeze.rows,
                "cols": freeze.cols,
                "originRow": freeze.origin_row,
                "originCol": freeze.origin_col,
            }),
        );
    }
    if let Some(top) = &view.top_left {
        m.insert("topLeft".into(), json!({ "row": top.row, "col": top.col }));
    }
    if let Some(selection) = &view.selection {
        m.insert(
            "selection".into(),
            json!({
                "active": { "row": selection.active.row, "col": selection.active.col },
                "anchor": { "row": selection.anchor.row, "col": selection.anchor.col },
                "ranges": selection.ranges.iter().map(CellRange::to_json).collect::<Vec<_>>(),
            }),
        );
    }
    if let Some(show) = view.show_formulas {
        m.insert("showFormulas".into(), Value::Bool(show));
    }
    if let Some(id) = view.grid_color_id {
        m.insert("gridColorId".into(), json!(id));
    }
    Value::Object(m)
}

fn view_from_snap(v: &Value) -> Result<SheetView, String> {
    object(v, "view")?;
    // `view_to_snap` always writes the first five; the rest only when set.
    let mut view = crate::sheet_props::default_sheet_view();
    view.show_grid_lines = req_bool(v, "showGridLines")?;
    view.show_headers = req_bool(v, "showHeaders")?;
    view.show_zeros = req_bool(v, "showZeros")?;
    view.right_to_left = req_bool(v, "rightToLeft")?;
    view.zoom = req_f64(v, "zoom")?;
    if let Some(f) = v.get("freeze") {
        object(f, "freeze")?;
        let count = |key: &str| -> Result<u32, String> {
            req_u32(f, key).map_err(|_| format!("freeze.{key} must be a count"))
        };
        view.freeze = Some(FreezePane {
            rows: count("rows")?,
            cols: count("cols")?,
            origin_row: count("originRow")?,
            origin_col: count("originCol")?,
        });
    }
    view.top_left = v.get("topLeft").map(cell_address_from_json).transpose()?;
    view.selection = v.get("selection").map(selection_from_snap).transpose()?;
    view.show_formulas = opt_bool(v, "showFormulas")?;
    view.grid_color_id = opt_u32(v, "gridColorId")?;
    Ok(view)
}

fn selection_from_snap(v: &Value) -> Result<SheetSelection, String> {
    object(v, "selection")?;
    // `view_to_snap` writes `active`, `anchor` and `ranges` together.
    Ok(SheetSelection {
        active: cell_address_from_json(v.get("active").ok_or("selection missing active")?)?,
        anchor: cell_address_from_json(v.get("anchor").ok_or("selection missing anchor")?)?,
        ranges: req_array(v, "ranges")?
            .iter()
            .map(cell_range_from_json)
            .collect::<Result<Vec<_>, _>>()?,
    })
}

fn hyperlink_to_snap(link: &HyperlinkInfo) -> Value {
    let mut m = Map::new();
    m.insert("range".into(), link.range.to_json());
    if let Some(tooltip) = &link.tooltip {
        m.insert("tooltip".into(), Value::String(tooltip.clone()));
    }
    if let Some(target) = &link.target {
        m.insert("target".into(), Value::String(target.clone()));
    }
    if let Some(location) = &link.location {
        m.insert("location".into(), Value::String(location.clone()));
    }
    Value::Object(m)
}

fn hyperlink_from_snap(v: &Value) -> Result<HyperlinkInfo, String> {
    object(v, "hyperlink")?;
    // `hyperlink_to_snap` writes `range` always and the three texts only when set.
    Ok(HyperlinkInfo {
        range: cell_range_from_json(v.get("range").ok_or("hyperlink missing range")?)?,
        tooltip: opt_str(v, "tooltip")?,
        target: opt_str(v, "target")?,
        location: opt_str(v, "location")?,
    })
}

/// The `band` of a serialized axis shift: absent or null for a whole row / column, else `[first, last]`.
fn band_from_json(v: Option<&Value>) -> Result<Option<(u32, u32)>, String> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(pair)) if pair.len() == 2 => {
            let end = |x: &Value| {
                x.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| "axis shift band must be two column or row indexes".to_owned())
            };
            Ok(Some((end(&pair[0])?, end(&pair[1])?)))
        }
        Some(_) => Err("axis shift band must be [first, last]".into()),
    }
}

pub(super) fn validation_to_snap(rule: &DataValidation) -> Value {
    let mut m = Map::new();
    m.insert(
        "ranges".into(),
        Value::Array(rule.ranges.iter().map(CellRange::to_json).collect()),
    );
    m.insert("type".into(), Value::String(rule.validation_type.clone()));
    if let Some(show) = rule.show_drop_down {
        m.insert("showDropDown".into(), Value::Bool(show));
    }
    for (key, v) in [
        ("operator", &rule.operator),
        ("errorStyle", &rule.error_style),
        ("errorTitle", &rule.error_title),
        ("error", &rule.error),
        ("promptTitle", &rule.prompt_title),
        ("prompt", &rule.prompt),
        ("formula1", &rule.formula1),
        ("formula2", &rule.formula2),
    ] {
        if let Some(text) = v {
            m.insert(key.into(), Value::String(text.clone()));
        }
    }
    for (key, on) in [
        ("fromExt", rule.from_ext),
        ("allowBlank", rule.allow_blank),
        ("showInputMessage", rule.show_input_message),
        ("showErrorMessage", rule.show_error_message),
    ] {
        if on {
            m.insert(key.into(), Value::Bool(true));
        }
    }
    Value::Object(m)
}

pub(super) fn validation_from_snap(v: &Value) -> Result<DataValidation, String> {
    object(v, "data validation")?;
    // `validation_to_snap` always writes `ranges` and `type`; every other key only when set, and
    // the four flags only when true (absent is false).
    Ok(DataValidation {
        ranges: req_array(v, "ranges")?
            .iter()
            .map(cell_range_from_json)
            .collect::<Result<Vec<_>, _>>()?,
        validation_type: req_str(v, "type")?,
        show_drop_down: opt_bool(v, "showDropDown")?,
        operator: opt_str(v, "operator")?,
        allow_blank: opt_bool(v, "allowBlank")?.unwrap_or(false),
        show_input_message: opt_bool(v, "showInputMessage")?.unwrap_or(false),
        show_error_message: opt_bool(v, "showErrorMessage")?.unwrap_or(false),
        error_style: opt_str(v, "errorStyle")?,
        error_title: opt_str(v, "errorTitle")?,
        error: opt_str(v, "error")?,
        prompt_title: opt_str(v, "promptTitle")?,
        prompt: opt_str(v, "prompt")?,
        formula1: opt_str(v, "formula1")?,
        formula2: opt_str(v, "formula2")?,
        from_ext: opt_bool(v, "fromExt")?.unwrap_or(false),
    })
}

fn note_to_snap(n: &crate::notes::Note) -> Value {
    json!({
        "row": n.row,
        "col": n.col,
        "author": n.author,
        "xml": n.xml,
        "visible": n.visible,
        "shapeAt": n.shape_at.map(|(r, c)| json!([r, c])),
        "thread": n.thread.as_ref().map(|t| json!({
            "done": t.done,
            "messages": t.messages.iter().map(|m| json!({
                "id": m.id, "person": m.person, "author": m.author, "when": m.when, "text": m.text, "xml": m.xml,
            })).collect::<Vec<_>>(),
        })),
    })
}

fn thread_from_snap(v: &Value) -> Result<crate::threads::Thread, String> {
    object(v, "thread")?;
    Ok(crate::threads::Thread {
        done: req_bool(v, "done")?,
        messages: req_array(v, "messages")?
            .iter()
            .map(|m| {
                Ok(crate::threads::ThreadMessage {
                    id: req_str(m, "id")?,
                    person: req_str(m, "person")?,
                    author: req_str(m, "author")?,
                    when: req_str(m, "when")?,
                    text: req_str(m, "text")?,
                    xml: match req(m, "xml")? {
                        Value::Null => None,
                        _ => Some(req_str(m, "xml")?),
                    },
                })
            })
            .collect::<Result<_, String>>()?,
    })
}

fn note_from_snap(v: &Value) -> Result<crate::notes::Note, String> {
    object(v, "note")?;
    // `shapeAt` is null for a note made this session, and always present.
    let shape_at = match req(v, "shapeAt")? {
        Value::Null => None,
        Value::Array(p) if p.len() == 2 => match (p[0].as_u64(), p[1].as_u64()) {
            (Some(r), Some(c)) => Some((
                u32::try_from(r).map_err(|_| "note shapeAt row too large".to_owned())?,
                u32::try_from(c).map_err(|_| "note shapeAt column too large".to_owned())?,
            )),
            _ => return Err("snapshot note shapeAt is not two numbers".into()),
        },
        _ => return Err("snapshot note shapeAt is not null or [row, col]".into()),
    };
    Ok(crate::notes::Note {
        row: req_u32(v, "row")?,
        col: req_u32(v, "col")?,
        author: req_str(v, "author")?,
        xml: req_str(v, "xml")?,
        visible: req_bool(v, "visible")?,
        shape_at,
        thread: match req(v, "thread")? {
            Value::Null => None,
            t => Some(thread_from_snap(t)?),
        },
    })
}

fn cell_address_from_json(v: &Value) -> Result<CellAddress, String> {
    object(v, "address")?;
    Ok(CellAddress {
        row: req_u32(v, "row")?,
        col: req_u32(v, "col")?,
    })
}

fn cell_range_from_json(v: &Value) -> Result<CellRange, String> {
    object(v, "range")?;
    Ok(CellRange {
        start: cell_address_from_json(v.get("start").ok_or("range missing start")?)?,
        end: cell_address_from_json(v.get("end").ok_or("range missing end")?)?,
    })
}

fn defined_name_from_json(v: &Value) -> Result<DefinedName, String> {
    object(v, "defined name")?;
    // `DefinedName::to_json` always writes `name` and `formula`, the rest only when set
    // (`hidden` only when true).
    Ok(DefinedName {
        name: req_str(v, "name")?,
        formula: req_str(v, "formula")?,
        local_sheet: opt_u32(v, "localSheet")?,
        hidden: opt_bool(v, "hidden")?,
        comment: opt_str(v, "comment")?,
    })
}

fn column_info_from_json(v: &Value) -> Result<ColumnInfo, String> {
    object(v, "column")?;
    // `ColumnInfo::to_json` always writes `min` and `max`, the rest only when set.
    Ok(ColumnInfo {
        min: req_u32(v, "min")?,
        max: req_u32(v, "max")?,
        width: opt_f64(v, "width")?,
        custom_width: opt_bool(v, "customWidth")?,
        hidden: opt_bool(v, "hidden")?,
        style_id: opt_u32(v, "styleId")?,
        outline_level: opt_f64(v, "outlineLevel")?,
        collapsed: opt_bool(v, "collapsed")?,
        best_fit: opt_bool(v, "bestFit")?,
    })
}

fn row_info_from_json(v: &Value) -> Result<(u32, RowInfo), String> {
    object(v, "rowInfo")?;
    // The snapshot writers add `row` to `RowInfo::to_json`, which writes the rest only when set.
    Ok((
        req_u32(v, "row")?,
        RowInfo {
            height: opt_f64(v, "height")?,
            custom_height: opt_bool(v, "customHeight")?,
            hidden: opt_bool(v, "hidden")?,
            style_id: opt_u32(v, "styleId")?,
            outline_level: opt_f64(v, "outlineLevel")?,
            collapsed: opt_bool(v, "collapsed")?,
        },
    ))
}

pub(crate) fn auto_filter_to_snap(af: &AutoFilter) -> Value {
    json!({
        "range": af.range.to_json(),
        "filterColumns": af.filter_columns.iter().map(|fc| {
            json!({
                "colId": fc.col_id,
                "hiddenButton": fc.hidden_button,
                "showButton": fc.show_button,
                "filters": fc.filters.as_ref().map(|fl| json!({
                    "blank": fl.blank,
                    "values": fl.values,
                })),
                "custom": fc.custom.as_ref().map(|c| json!({
                    "and": c.and,
                    "items": c.items.iter().map(|i| json!({ "operator": i.operator, "val": i.val })).collect::<Vec<_>>(),
                })),
                "rawXml": fc.raw_xml,
            })
        }).collect::<Vec<_>>(),
        "sortState": af.sort_state.as_ref().map(|ss| json!({
            "range": ss.range.to_json(),
            "conditions": ss.conditions.iter().map(|c| json!({
                "range": c.range.to_json(),
                "descending": c.descending,
            })).collect::<Vec<_>>(),
            "rawXml": ss.raw_xml,
        })),
    })
}

pub(crate) fn auto_filter_from_snap(v: &Value) -> Result<AutoFilter, String> {
    object(v, "autoFilter")?;
    // `auto_filter_to_snap` always writes `range`, `filterColumns` and `sortState` (null: none).
    let range = cell_range_from_json(v.get("range").ok_or("autoFilter missing range")?)?;
    let mut filter_columns = Vec::new();
    for c in req_array(v, "filterColumns")? {
        object(c, "filterColumn")?;
        // `hiddenButton`, `showButton`, `filters`, `custom` and `rawXml` are always written,
        // null when unset.
        let filters = match c.get("filters").ok_or("filterColumn missing filters")? {
            Value::Null => None,
            fv => {
                object(fv, "filters")?;
                Some(AutoFilterValues {
                    blank: req_bool(fv, "blank")?,
                    values: req_array(fv, "values")?
                        .iter()
                        .map(|x| {
                            x.as_str()
                                .map(str::to_owned)
                                .ok_or_else(|| "filter value is not text".to_owned())
                        })
                        .collect::<Result<_, _>>()?,
                })
            }
        };
        let custom = match c.get("custom").ok_or("filterColumn missing custom")? {
            Value::Null => None,
            cv => {
                object(cv, "customFilters")?;
                let items = req_array(cv, "items")?
                    .iter()
                    .map(|i| {
                        object(i, "custom filter")?;
                        Ok(CustomFilter {
                            operator: req_str(i, "operator")?,
                            val: req_str(i, "val")?,
                        })
                    })
                    .collect::<Result<_, String>>()?;
                Some(CustomFilters {
                    and: req_bool(cv, "and")?,
                    items,
                })
            }
        };
        filter_columns.push(FilterColumn {
            col_id: req_u32(c, "colId")?,
            hidden_button: nullable_bool(c, "hiddenButton")?,
            show_button: nullable_bool(c, "showButton")?,
            filters,
            custom,
            raw_xml: nullable_str(c, "rawXml")?,
        });
    }
    let sort_state = match req(v, "sortState")? {
        Value::Null => None,
        sv => {
            object(sv, "sortState")?;
            let conditions = req_array(sv, "conditions")?
                .iter()
                .map(|c| {
                    object(c, "sortCondition")?;
                    Ok(SortCondition {
                        range: cell_range_from_json(
                            c.get("range").ok_or("sortCondition missing range")?,
                        )?,
                        descending: req_bool(c, "descending")?,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            Some(SortState {
                range: cell_range_from_json(sv.get("range").ok_or("sortState missing range")?)?,
                conditions,
                raw_xml: nullable_str(sv, "rawXml")?,
            })
        }
    };
    Ok(AutoFilter {
        range,
        filter_columns,
        sort_state,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitro_xml_opc::edit::{
        ChangeKind, ChangeSet, EditHistory, EditSession, HistoryEntry, HistoryStep,
    };

    fn session_with_corrupt_before(
        corrupt: Vec<u8>,
    ) -> (EditSession<XlsxHost, EditHistory>, usize, HostSnapshot) {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let host = XlsxHost::open(&std::fs::read(path).expect("fixture")).expect("open");
        let cells = host.sheets[0].cells.len();
        let good = host.capture(&[EditScope::Workbook]).expect("capture");
        let mut session = EditSession::new(host, EditHistory::new());
        session.history.push(HistoryStep {
            label: "edit".into(),
            structural: false,
            entries: vec![HistoryEntry {
                before: HostSnapshot::bytes(corrupt),
                after: good.clone(),
            }],
            change: ChangeSet::new(ChangeKind::Cells, "edit"),
        });
        (session, cells, good)
    }

    #[test]
    fn catches_undo_of_an_unreadable_snapshot_succeeding_and_moving_history() {
        // Catches: restore dropping a corrupt or partial snapshot (`let _ =`, debug_assert only),
        // so undo reports success, the step moves to redo, and the workbook is left half restored.
        let partial_cells = br#"{"kind":"cells","cellPatches":[
            {"sheet":0,"row":0,"col":0,"cell":null},
            {"sheet":99,"row":0,"col":0,"cell":null}]}"#;
        let cases: [(&str, &[u8]); 4] = [
            ("not json", b"\x00not json"),
            ("empty", b""),
            ("state missing sheets", br#"{"styles":[]}"#),
            ("cells patch after a bad one", partial_cells),
        ];
        for (name, corrupt) in cases {
            let (mut session, cells, _) = session_with_corrupt_before(corrupt.to_vec());
            let err = session.undo().expect_err(name);
            assert_eq!(err.kind(), "restore_failed", "{name}");
            assert!(session.can_undo() && !session.can_redo(), "{name}");
            assert_eq!(session.undo_label(), Some("edit"), "{name}");
            assert_eq!(session.host.sheets[0].cells.len(), cells, "{name}");
        }
    }

    #[test]
    fn catches_redo_of_an_unreadable_snapshot_succeeding_and_moving_history() {
        // Catches: redo ignoring a restore failure and moving the step back onto the undo stack.
        let (session, _, good) = session_with_corrupt_before(b"x".to_vec());
        let mut step = session.history.done()[0].clone();
        step.entries[0].before = good;
        step.entries[0].after = HostSnapshot::bytes(b"x".to_vec());
        let mut session = EditSession::new(session.host, EditHistory::new());
        session.history.push(step);
        session.undo().expect("undo restores the good snapshot");
        let err = session.redo().expect_err("redo");
        assert_eq!(err.kind(), "restore_failed");
        assert!(session.can_redo() && !session.can_undo());
    }

    #[test]
    fn catches_failed_restore_leaving_the_workbook_half_restored() {
        // Catches: a state snapshot whose late sections (loaded charts, cf shifts) are bad
        // failing after the sheets, styles and active sheet were already replaced.
        let (session, _, good) = session_with_corrupt_before(Vec::new());
        let mut host = session.host;
        let mut v: Value = serde_json::from_slice(&good.0).expect("state json");
        v["activeSheet"] = json!(7);
        v["sheets"][0]["name"] = json!("Renamed");
        v["styles"] = json!([]);
        v.as_object_mut().expect("object").remove("loadedCharts");
        let active = host.workbook.active_sheet;
        let name = host.sheets[0].name.clone();
        let styles = host.workbook.styles.len();
        let err = host
            .restore(&HostSnapshot::bytes(serde_json::to_vec(&v).expect("json")))
            .expect_err("loadedCharts missing");
        assert_eq!(err.kind(), "restore_failed");
        assert_eq!(host.workbook.active_sheet, active);
        assert_eq!(host.sheets[0].name, name);
        assert_eq!(host.workbook.styles.len(), styles);
    }

    #[test]
    fn catches_malformed_snapshot_entries_being_skipped_instead_of_refused() {
        // Catches: tab colours, sheet renames, axis shifts and the dirty bookkeeping silently
        // dropping a malformed or missing entry, so a corrupt snapshot "restores" with parts gone.
        let (session, _, good) = session_with_corrupt_before(Vec::new());
        let mut host = session.host;
        let base: Value = serde_json::from_slice(&good.0).expect("state json");
        type Corrupt = fn(&mut Value);
        let cases: [(&str, Corrupt); 7] = [
            ("tab colour key", |v| {
                v["tabColors"] = json!({ "x": "FF0000" })
            }),
            ("tab colour value", |v| v["tabColors"] = json!({ "0": 5 })),
            ("sheet rename", |v| {
                v["sheetRenames"] = json!([["only one"]])
            }),
            ("axis shift", |v| {
                v["axisShifts"] = json!([{ "sheet": 0, "row": true, "at": 1 }])
            }),
            ("axis shift not an object", |v| v["axisShifts"] = json!([3])),
            ("missing touched", |v| {
                v.as_object_mut().expect("object").remove("touched");
            }),
            ("stale entry", |v| v["stale"] = json!({ "0": [[1]] })),
        ];
        for (name, corrupt) in cases {
            let mut v = base.clone();
            v["activeSheet"] = json!(7);
            v["sheets"][0]["name"] = json!("Renamed");
            corrupt(&mut v);
            let active = host.workbook.active_sheet;
            let renames = host.sheet_renames.clone();
            let err = host
                .restore(&HostSnapshot::bytes(serde_json::to_vec(&v).expect("json")))
                .expect_err(name);
            assert_eq!(err.kind(), "restore_failed", "{name}");
            assert_eq!(host.workbook.active_sheet, active, "{name}");
            assert_eq!(host.sheet_renames, renames, "{name}");
            assert_ne!(host.sheets[0].name, "Renamed", "{name}");
        }
    }
    fn rich_cell(row: u32, col: u32) -> DumpCell {
        use crate::model::{Color, Font, RichTextRun};
        let font = |bold, rgb: &str| Font {
            name: Some("Calibri".into()),
            size: Some(11.5),
            bold,
            italic: Some(true),
            underline: Some("single".into()),
            strike: Some(false),
            color: Some(Color {
                rgb: Some(rgb.into()),
                theme: Some(1.0),
                tint: Some(-0.25),
                indexed: None,
                auto: None,
            }),
            vert_align: Some("superscript".into()),
            family: Some(2.0),
            scheme: Some("minor".into()),
        };
        let mut cell = DumpCell::plain(row, col, DumpCellValue::String("ab c".into()));
        cell.set_rich_text(Some(vec![
            RichTextRun {
                text: "ab".into(),
                font: Some(font(Some(true), "FFFF0000")),
            },
            RichTextRun {
                text: " ".into(),
                font: None,
            },
            RichTextRun {
                text: "c".into(),
                font: Some(font(None, "FF00FF00")),
            },
        ]));
        cell
    }

    #[test]
    fn catches_undo_and_redo_dropping_rich_text_runs_of_a_cell() {
        // Catches: restore ignoring `richText`, so undoing an edit of a rich-text cell (cells scope)
        // or any workbook-scope step brings back its text without its runs and run fonts.
        use crate::edit::cells::write_value;
        let (session, _, _) = session_with_corrupt_before(Vec::new());
        let mut session = EditSession::new(session.host, EditHistory::new());
        session.host.sheets[0].upsert_dump_cell(rich_cell(1, 1));
        let runs = |h: &XlsxHost| {
            let c = h.sheets[0].cells.iter().find(|c| c.row == 1 && c.col == 1);
            c.map(|c| (c.value.clone(), c.rich_text().cloned()))
        };
        let original = runs(&session.host);
        assert!(original.as_ref().expect("cell").1.is_some());
        let scopes: [(&str, Vec<EditScope>); 2] = [
            (
                "cells",
                vec![EditScope::Cells {
                    sheet: 0,
                    ranges: vec!["B2".into()],
                }],
            ),
            ("workbook", vec![EditScope::Workbook]),
        ];
        for (name, scope) in scopes {
            session
                .run("edit", ChangeKind::Cells, scope, |h| {
                    write_value(h, 0, 1, 1, &crate::numfmt::CellValue::Text("new".into()))
                })
                .expect(name);
            let edited = runs(&session.host);
            assert_ne!(edited, original, "{name} edit changed the cell");
            session.undo().expect(name);
            assert_eq!(runs(&session.host), original, "{name} undo");
            session.redo().expect(name);
            assert_eq!(runs(&session.host), edited, "{name} redo");
            session.undo().expect(name);
            assert_eq!(runs(&session.host), original, "{name} undo again");
        }
    }

    /// A state snapshot of a workbook with an AutoFilter (custom criteria, value list, sort),
    /// a data validation and a cell with an error value, plus a cell-scoped snapshot over A1:B2.
    fn snapshots_with_leaves() -> (XlsxHost, Value, Value) {
        let (session, _, _) = session_with_corrupt_before(Vec::new());
        let mut host = session.host;
        let at = |row, col| CellAddress { row, col };
        let range = CellRange {
            start: at(0, 0),
            end: at(5, 1),
        };
        host.sheets[0].auto_filter = Some(AutoFilter {
            range: range.clone(),
            filter_columns: vec![
                FilterColumn {
                    col_id: 0,
                    hidden_button: None,
                    show_button: Some(true),
                    filters: Some(AutoFilterValues {
                        blank: true,
                        values: vec!["a".into()],
                    }),
                    custom: None,
                    raw_xml: None,
                },
                FilterColumn {
                    col_id: 1,
                    hidden_button: None,
                    show_button: None,
                    filters: None,
                    custom: Some(CustomFilters {
                        and: false,
                        items: vec![CustomFilter {
                            operator: "greaterThan".into(),
                            val: "5".into(),
                        }],
                    }),
                    raw_xml: None,
                },
            ],
            sort_state: Some(SortState {
                range: range.clone(),
                conditions: vec![SortCondition {
                    range: range.clone(),
                    descending: true,
                }],
                raw_xml: None,
            }),
        });
        host.sheets[0].data_validations = vec![DataValidation {
            ranges: vec![range.clone()],
            validation_type: "list".into(),
            show_drop_down: None,
            operator: None,
            allow_blank: true,
            show_input_message: false,
            show_error_message: false,
            error_style: None,
            error_title: None,
            error: None,
            prompt_title: None,
            prompt: None,
            formula1: Some("\"x,y\"".into()),
            formula2: None,
            from_ext: false,
        }];
        host.sheets[0].upsert_dump_cell(DumpCell::plain(0, 0, DumpCellValue::Error("#N/A".into())));
        host.sheets[0].upsert_dump_cell(rich_cell(1, 1));
        let state = host.state_json();
        let scope = EditScope::Cells {
            sheet: 0,
            ranges: vec!["A1:B2".into()],
        };
        let cells = host.cells_scope_json(&[scope]);
        (host, state, cells)
    }

    fn rich_cell_of(v: &mut Value) -> &mut Value {
        let cells = v["sheets"][0]["cells"].as_array_mut().expect("cells");
        let c = cells.iter_mut().find(|c| c.get("richText").is_some());
        c.expect("rich cell")
    }

    #[test]
    fn catches_malformed_leaf_values_being_restored_as_invented_defaults() {
        // Catches: a cell value, AutoFilter criterion, filter value list, validation type, view flag,
        // style part or cf shift list of a snapshot that is missing or the wrong type being filled with
        // a default ("equal", "", 0, "none", #VALUE!, false) and restored instead of refused.
        let (mut host, state, cells) = snapshots_with_leaves();
        let restore = |host: &mut XlsxHost, v: &Value| {
            let filter = EditScope::Parts {
                sheet: 0,
                parts: vec![FILTER_PART.into()],
            };
            let shared = host.shared_parts(&[filter]);
            let shared = (v["kind"] == "cells").then(|| Arc::new(shared) as _);
            let bytes = serde_json::to_vec(v).expect("json");
            host.restore(&HostSnapshot(bytes, shared))
        };
        // The unmodified snapshots are readable, so each refusal below is down to its corruption.
        restore(&mut host, &state).expect("state restores");
        restore(&mut host, &cells).expect("cells restore");

        type Corrupt = fn(&mut Value);
        let state_cases: [(&str, Corrupt); 18] = [
            ("rich text not a list", |v| {
                rich_cell_of(v)["richText"] = json!({})
            }),
            ("rich run text missing", |v| {
                rich_cell_of(v)["richText"][0]
                    .as_object_mut()
                    .expect("run")
                    .remove("text");
            }),
            ("rich run font not an object", |v| {
                rich_cell_of(v)["richText"][0]["font"] = json!("bold")
            }),
            ("rich run font flag", |v| {
                rich_cell_of(v)["richText"][2]["font"]["italic"] = json!("yes")
            }),
            ("cell error value", |v| {
                let cells = v["sheets"][0]["cells"].as_array_mut().expect("cells");
                let err = cells.iter_mut().find(|c| c["v"].get("error").is_some());
                err.expect("error cell")["v"] = json!({ "error": 5 });
            }),
            ("cell value missing", |v| {
                v["sheets"][0]["cells"][0]
                    .as_object_mut()
                    .expect("cell")
                    .remove("v");
            }),
            ("cell value is a list", |v| {
                v["sheets"][0]["cells"][0]["v"] = json!([1])
            }),
            ("cell type tag", |v| {
                v["sheets"][0]["cells"][0]["t"] = json!("bogus")
            }),
            ("criterion operator missing", |v| {
                v["sheets"][0]["autoFilter"]["filterColumns"][1]["custom"]["items"][0]
                    .as_object_mut()
                    .expect("item")
                    .remove("operator");
            }),
            ("criterion value not text", |v| {
                v["sheets"][0]["autoFilter"]["filterColumns"][1]["custom"]["items"][0]["val"] =
                    json!(5)
            }),
            ("criterion items missing", |v| {
                v["sheets"][0]["autoFilter"]["filterColumns"][1]["custom"]
                    .as_object_mut()
                    .expect("custom")
                    .remove("items");
            }),
            ("filter value not text", |v| {
                v["sheets"][0]["autoFilter"]["filterColumns"][0]["filters"]["values"] =
                    json!(["a", 3])
            }),
            ("filter blank missing", |v| {
                v["sheets"][0]["autoFilter"]["filterColumns"][0]["filters"]
                    .as_object_mut()
                    .expect("filters")
                    .remove("blank");
            }),
            ("sort descending missing", |v| {
                v["sheets"][0]["autoFilter"]["sortState"]["conditions"][0]
                    .as_object_mut()
                    .expect("condition")
                    .remove("descending");
            }),
            ("validation type missing", |v| {
                v["sheets"][0]["dataValidations"][0]
                    .as_object_mut()
                    .expect("validation")
                    .remove("type");
            }),
            ("view flag missing", |v| {
                v["sheets"][0]["view"]
                    .as_object_mut()
                    .expect("view")
                    .remove("showGridLines");
            }),
            ("style font missing", |v| {
                v["styles"][0]
                    .as_object_mut()
                    .expect("style")
                    .remove("font");
            }),
            ("cfShifts missing", |v| {
                v.as_object_mut().expect("object").remove("cfShifts");
            }),
        ];
        let cells_cases: [(&str, Corrupt); 4] = [
            ("patch rich run color", |v| {
                let p = v["cellPatches"].as_array_mut().expect("patches");
                let p = p.iter_mut().find(|p| p["cell"].get("richText").is_some());
                p.expect("rich patch")["cell"]["richText"][0]["font"]["color"]["tint"] =
                    json!("dark")
            }),
            ("patch cell value", |v| {
                v["cellPatches"][0]["cell"]["v"] = json!({ "error": null })
            }),
            ("patch criterion", |v| {
                v["sheetMeta"][0]["autoFilter"]["filterColumns"][1]["custom"]["items"][0]
                    ["operator"] = json!(null)
            }),
            ("patch cell type tag", |v| {
                v["cellPatches"][0]["cell"]["t"] = json!(7)
            }),
        ];
        let run = |host: &mut XlsxHost, name: &str, base: &Value, corrupt: Corrupt| {
            let mut v = base.clone();
            v["activeSheet"] = json!(7);
            corrupt(&mut v);
            let before = (host.workbook.active_sheet, host.sheets[0].cells.clone());
            let err = restore(host, &v).expect_err(name);
            assert_eq!(err.kind(), "restore_failed", "{name}");
            assert_eq!(host.workbook.active_sheet, before.0, "{name}");
            assert_eq!(host.sheets[0].cells, before.1, "{name}");
        };
        for (name, corrupt) in state_cases {
            run(&mut host, name, &state, corrupt);
        }
        // The cell-scoped snapshot carries the sheet's AutoFilter, as filter commands write it.
        let mut base = cells.clone();
        base["sheetMeta"] = json!([{
            "sheet": 0, "rowInfo": [], "autoFilter": state["sheets"][0]["autoFilter"],
        }]);
        restore(&mut host, &base).expect("cells with filter restore");
        for (name, corrupt) in cells_cases {
            run(&mut host, name, &base, corrupt);
        }
    }
}
