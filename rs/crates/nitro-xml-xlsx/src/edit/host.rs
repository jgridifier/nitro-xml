// SPDX-License-Identifier: MIT
//! Mutable xlsx edit host: workbook slice + parsed worksheets (#66).

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use nitro_xml_opc::edit::{EditHost, EditScope, HostSnapshot};
use serde_json::{json, Map, Value};

use crate::cf::author::{self as cf_author, CfOp};
use crate::model::{
    ActiveWorksheet, AutoFilter, AutoFilterValues, CellAddress, CellRange, ColumnInfo,
    CustomFilter, CustomFilters, DataValidation, DefinedName, DumpCell, DumpCellValue,
    FilterColumn, FreezePane, HyperlinkInfo, RowInfo, SheetSelection, SheetView, SortCondition,
    SortState, WorkbookSlice,
};
use crate::styles::style_at;
use crate::workbook::{load_workbook_meta, parse_all_worksheets};

use super::style_patch::cell_style_from_json;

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
    pub touched: BTreeSet<(u32, u32, u32)>,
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
    /// See [`Self::set_defer_stale`].
    defer_stale: bool,
    /// Value edits were taken while stale marking was deferred and not yet marked.
    stale_deferred: bool,
    /// Stale marking was deferred at some point, so history snapshots taken since may lack marks.
    deferred_marks_ever: bool,
    /// Value edits. Formula cells that read these addresses are stale.
    pub dirty_precedents: BTreeSet<(u32, u32, u32)>,
    /// Formula cells marked stale, keyed by sheet index.
    pub stale: BTreeMap<u32, BTreeSet<(u32, u32)>>,
    /// Row/column shifts applied since open, in order. Save uses this to move
    /// conditional-format `sqref`s that are still copied from the source part.
    pub axis_shifts: Vec<AxisShiftRecord>,
    /// Conditional-format model per sheet id as opened, kept once a sheet is first authored.
    pub cf_base: BTreeMap<u32, Vec<crate::model::ConditionalFormat>>,
    /// Authored conditional-format edits per sheet id, applied over `cf_base` and at save.
    pub cf_ops: BTreeMap<u32, Vec<CfOp>>,
    /// Every conditional-format model change a cell shift made, in order (never truncated; see [`CfShiftEntry`]).
    pub cf_shift_log: Vec<CfShiftEntry>,
    /// Indexes into `cf_shift_log` that are currently applied, in order.
    pub cf_shift_applied: Vec<usize>,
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
    /// Charts made by Insert Chart this session (#606); save writes them as chart parts.
    pub charts: Vec<super::chart::InsertedChart>,
    /// Next id for [`Self::charts`]; ids are never reused within a session.
    pub next_chart_id: u32,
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
}

impl XlsxHost {
    /// Read the table / autofilter ranges from the source package; a cell shift needs them.
    pub fn load_carried(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.carried = Some(super::carried::scan(bytes, &self.sheets)?);
        Ok(())
    }

    /// Load every worksheet so cell edits can address any sheet index.
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        let workbook = load_workbook_meta(bytes)?;
        let parsed = parse_all_worksheets(bytes, &workbook)?;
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
                        comment_addresses: Vec::new(),
                        hyperlinks: Vec::new(),
                        ext_lst: Vec::new(),
                        sparkline_groups: Vec::new(),
                        drawings: Vec::new(),
                        conditional_formats: Vec::new(),
                        auto_filter: None,
                        pivot_tables: Vec::new(),
                        dimension: None,
                    }
                })
            })
            .collect();
        let sst = workbook.shared_strings.clone();
        for sheet in &mut sheets {
            sheet.ensure_dump_cells(&sst);
        }
        Ok(Self {
            workbook,
            sheets,
            touched: BTreeSet::new(),
            style_cache: HashMap::new(),
            dirty_sheets: BTreeSet::new(),
            styles_dirty: false,
            workbook_dirty: false,
            all_formulas_stale: false,
            defer_stale: false,
            stale_deferred: false,
            deferred_marks_ever: false,
            dirty_precedents: BTreeSet::new(),
            stale: BTreeMap::new(),
            axis_shifts: Vec::new(),
            cf_base: BTreeMap::new(),
            cf_ops: BTreeMap::new(),
            cf_shift_log: Vec::new(),
            cf_shift_applied: Vec::new(),
            tab_color_edits: BTreeMap::new(),
            sheet_renames: Vec::new(),
            tab_color_base: BTreeMap::new(),
            carried: None,
            ref_cache: Default::default(),
            stale_table: Default::default(),
            charts: Vec::new(),
            next_chart_id: 1,
            removed_sheets: BTreeMap::new(),
            recalculated: BTreeMap::new(),
            recalc_all: false,
        })
    }

    /// Edit host from an already-materialised workbook + worksheets (lazy soft-share path).
    pub fn from_parts(
        workbook: WorkbookSlice,
        sheets: Vec<ActiveWorksheet>,
    ) -> Result<Self, String> {
        let mut sheets = sheets;
        for sheet in &mut sheets {
            sheet.ensure_cell_pos();
        }
        Ok(Self {
            workbook,
            sheets,
            touched: BTreeSet::new(),
            style_cache: HashMap::new(),
            dirty_sheets: BTreeSet::new(),
            styles_dirty: false,
            workbook_dirty: false,
            all_formulas_stale: false,
            defer_stale: false,
            stale_deferred: false,
            deferred_marks_ever: false,
            dirty_precedents: BTreeSet::new(),
            stale: BTreeMap::new(),
            axis_shifts: Vec::new(),
            cf_base: BTreeMap::new(),
            cf_ops: BTreeMap::new(),
            cf_shift_log: Vec::new(),
            cf_shift_applied: Vec::new(),
            tab_color_edits: BTreeMap::new(),
            sheet_renames: Vec::new(),
            tab_color_base: BTreeMap::new(),
            carried: None,
            ref_cache: Default::default(),
            stale_table: Default::default(),
            charts: Vec::new(),
            next_chart_id: 1,
            removed_sheets: BTreeMap::new(),
            recalculated: BTreeMap::new(),
            recalc_all: false,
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

    /// True when a save must rewrite modeled parts instead of returning the original bytes.
    pub fn is_dirty(&self) -> bool {
        self.styles_dirty
            || self.workbook_dirty
            || self.all_formulas_stale
            || !self.dirty_sheets.is_empty()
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
        if self.all_formulas_stale || !self.stale_table.is_complete() {
            self.recompute_stale();
        } else {
            self.mark_readers_stale((sheet, row, col));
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
        self.axis_shifts = self
            .axis_shifts
            .iter()
            .filter_map(|rec| map(rec.sheet).map(|sheet| AxisShiftRecord { sheet, ..*rec }))
            .collect();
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
    }

    /// Author one conditional-format edit on the sheet at `index`: the painter's model and the
    /// ops saved with the part change together. On error nothing changes.
    pub fn cf_apply(&mut self, index: u32, op: CfOp) -> Result<(), String> {
        let sheet = self.sheet(index)?;
        let id = sheet.sheet_id;
        let base = match self.cf_base.get(&id) {
            Some(base) => base.clone(),
            None => sheet.conditional_formats.clone(),
        };
        let mut ops = self.cf_ops.get(&id).cloned().unwrap_or_default();
        ops.push(op);
        let blocks = cf_author::apply_ops(&base, &ops)?;
        self.cf_base.entry(id).or_insert(base);
        self.cf_ops.insert(id, ops);
        self.sheet_mut(index)?.conditional_formats = blocks;
        self.dirty_sheets.insert(index);
        Ok(())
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
    fn apply_cf_shifts_json(&mut self, v: &Value) -> Result<(), String> {
        let applied: Vec<usize> = match v.get("cfShifts") {
            Some(Value::Array(list)) => list
                .iter()
                .map(|x| {
                    x.as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .filter(|n| *n < self.cf_shift_log.len())
                        .ok_or_else(|| "cfShifts entry is not a logged cell shift".to_owned())
                })
                .collect::<Result<_, _>>()?,
            None if self.cf_shift_log.is_empty() => Vec::new(),
            _ => return Err("snapshot missing cfShifts".into()),
        };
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
                    let first = self
                        .cf_shift_log
                        .iter()
                        .find(|e| e.sheet_id == id)
                        .ok_or_else(|| format!("no cell shift logged for sheet {id}"))?;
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
        Ok(())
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

    /// Restore authored edits from a snapshot and rebuild each edited sheet's model from them.
    fn apply_cf_ops_json(&mut self, v: Option<&Value>) -> Result<(), String> {
        let empty = serde_json::Map::new();
        let snap = v.and_then(|x| x.as_object()).unwrap_or(&empty);
        let mut ops_by_id: BTreeMap<u32, Vec<CfOp>> = BTreeMap::new();
        for (key, list) in snap {
            let id: u32 = key.parse().map_err(|_| format!("bad cf sheet id {key}"))?;
            let list = list.as_array().ok_or("cf ops must be an array")?;
            ops_by_id.insert(
                id,
                list.iter().map(CfOp::from_json).collect::<Result<_, _>>()?,
            );
        }
        let ids: Vec<u32> = self.cf_base.keys().copied().collect();
        for id in ids {
            let ops = ops_by_id.remove(&id).unwrap_or_default();
            let blocks = cf_author::apply_ops(&self.cf_base[&id], &ops)?;
            if let Some(sheet) = self.sheets.iter_mut().find(|s| s.sheet_id == id) {
                sheet.conditional_formats = blocks;
            }
            self.cf_ops.insert(id, ops);
        }
        if let Some(id) = ops_by_id.keys().next() {
            return Err(format!("cf ops for sheet {id} that was never authored"));
        }
        Ok(())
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
                            "rowInfo": sh.row_info.iter().map(|(r, i)| {
                                let mut m = i.to_json().as_object().cloned().unwrap_or_default();
                                m.insert("row".into(), json!(r));
                                Value::Object(m)
                            }).collect::<Vec<_>>(),
                            "autoFilter": sh.auto_filter.as_ref().map(auto_filter_to_snap),
                        })
                    })
                }
                _ => None,
            })
            .collect();
        json!({
            "kind": "cells",
            "sheetMeta": sheet_meta,
            "cfOps": self.cf_ops_json(),
            "styles": self.workbook.styles.iter().map(|s| s.to_json()).collect::<Vec<_>>(),
            "activeSheet": self.workbook.active_sheet,
            "cellPatches": patches,
            "touched": self.touched.iter().map(|(s, r, c)| json!([s, r, c])).collect::<Vec<_>>(),
            "dirtySheets": self.dirty_sheets.iter().copied().collect::<Vec<_>>(),
            "stylesDirty": self.styles_dirty,
            "workbookDirty": self.workbook_dirty,
            "allFormulasStale": self.all_formulas_stale,
            "dirtyPrecedents": self.dirty_precedents.iter().map(|(s, r, c)| json!([s, r, c])).collect::<Vec<_>>(),
            "stale": stale_map,
            "axisShifts": self.axis_shifts.iter().map(|rec| json!({
                "sheet": rec.sheet,
                "row": rec.row,
                "at": rec.at,
                "count": rec.count,
                "band": rec.band.map(|(a, b)| json!([a, b])),
            })).collect::<Vec<_>>(),
        })
    }

    fn apply_cells_scope_json(&mut self, v: &Value) -> Result<(), String> {
        self.apply_cf_ops_json(v.get("cfOps"))?;
        if let Some(styles) = v.get("styles").and_then(|x| x.as_array()) {
            self.workbook.styles = styles
                .iter()
                .map(cell_style_from_json)
                .collect::<Result<Vec<_>, _>>()?;
        }
        if let Some(a) = v.get("activeSheet").and_then(|x| x.as_u64()) {
            self.workbook.active_sheet = a as u32;
        }
        if let Some(patches) = v.get("cellPatches").and_then(|x| x.as_array()) {
            for patch in patches {
                let obj = patch
                    .as_object()
                    .ok_or_else(|| "cell patch must be an object".to_owned())?;
                let sheet = obj
                    .get("sheet")
                    .and_then(|x| x.as_u64())
                    .ok_or_else(|| "cell patch missing sheet".to_owned())?
                    as u32;
                let row = obj
                    .get("row")
                    .and_then(|x| x.as_u64())
                    .ok_or_else(|| "cell patch missing row".to_owned())?
                    as u32;
                let col = obj
                    .get("col")
                    .and_then(|x| x.as_u64())
                    .ok_or_else(|| "cell patch missing col".to_owned())?
                    as u32;
                let ws = self
                    .sheets
                    .get_mut(sheet as usize)
                    .ok_or_else(|| format!("cell patch sheet {sheet} out of range"))?;
                match obj.get("cell") {
                    None | Some(Value::Null) => {
                        ws.remove_cell_at_coord(row, col);
                    }
                    Some(cell_v) => {
                        let cell = dump_cell_from_snap(cell_v)?;
                        ws.upsert_dump_cell(cell);
                    }
                }
            }
        }
        for meta in v
            .get("sheetMeta")
            .and_then(|x| x.as_array())
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let sheet = meta
                .get("sheet")
                .and_then(|x| x.as_u64())
                .ok_or("sheetMeta sheet")? as usize;
            let ws = self
                .sheets
                .get_mut(sheet)
                .ok_or_else(|| format!("sheetMeta sheet {sheet} out of range"))?;
            ws.row_info = meta
                .get("rowInfo")
                .and_then(|x| x.as_array())
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .map(row_info_from_json)
                .collect::<Result<_, _>>()?;
            ws.auto_filter = match meta.get("autoFilter") {
                Some(af) if !af.is_null() => Some(auto_filter_from_snap(af)?),
                _ => None,
            };
        }
        self.touched.clear();
        if let Some(touched) = v.get("touched").and_then(|x| x.as_array()) {
            for t in touched {
                let arr = t
                    .as_array()
                    .ok_or_else(|| "touched entry must be [sheet,r,c]".to_owned())?;
                if arr.len() != 3 {
                    return Err("touched entry must be [sheet,r,c]".into());
                }
                let s = arr[0].as_u64().ok_or("touched sheet")? as u32;
                let r = arr[1].as_u64().ok_or("touched row")? as u32;
                let c = arr[2].as_u64().ok_or("touched col")? as u32;
                self.touched.insert((s, r, c));
            }
        }
        self.style_cache.clear();
        self.dirty_sheets.clear();
        self.dirty_precedents.clear();
        self.stale.clear();
        self.stale_table.reset();
        self.styles_dirty = v
            .get("stylesDirty")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        self.workbook_dirty = v
            .get("workbookDirty")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        self.all_formulas_stale = v
            .get("allFormulasStale")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        if let Some(sheets) = v.get("dirtySheets").and_then(|x| x.as_array()) {
            for sheet in sheets {
                if let Some(index) = sheet.as_u64() {
                    self.dirty_sheets.insert(index as u32);
                }
            }
        }
        if let Some(precedents) = v.get("dirtyPrecedents").and_then(|x| x.as_array()) {
            for entry in precedents {
                let Some(arr) = entry.as_array() else {
                    continue;
                };
                if arr.len() == 3 {
                    if let (Some(s), Some(r), Some(c)) =
                        (arr[0].as_u64(), arr[1].as_u64(), arr[2].as_u64())
                    {
                        self.dirty_precedents.insert((s as u32, r as u32, c as u32));
                    }
                }
            }
        }
        if let Some(map) = v.get("stale").and_then(|x| x.as_object()) {
            for (key, cells) in map {
                let Ok(sheet) = key.parse::<u32>() else {
                    continue;
                };
                let Some(arr) = cells.as_array() else {
                    continue;
                };
                let set = self.stale.entry(sheet).or_default();
                for pair in arr {
                    let Some(pair) = pair.as_array() else {
                        continue;
                    };
                    if pair.len() == 2 {
                        if let (Some(r), Some(c)) = (pair[0].as_u64(), pair[1].as_u64()) {
                            set.insert((r as u32, c as u32));
                        }
                    }
                }
            }
        }
        self.axis_shifts.clear();
        if let Some(list) = v.get("axisShifts").and_then(|x| x.as_array()) {
            for entry in list {
                let Some(obj) = entry.as_object() else {
                    continue;
                };
                let Some(sheet) = obj.get("sheet").and_then(|x| x.as_u64()) else {
                    continue;
                };
                let Some(at) = obj.get("at").and_then(|x| x.as_u64()) else {
                    continue;
                };
                let Some(count) = obj.get("count").and_then(|x| x.as_i64()) else {
                    continue;
                };
                self.axis_shifts.push(AxisShiftRecord {
                    sheet: sheet as u32,
                    row: obj.get("row").and_then(|x| x.as_bool()).unwrap_or(true),
                    at: at as u32,
                    count: count as i32,
                    band: band_from_json(obj.get("band"))?,
                });
            }
        }
        Ok(())
    }

    fn state_json(&self) -> Value {
        let mut stale_map = Map::new();
        for (sheet, cells) in &self.stale {
            stale_map.insert(
                sheet.to_string(),
                Value::Array(cells.iter().map(|(r, c)| json!([r, c])).collect()),
            );
        }
        json!({
            "cfOps": self.cf_ops_json(),
            "styles": self.workbook.styles.iter().map(|s| s.to_json()).collect::<Vec<_>>(),
            "activeSheet": self.workbook.active_sheet,
            "sheetRenames": self.sheet_renames.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "cfShifts": self.cf_shift_applied,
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
                    "cells": sh.cells.iter().map(dump_cell_to_snap).collect::<Vec<_>>(),
                    "columns": sh.columns.iter().map(|c| c.to_json()).collect::<Vec<_>>(),
                    "rowInfo": sh.row_info.iter().map(|(r, info)| {
                        let mut m = info.to_json().as_object().cloned().unwrap_or_default();
                        m.insert("row".into(), json!(r));
                        Value::Object(m)
                    }).collect::<Vec<_>>(),
                    "merges": sh.merges.iter().map(CellRange::to_json).collect::<Vec<_>>(),
                    "view": view_to_snap(&sh.view),
                    "hyperlinks": sh.hyperlinks.iter().map(hyperlink_to_snap).collect::<Vec<_>>(),
                    "commentAddresses": sh.comment_addresses.iter().map(|a| json!({ "row": a.row, "col": a.col })).collect::<Vec<_>>(),
                    "dataValidations": sh.data_validations.iter().map(validation_to_snap).collect::<Vec<_>>(),
                    "autoFilter": sh.auto_filter.as_ref().map(auto_filter_to_snap),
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
            "loadedCharts": self.loaded_charts_json(),
            "axisShifts": self.axis_shifts.iter().map(|rec| json!({
                "sheet": rec.sheet,
                "row": rec.row,
                "at": rec.at,
                "count": rec.count,
                "band": rec.band.map(|(a, b)| json!([a, b])),
            })).collect::<Vec<_>>(),
        })
    }

    fn apply_state_json(&mut self, v: &Value) -> Result<(), String> {
        let cf_ops = v.get("cfOps");
        let styles = v
            .get("styles")
            .and_then(|x| x.as_array())
            .ok_or_else(|| "snapshot missing styles".to_owned())?;
        self.workbook.styles = styles
            .iter()
            .map(cell_style_from_json)
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(a) = v.get("activeSheet").and_then(|x| x.as_u64()) {
            self.workbook.active_sheet = a as u32;
        }
        self.sheet_renames = v
            .get("sheetRenames")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|p| {
                        Some((
                            p.get(0)?.as_str()?.to_owned(),
                            p.get(1)?.as_str()?.to_owned(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.tab_color_edits = v
            .get("tabColors")
            .and_then(|x| x.as_object())
            .map(|m| {
                m.iter()
                    .filter_map(|(k, c)| Some((k.parse().ok()?, c.as_str().map(str::to_owned))))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(names) = v.get("definedNames").and_then(|x| x.as_array()) {
            self.workbook.defined_names = names
                .iter()
                .map(defined_name_from_json)
                .collect::<Result<Vec<_>, _>>()?;
        }
        let sheets = v
            .get("sheets")
            .and_then(|x| x.as_array())
            .ok_or_else(|| "snapshot missing sheets".to_owned())?;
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
            let sheet_id = obj
                .get("sheetId")
                .and_then(|x| x.as_u64())
                .ok_or_else(|| format!("snapshot sheet {i} missing sheetId"))?
                as u32;
            let state = match obj
                .get("state")
                .and_then(|x| x.as_str())
                .unwrap_or("visible")
            {
                "hidden" => crate::model::SheetState::Hidden,
                "veryHidden" => crate::model::SheetState::VeryHidden,
                _ => crate::model::SheetState::Visible,
            };
            let cells = obj
                .get("cells")
                .and_then(|x| x.as_array())
                .ok_or_else(|| format!("snapshot sheet {i} missing cells"))?;
            let known = self
                .sheets
                .iter()
                .chain(self.removed_sheets.get(&sheet_id))
                .find(|s| s.sheet_id == sheet_id);
            let mut ws = if let Some(existing) = known {
                let mut clone = existing.clone();
                clone.name = name;
                clone.sheet_id = sheet_id;
                clone.state = state;
                clone
            } else {
                crate::model::ActiveWorksheet {
                    name,
                    sheet_id,
                    state,
                    part_name: obj
                        .get("partName")
                        .and_then(|x| x.as_str())
                        .map(str::to_owned),
                    default_row_height: obj
                        .get("defaultRowHeight")
                        .and_then(|x| x.as_f64())
                        .unwrap_or(15.0),
                    default_col_width: obj.get("defaultColWidth").and_then(|x| x.as_f64()),
                    format: None,
                    view: crate::sheet_props::default_sheet_view(),
                    columns: Vec::new(),
                    merges: Vec::new(),
                    row_info: Default::default(),
                    cell_store: None,
                    cells: Vec::new(),
                    cell_pos: Default::default(),
                    data_validations: Vec::new(),
                    comment_addresses: Vec::new(),
                    hyperlinks: Vec::new(),
                    ext_lst: Vec::new(),
                    sparkline_groups: Vec::new(),
                    drawings: Vec::new(),
                    conditional_formats: Vec::new(),
                    auto_filter: None,
                    pivot_tables: Vec::new(),
                    dimension: None,
                }
            };
            if let Some(p) = obj.get("partName") {
                ws.part_name = p.as_str().map(str::to_owned);
            }
            if let Some(h) = obj.get("defaultRowHeight").and_then(|x| x.as_f64()) {
                ws.default_row_height = h;
            }
            if obj.contains_key("defaultColWidth") {
                ws.default_col_width = obj.get("defaultColWidth").and_then(|x| x.as_f64());
            }
            ws.replace_cells(
                cells
                    .iter()
                    .map(dump_cell_from_snap)
                    .collect::<Result<Vec<_>, _>>()?,
            );
            if let Some(cols) = obj.get("columns").and_then(|x| x.as_array()) {
                ws.columns = cols
                    .iter()
                    .map(column_info_from_json)
                    .collect::<Result<Vec<_>, _>>()?;
            }
            if let Some(rows) = obj.get("rowInfo").and_then(|x| x.as_array()) {
                ws.row_info.clear();
                for entry in rows {
                    let (row, info) = row_info_from_json(entry)?;
                    ws.row_info.insert(row, info);
                }
            }
            if let Some(merges) = obj.get("merges").and_then(|x| x.as_array()) {
                ws.merges = merges
                    .iter()
                    .map(cell_range_from_json)
                    .collect::<Result<Vec<_>, _>>()?;
            }
            if let Some(view) = obj.get("view") {
                ws.view = view_from_snap(view)?;
            }
            if let Some(links) = obj.get("hyperlinks").and_then(|x| x.as_array()) {
                ws.hyperlinks = links
                    .iter()
                    .map(hyperlink_from_snap)
                    .collect::<Result<Vec<_>, _>>()?;
            }
            if let Some(comments) = obj.get("commentAddresses").and_then(|x| x.as_array()) {
                ws.comment_addresses = comments
                    .iter()
                    .map(cell_address_from_json)
                    .collect::<Result<Vec<_>, _>>()?;
            }
            if let Some(rules) = obj.get("dataValidations").and_then(|x| x.as_array()) {
                ws.data_validations = rules
                    .iter()
                    .map(validation_from_snap)
                    .collect::<Result<Vec<_>, _>>()?;
            }
            if let Some(af) = obj.get("autoFilter") {
                ws.auto_filter = if af.is_null() {
                    None
                } else {
                    Some(auto_filter_from_snap(af)?)
                };
            }
            restored.push(ws);
        }
        for gone in std::mem::replace(&mut self.sheets, restored) {
            if !self.sheets.iter().any(|s| s.sheet_id == gone.sheet_id) {
                self.removed_sheets.insert(gone.sheet_id, gone);
            }
        }
        self.removed_sheets
            .retain(|id, _| !self.sheets.iter().any(|s| s.sheet_id == *id));
        self.apply_cf_ops_json(cf_ops)?;
        self.apply_cf_shifts_json(v)?;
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
        self.touched.clear();
        if let Some(touched) = v.get("touched").and_then(|x| x.as_array()) {
            for t in touched {
                let arr = t
                    .as_array()
                    .ok_or_else(|| "touched entry must be [sheet,r,c]".to_owned())?;
                if arr.len() != 3 {
                    return Err("touched entry must be [sheet,r,c]".into());
                }
                let s = arr[0].as_u64().ok_or("touched sheet")? as u32;
                let r = arr[1].as_u64().ok_or("touched row")? as u32;
                let c = arr[2].as_u64().ok_or("touched col")? as u32;
                self.touched.insert((s, r, c));
            }
        }
        self.style_cache.clear();
        self.dirty_sheets.clear();
        self.styles_dirty = false;
        self.workbook_dirty = false;
        self.all_formulas_stale = false;
        self.dirty_precedents.clear();
        self.stale.clear();
        self.stale_table.reset();
        if let Some(sheets) = v.get("dirtySheets").and_then(|x| x.as_array()) {
            for sheet in sheets {
                if let Some(index) = sheet.as_u64() {
                    self.dirty_sheets.insert(index as u32);
                }
            }
        }
        self.styles_dirty = v
            .get("stylesDirty")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        self.workbook_dirty = v
            .get("workbookDirty")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        self.all_formulas_stale = v
            .get("allFormulasStale")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        if let Some(precedents) = v.get("dirtyPrecedents").and_then(|x| x.as_array()) {
            for entry in precedents {
                let Some(arr) = entry.as_array() else {
                    continue;
                };
                if arr.len() == 3 {
                    if let (Some(s), Some(r), Some(c)) =
                        (arr[0].as_u64(), arr[1].as_u64(), arr[2].as_u64())
                    {
                        self.dirty_precedents.insert((s as u32, r as u32, c as u32));
                    }
                }
            }
        }
        if let Some(map) = v.get("stale").and_then(|x| x.as_object()) {
            for (key, cells) in map {
                let Ok(sheet) = key.parse::<u32>() else {
                    continue;
                };
                let Some(arr) = cells.as_array() else {
                    continue;
                };
                let set = self.stale.entry(sheet).or_default();
                for pair in arr {
                    let Some(pair) = pair.as_array() else {
                        continue;
                    };
                    if pair.len() == 2 {
                        if let (Some(r), Some(c)) = (pair[0].as_u64(), pair[1].as_u64()) {
                            set.insert((r as u32, c as u32));
                        }
                    }
                }
            }
        }
        self.axis_shifts.clear();
        if let Some(list) = v.get("axisShifts").and_then(|x| x.as_array()) {
            for entry in list {
                let Some(obj) = entry.as_object() else {
                    continue;
                };
                let Some(sheet) = obj.get("sheet").and_then(|x| x.as_u64()) else {
                    continue;
                };
                let Some(at) = obj.get("at").and_then(|x| x.as_u64()) else {
                    continue;
                };
                let Some(count) = obj.get("count").and_then(|x| x.as_i64()) else {
                    continue;
                };
                self.axis_shifts.push(AxisShiftRecord {
                    sheet: sheet as u32,
                    row: obj.get("row").and_then(|x| x.as_bool()).unwrap_or(true),
                    at: at as u32,
                    count: count as i32,
                    band: band_from_json(obj.get("band"))?,
                });
            }
        }
        self.apply_loaded_charts_json(v)?;
        self.apply_charts_json(v)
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

    fn apply_loaded_charts_json(&mut self, v: &Value) -> Result<(), String> {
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
            by_part.insert(part.to_owned(), (xml, anchor));
        }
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
                        *chart_xml = (*xml).to_owned();
                        *anchor = saved.clone();
                    }
                }
            }
        }
        Ok(())
    }

    fn charts_json(&self) -> Value {
        Value::Array(self.charts.iter().map(|c| c.to_json()).collect())
    }

    /// The compact snapshot of a command that only touches charts (Insert Chart, move, delete).
    fn charts_scope_json(&self) -> Value {
        json!({
            "kind": "charts",
            "charts": self.charts_json(),
            "nextChartId": self.next_chart_id,
            "dirtySheets": self.dirty_sheets.iter().copied().collect::<Vec<_>>(),
        })
    }

    /// Put the chart list back from a snapshot; `dirtySheets` is restored only by the compact
    /// chart snapshot (the full one restores it with the rest of the workbook state).
    fn apply_charts_json(&mut self, v: &Value) -> Result<(), String> {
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
        if v.get("kind").and_then(Value::as_str) == Some("charts") {
            let dirty = v
                .get("dirtySheets")
                .and_then(Value::as_array)
                .ok_or("snapshot missing dirtySheets")?
                .iter()
                .map(|x| {
                    x.as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or("snapshot dirtySheets entry is not a number")
                })
                .collect::<Result<BTreeSet<u32>, _>>()?;
            self.dirty_sheets = dirty;
        }
        self.charts = list;
        self.next_chart_id = next;
        self.refresh_charts();
        Ok(())
    }
}

impl EditHost for XlsxHost {
    fn capture(&self, scopes: &[EditScope]) -> HostSnapshot {
        // ADR 0003: xlsx history is scoped before/after. Full-workbook JSON per
        // setCellInput was ~64MiB×2 on cells_1m and trapped the WASM 4GiB ceiling
        // by edit ~22. Cell-scoped snaps keep undo correct without cloning the grid.
        if scopes_are_chart_only(scopes) {
            HostSnapshot::bytes(serde_json::to_vec(&self.charts_scope_json()).unwrap_or_default())
        } else if scopes_are_cell_local(scopes) {
            HostSnapshot::bytes(
                serde_json::to_vec(&self.cells_scope_json(scopes)).unwrap_or_default(),
            )
        } else {
            HostSnapshot::bytes(serde_json::to_vec(&self.state_json()).unwrap_or_default())
        }
    }

    fn restore(&mut self, snap: &HostSnapshot) {
        if snap.0.is_empty() {
            return;
        }
        if let Ok(v) = serde_json::from_slice::<Value>(&snap.0) {
            let kind = v.get("kind").and_then(|k| k.as_str());
            if kind == Some("charts") {
                let applied = self.apply_charts_json(&v);
                debug_assert!(applied.is_ok(), "chart snapshot unreadable: {applied:?}");
            } else if kind == Some("cells") {
                let _ = self.apply_cells_scope_json(&v);
            } else {
                let applied = self.apply_state_json(&v);
                debug_assert!(applied.is_ok(), "state snapshot unreadable: {applied:?}");
                self.recalc_all = true;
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

/// True when the only scope is the chart set (Insert Chart, move, resize, delete).
fn scopes_are_chart_only(scopes: &[EditScope]) -> bool {
    !scopes.is_empty()
        && scopes.iter().all(
            |s| matches!(s, EditScope::Parts { parts, .. } if parts.iter().all(|p| p == CHARTS_SCOPE)),
        )
}

/// True when every scope is cell-local (Cells / Meta) — safe for compact snaps.
fn scopes_are_cell_local(scopes: &[EditScope]) -> bool {
    let filter_part = |s: &EditScope| matches!(s, EditScope::Parts { parts, .. } if parts.iter().any(|p| p == FILTER_PART));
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

/// Parses `R{row}C{col}` (replay scopes) or A1-style ranges.
fn parse_edit_scope_range(s: &str) -> Option<CellRange> {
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

fn dump_cell_to_snap(cell: &DumpCell) -> Value {
    cell.to_json()
}

fn dump_cell_from_snap(v: &Value) -> Result<DumpCell, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "dump cell must be an object".to_owned())?;
    let row = obj
        .get("r")
        .and_then(|x| x.as_u64())
        .ok_or_else(|| "cell missing r".to_owned())? as u32;
    let col = obj
        .get("c")
        .and_then(|x| x.as_u64())
        .ok_or_else(|| "cell missing c".to_owned())? as u32;
    let value = match obj.get("v") {
        None | Some(Value::Null) => DumpCellValue::Null,
        Some(Value::Bool(b)) => DumpCellValue::Bool(*b),
        Some(Value::Number(n)) => DumpCellValue::Number(n.as_f64().unwrap_or(0.0)),
        Some(Value::String(s)) => {
            if let Some(raw) = s.strip_prefix("__NUM__:") {
                DumpCellValue::NumberRaw(raw.into())
            } else {
                DumpCellValue::String(s.as_str().into())
            }
        }
        Some(Value::Object(m)) if m.contains_key("error") => DumpCellValue::Error(
            m.get("error")
                .and_then(|x| x.as_str())
                .unwrap_or("#VALUE!")
                .into(),
        ),
        Some(other) => return Err(format!("unsupported cell value {other}")),
    };
    let array_range = match obj.get("arrayRange") {
        Some(ar) => Some(cell_range_from_json(ar)?),
        None => None,
    };
    let spill_anchor = match obj.get("spillAnchor") {
        Some(a) => Some(cell_address_from_json(a)?),
        None => None,
    };
    Ok(DumpCell {
        row,
        col,
        value,
        type_tag: obj
            .get("t")
            .and_then(|x| x.as_str())
            .and_then(crate::model::DumpTypeTag::from_attr),
        formula: obj.get("f").and_then(|x| x.as_str()).map(str::to_owned),
        style_id: obj.get("s").and_then(|x| x.as_u64()).map(|n| n as u32),
        ext: crate::model::DumpCellExt {
            // rich text not required for #66 cell/style scripts
            rich_text: None,
            array_range,
            legacy_formula: obj.get("legacyFormula").and_then(|x| x.as_bool()),
            dynamic_array: obj.get("dynamicArray").and_then(|x| x.as_bool()),
            spill_anchor,
            cell_metadata: obj
                .get("cellMetadata")
                .and_then(|x| x.as_u64())
                .map(|n| n as u32),
            value_metadata: obj
                .get("valueMetadata")
                .and_then(|x| x.as_u64())
                .map(|n| n as u32),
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
    let obj = v
        .as_object()
        .ok_or_else(|| "view must be an object".to_owned())?;
    let mut view = crate::sheet_props::default_sheet_view();
    if let Some(b) = obj.get("showGridLines").and_then(|x| x.as_bool()) {
        view.show_grid_lines = b;
    }
    if let Some(b) = obj.get("showHeaders").and_then(|x| x.as_bool()) {
        view.show_headers = b;
    }
    if let Some(b) = obj.get("showZeros").and_then(|x| x.as_bool()) {
        view.show_zeros = b;
    }
    if let Some(b) = obj.get("rightToLeft").and_then(|x| x.as_bool()) {
        view.right_to_left = b;
    }
    if let Some(z) = obj.get("zoom").and_then(|x| x.as_f64()) {
        view.zoom = z;
    }
    if let Some(freeze) = obj.get("freeze") {
        let f = freeze
            .as_object()
            .ok_or_else(|| "freeze must be an object".to_owned())?;
        let count = |key: &str| -> Result<u32, String> {
            f.get(key)
                .and_then(|x| x.as_u64())
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| format!("freeze.{key} must be a count"))
        };
        view.freeze = Some(FreezePane {
            rows: count("rows")?,
            cols: count("cols")?,
            origin_row: count("originRow")?,
            origin_col: count("originCol")?,
        });
    }
    if let Some(top) = obj.get("topLeft") {
        view.top_left = Some(cell_address_from_json(top)?);
    }
    if let Some(selection) = obj.get("selection") {
        view.selection = Some(selection_from_snap(selection)?);
    }
    if let Some(show) = obj.get("showFormulas").and_then(|x| x.as_bool()) {
        view.show_formulas = Some(show);
    }
    view.grid_color_id = obj
        .get("gridColorId")
        .and_then(|x| x.as_u64())
        .map(|n| n as u32);
    Ok(view)
}

fn selection_from_snap(v: &Value) -> Result<SheetSelection, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "selection must be an object".to_owned())?;
    let active = cell_address_from_json(obj.get("active").ok_or("selection missing active")?)?;
    let anchor = match obj.get("anchor") {
        Some(anchor) => cell_address_from_json(anchor)?,
        None => active,
    };
    let ranges = obj
        .get("ranges")
        .and_then(|x| x.as_array())
        .ok_or_else(|| "selection missing ranges".to_owned())?;
    Ok(SheetSelection {
        active,
        anchor,
        ranges: ranges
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
    let obj = v
        .as_object()
        .ok_or_else(|| "hyperlink must be an object".to_owned())?;
    Ok(HyperlinkInfo {
        range: cell_range_from_json(obj.get("range").ok_or("hyperlink missing range")?)?,
        tooltip: obj
            .get("tooltip")
            .and_then(|x| x.as_str())
            .map(str::to_owned),
        target: obj
            .get("target")
            .and_then(|x| x.as_str())
            .map(str::to_owned),
        location: obj
            .get("location")
            .and_then(|x| x.as_str())
            .map(str::to_owned),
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

fn validation_to_snap(rule: &DataValidation) -> Value {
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

fn str_field(obj: &Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key).and_then(|x| x.as_str()).map(str::to_owned)
}

fn validation_from_snap(v: &Value) -> Result<DataValidation, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "data validation must be an object".to_owned())?;
    let ranges = obj
        .get("ranges")
        .and_then(|x| x.as_array())
        .ok_or_else(|| "validation missing ranges".to_owned())?;
    Ok(DataValidation {
        ranges: ranges
            .iter()
            .map(cell_range_from_json)
            .collect::<Result<Vec<_>, _>>()?,
        validation_type: obj
            .get("type")
            .and_then(|x| x.as_str())
            .unwrap_or("none")
            .to_owned(),
        show_drop_down: obj.get("showDropDown").and_then(|x| x.as_bool()),
        operator: str_field(obj, "operator"),
        allow_blank: obj.get("allowBlank").and_then(|x| x.as_bool()) == Some(true),
        show_input_message: obj.get("showInputMessage").and_then(|x| x.as_bool()) == Some(true),
        show_error_message: obj.get("showErrorMessage").and_then(|x| x.as_bool()) == Some(true),
        error_style: str_field(obj, "errorStyle"),
        error_title: str_field(obj, "errorTitle"),
        error: str_field(obj, "error"),
        prompt_title: str_field(obj, "promptTitle"),
        prompt: str_field(obj, "prompt"),
        formula1: str_field(obj, "formula1"),
        formula2: str_field(obj, "formula2"),
        from_ext: obj.get("fromExt").and_then(|x| x.as_bool()) == Some(true),
    })
}

fn cell_address_from_json(v: &Value) -> Result<CellAddress, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "address must be an object".to_owned())?;
    Ok(CellAddress {
        row: obj.get("row").and_then(|x| x.as_u64()).ok_or("row")? as u32,
        col: obj.get("col").and_then(|x| x.as_u64()).ok_or("col")? as u32,
    })
}

fn cell_range_from_json(v: &Value) -> Result<CellRange, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "range must be an object".to_owned())?;
    Ok(CellRange {
        start: cell_address_from_json(obj.get("start").ok_or("start")?)?,
        end: cell_address_from_json(obj.get("end").ok_or("end")?)?,
    })
}

fn defined_name_from_json(v: &Value) -> Result<DefinedName, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "defined name must be an object".to_owned())?;
    Ok(DefinedName {
        name: obj
            .get("name")
            .and_then(|x| x.as_str())
            .ok_or("defined name missing name")?
            .to_owned(),
        formula: obj
            .get("formula")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_owned(),
        local_sheet: obj
            .get("localSheet")
            .and_then(|x| x.as_u64())
            .map(|n| n as u32),
        hidden: obj.get("hidden").and_then(|x| x.as_bool()),
        comment: obj
            .get("comment")
            .and_then(|x| x.as_str())
            .map(str::to_owned),
    })
}

fn column_info_from_json(v: &Value) -> Result<ColumnInfo, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "column must be an object".to_owned())?;
    Ok(ColumnInfo {
        min: obj.get("min").and_then(|x| x.as_u64()).ok_or("col min")? as u32,
        max: obj.get("max").and_then(|x| x.as_u64()).ok_or("col max")? as u32,
        width: obj.get("width").and_then(|x| x.as_f64()),
        custom_width: obj.get("customWidth").and_then(|x| x.as_bool()),
        hidden: obj.get("hidden").and_then(|x| x.as_bool()),
        style_id: obj
            .get("styleId")
            .and_then(|x| x.as_u64())
            .map(|n| n as u32),
        outline_level: obj.get("outlineLevel").and_then(|x| x.as_f64()),
        collapsed: obj.get("collapsed").and_then(|x| x.as_bool()),
        best_fit: obj.get("bestFit").and_then(|x| x.as_bool()),
    })
}

fn row_info_from_json(v: &Value) -> Result<(u32, RowInfo), String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "rowInfo must be an object".to_owned())?;
    let row = obj
        .get("row")
        .and_then(|x| x.as_u64())
        .ok_or("rowInfo missing row")? as u32;
    Ok((
        row,
        RowInfo {
            height: obj.get("height").and_then(|x| x.as_f64()),
            custom_height: obj.get("customHeight").and_then(|x| x.as_bool()),
            hidden: obj.get("hidden").and_then(|x| x.as_bool()),
            style_id: obj
                .get("styleId")
                .and_then(|x| x.as_u64())
                .map(|n| n as u32),
            outline_level: obj.get("outlineLevel").and_then(|x| x.as_f64()),
            collapsed: obj.get("collapsed").and_then(|x| x.as_bool()),
        },
    ))
}

fn auto_filter_to_snap(af: &AutoFilter) -> Value {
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

fn auto_filter_from_snap(v: &Value) -> Result<AutoFilter, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "autoFilter must be an object".to_owned())?;
    let range = cell_range_from_json(obj.get("range").ok_or("autoFilter missing range")?)?;
    let mut filter_columns = Vec::new();
    if let Some(cols) = obj.get("filterColumns").and_then(|x| x.as_array()) {
        for c in cols {
            let co = c
                .as_object()
                .ok_or_else(|| "filterColumn must be an object".to_owned())?;
            let col_id = co
                .get("colId")
                .and_then(|x| x.as_u64())
                .ok_or("filterColumn missing colId")? as u32;
            let hidden_button = co.get("hiddenButton").and_then(|x| x.as_bool());
            let show_button = co.get("showButton").and_then(|x| x.as_bool());
            let filters = match co.get("filters") {
                Some(fv) if !fv.is_null() => {
                    let fo = fv
                        .as_object()
                        .ok_or_else(|| "filters must be an object".to_owned())?;
                    let blank = fo.get("blank").and_then(|x| x.as_bool()).unwrap_or(false);
                    let values = fo
                        .get("values")
                        .and_then(|x| x.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default();
                    Some(AutoFilterValues { blank, values })
                }
                _ => None,
            };
            let custom = match co.get("custom") {
                Some(cv) if !cv.is_null() => {
                    let items = cv
                        .get("items")
                        .and_then(|x| x.as_array())
                        .ok_or("customFilters missing items")?
                        .iter()
                        .map(|i| CustomFilter {
                            operator: i["operator"].as_str().unwrap_or("equal").to_owned(),
                            val: i["val"].as_str().unwrap_or("").to_owned(),
                        })
                        .collect();
                    Some(CustomFilters {
                        and: cv.get("and").and_then(|x| x.as_bool()).unwrap_or(false),
                        items,
                    })
                }
                _ => None,
            };
            let raw_xml = co.get("rawXml").and_then(|x| x.as_str()).map(str::to_owned);
            filter_columns.push(FilterColumn {
                col_id,
                hidden_button,
                show_button,
                filters,
                custom,
                raw_xml,
            });
        }
    }
    let sort_state = match obj.get("sortState") {
        Some(sv) if !sv.is_null() => {
            let mut conditions = Vec::new();
            for c in sv
                .get("conditions")
                .and_then(|x| x.as_array())
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                conditions.push(SortCondition {
                    range: cell_range_from_json(
                        c.get("range").ok_or("sortCondition missing range")?,
                    )?,
                    descending: c
                        .get("descending")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false),
                });
            }
            Some(SortState {
                range: cell_range_from_json(sv.get("range").ok_or("sortState missing range")?)?,
                conditions,
                raw_xml: sv.get("rawXml").and_then(|x| x.as_str()).map(str::to_owned),
            })
        }
        _ => None,
    };
    Ok(AutoFilter {
        range,
        filter_columns,
        sort_state,
    })
}
