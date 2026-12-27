// SPDX-License-Identifier: MIT
//! Fast first view of an xlsx package.
//!
//! Eager parts are the content types, package rels, workbook, workbook rels, styles and theme.
//! Shared strings resolve only indices seen in the viewport. The active worksheet stream keeps
//! viewport cell rows; with a trustworthy `<dimension>`, first open stops at the viewport and
//! [`FirstView::ensure_sheet_complete`] byte-scans the rest of `<sheetData>` (no row tokenize) so
//! merges / CF / DV land before paint. Without dimension, `SkipRows` walks remaining rows.
//! Other worksheet parts stay unread until [`FirstView::ensure_sheet`].
//!
//! `load_workbook` / `parse_worksheet` / `parse_all_worksheets` are unchanged and remain the
//! full-fidelity path for the editor, formula engine and oracles.
//!
//! Package bytes are held as [`Arc<[u8]>`] so a viewer `Handle` and this first-view state share
//! one buffer (no second retain). Scroll / sheet switches reopen the zip over that Arc without
//! cloning the file.
//!
//! A random-access source ([`open_first_view_range`]) fetches only the end-of-central-directory
//! record, the central directory and the local file ranges of the parts a view touches;
//! [`nitro_xml_opc::opc::Package::stream_part`] stops inflate early.

mod sheet;
mod sst;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use nitro_xml_opc::opc::{Package, PackageOpenOptions};
use nitro_xml_opc::zip::RangeSource;

use crate::formula::CalcEngine;
use crate::model::SharedString;
use crate::model::{ActiveWorksheet, DumpCellValue, WorkbookSlice};
use crate::shared_strings::parse_shared_strings;
use crate::workbook::{load_workbook_shell, non_worksheet_sheet};
use crate::worksheet::{parse_worksheet_prepared, SheetDataJob, WorksheetContext};

use sheet::{COL_SLOP, ROW_SLOP};

/// Inclusive zero-based cell window (same indexing as [`crate::model::DumpCell`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewportRect {
    pub r0: u32,
    pub c0: u32,
    pub r1: u32,
    pub c1: u32,
}

/// Workbook opened for a viewer first paint. Cells outside the active window are not stored.
pub struct FirstView {
    /// Shared with the viewer handle when opened via [`open_first_view_arc`], or a random-access
    /// source when opened via [`open_first_view_range`].
    source: PkgSource,
    workbook: WorkbookSlice,
    strings_part: Option<String>,
    sheet_is_worksheet: Vec<bool>,
    dynamic_cells: HashSet<u32>,
    sheets: Vec<Option<ActiveWorksheet>>,
    /// Expanded rect whose cells are currently stored.
    windows: Vec<Option<ViewportRect>>,
    /// Last logical viewport requested for each sheet (pre-slop); used to re-stream for merges.
    logical_views: Vec<Option<ViewportRect>>,
    rows_visited: Vec<u32>,
    touched: Vec<String>,
    /// Parts inflated through EOF. Worksheet and shared-string streams that stop early stay out
    /// of this list (they are still reported by [`Self::touched_parts`]).
    parts_read: Vec<String>,
    resolved_sst: crate::fast_hash::FastSet<usize>,
    /// Sheet inflate stopped at the viewport via `<dimension>` (merges / CF not loaded yet).
    truncated: Vec<bool>,
    /// Post-`sheetData` shell (merges / CF) has been loaded at least once for this sheet.
    tail_complete: Vec<bool>,
    /// Open-time calculated values for formula cells, keyed by (sheet, row, col).
    /// Filled once, on first need, by the formula engine; applied to every window the
    /// lazy loader materialises so a formula without a cached value paints its computed
    /// value instead of blank (#680). `None` until the first window is checked.
    open_calc: Option<OpenCalc>,
    /// What [`Self::warm_edit`] has read so far for the editor (#1399).
    edit_warm: Option<EditWarm>,
}

/// The worksheets [`FirstView::materialize_worksheets_for_edit`] needs, read a slice at a time by
/// [`FirstView::warm_edit`] so the viewer keeps answering while editing is turned on.
#[derive(Default)]
struct EditWarm {
    /// Shared strings, once read. They travel from sheet to sheet instead of being cloned for each.
    sst: Option<Vec<SharedString>>,
    /// Sheets finished, in workbook order.
    sheets: Vec<ActiveWorksheet>,
    /// The sheet being read: its context (holding the shared strings) and its rows so far.
    current: Option<(WorksheetContext, SheetDataJob)>,
    warnings: Vec<String>,
}

/// Values the formula engine computed on open (#680), for viewer windows to paint.
struct OpenCalc {
    /// Computed value per formula cell.
    values: HashMap<(u32, u32, u32), DumpCellValue>,
    /// True when the workbook asks for `fullCalcOnLoad`: every formula cell takes its
    /// computed value, not only cells without a cached value.
    full: bool,
}

/// Open the package and materialise `view` on the active sheet only.
///
/// Reads the zip from `bytes` (no intermediate package copy), then retains one [`Arc`] for
/// scroll / sheet switches. Prefer [`open_first_view_arc`] when the caller already owns the
/// package buffer (viewer `Handle`) so first-view and handle share one allocation.
pub fn open_first_view(bytes: &[u8], view: ViewportRect) -> Result<FirstView, String> {
    // Open against the caller's slice (same peak as the pre-Arc path), then Arc once for retention.
    let mut pkg = Package::open(bytes).map_err(|e| e.to_string())?;
    let shell = load_workbook_shell(&mut pkg)?;
    let n = shell.workbook.sheets.len();
    let active = shell.workbook.active_sheet as usize;
    let mut view_state = FirstView {
        // `Arc::from(&[u8])` copies once into the Arc; avoid `from(to_vec())` which peaks at 3×.
        source: PkgSource::Bytes(Arc::<[u8]>::from(bytes)),
        strings_part: shell.strings_part,
        sheet_is_worksheet: shell.sheet_is_worksheet,
        dynamic_cells: shell.dynamic_cells,
        workbook: shell.workbook,
        sheets: vec![None; n],
        windows: vec![None; n],
        logical_views: vec![None; n],
        rows_visited: vec![0; n],
        touched: Vec::new(),
        parts_read: Vec::new(),
        resolved_sst: Default::default(),
        truncated: vec![false; n],
        tail_complete: vec![false; n],
        open_calc: None,
        edit_warm: None,
    };
    view_state.merge_pkg(&pkg);
    if active < n {
        view_state.load_sheet(&mut pkg, active, view, true)?;
        view_state.merge_pkg(&pkg);
    }
    Ok(view_state)
}

/// Like [`open_first_view`], but reuses `bytes` (cheap `Arc` clone on scroll / sheet switch).
pub fn open_first_view_arc(bytes: Arc<[u8]>, view: ViewportRect) -> Result<FirstView, String> {
    // Zip reader borrows the slice for its lifetime; keep a second Arc so `bytes` can move
    // into FirstView while `pkg` is still open (no package-byte copy).
    let pkg_bytes = Arc::clone(&bytes);
    let mut pkg = Package::open(pkg_bytes.as_ref()).map_err(|e| e.to_string())?;
    let shell = load_workbook_shell(&mut pkg)?;
    let n = shell.workbook.sheets.len();
    let active = shell.workbook.active_sheet as usize;
    let mut view_state = FirstView {
        source: PkgSource::Bytes(bytes),
        strings_part: shell.strings_part,
        sheet_is_worksheet: shell.sheet_is_worksheet,
        dynamic_cells: shell.dynamic_cells,
        workbook: shell.workbook,
        sheets: vec![None; n],
        windows: vec![None; n],
        logical_views: vec![None; n],
        rows_visited: vec![0; n],
        touched: Vec::new(),
        parts_read: Vec::new(),
        resolved_sst: Default::default(),
        truncated: vec![false; n],
        tail_complete: vec![false; n],
        open_calc: None,
        edit_warm: None,
    };
    view_state.merge_pkg(&pkg);
    if active < n {
        view_state.load_sheet(&mut pkg, active, view, true)?;
        view_state.merge_pkg(&pkg);
    }
    drop(pkg);
    drop(pkg_bytes);
    Ok(view_state)
}

/// Where the package comes from: one in-memory buffer or a random-access source.
#[derive(Clone)]
enum PkgSource {
    Bytes(Arc<[u8]>),
    Range(Arc<dyn RangeSource + Send + Sync>),
}

impl PkgSource {
    fn open(&self) -> Result<Package<'_>, String> {
        match self {
            Self::Bytes(bytes) => Package::open(bytes.as_ref()),
            Self::Range(source) => {
                Package::open_range(source.as_ref(), PackageOpenOptions::default())
            }
        }
        .map_err(|e| e.to_string())
    }

    /// Every byte of the package. In-memory sources share their buffer; a range source reads it
    /// whole (callers that need this have already left the positional-read path).
    fn whole_package(&self) -> Result<Arc<[u8]>, String> {
        match self {
            Self::Bytes(bytes) => Ok(Arc::clone(bytes)),
            Self::Range(source) => {
                let len = source.len().map_err(|e| e.to_string())?;
                let len = u32::try_from(len)
                    .map_err(|_| format!("package of {len} bytes exceeds a single range read"))?;
                source
                    .read_at(0, len)
                    .map(Arc::from)
                    .map_err(|e| e.to_string())
            }
        }
    }
}

/// Like [`open_first_view`], but the package is read through positional reads of `source`
/// (end-of-central-directory, central directory, then only the parts the view touches).
pub fn open_first_view_range(
    source: Arc<dyn RangeSource + Send + Sync>,
    view: ViewportRect,
) -> Result<FirstView, String> {
    let source = PkgSource::Range(source);
    let mut pkg = source.open()?;
    let shell = load_workbook_shell(&mut pkg)?;
    let n = shell.workbook.sheets.len();
    let active = shell.workbook.active_sheet as usize;
    let mut view_state = FirstView {
        source: source.clone(),
        strings_part: shell.strings_part,
        sheet_is_worksheet: shell.sheet_is_worksheet,
        dynamic_cells: shell.dynamic_cells,
        workbook: shell.workbook,
        sheets: vec![None; n],
        windows: vec![None; n],
        logical_views: vec![None; n],
        rows_visited: vec![0; n],
        touched: Vec::new(),
        parts_read: Vec::new(),
        resolved_sst: Default::default(),
        truncated: vec![false; n],
        tail_complete: vec![false; n],
        open_calc: None,
        edit_warm: None,
    };
    view_state.merge_pkg(&pkg);
    if active < n {
        view_state.load_sheet(&mut pkg, active, view, true)?;
        view_state.merge_pkg(&pkg);
    }
    Ok(view_state)
}

impl FirstView {
    /// Load `view` on `sheet` when that rect is not already covered (scroll).
    /// Returns whether the stored window was replaced.
    pub fn ensure_viewport(&mut self, sheet: usize, view: ViewportRect) -> Result<bool, String> {
        self.ensure_sheet(sheet, view)
    }

    /// Whether `view` is already covered by the stored window on `sheet`.
    pub fn covers_viewport(&self, sheet: usize, view: ViewportRect) -> bool {
        self.windows
            .get(sheet)
            .and_then(|w| w.as_ref())
            .is_some_and(|have| covers(have, &view))
    }

    /// Parse `sheet` for `view` without reading any other worksheet part.
    /// Returns `true` when cells were reloaded (caller must refresh viewer state).
    pub fn ensure_sheet(&mut self, sheet: usize, view: ViewportRect) -> Result<bool, String> {
        if sheet >= self.workbook.sheets.len() {
            return Err(format!("sheet index {sheet} out of range"));
        }
        let expanded = expand_view(view);
        if self.windows.get(sheet).and_then(|w| w.as_ref()) == Some(&expanded)
            || self
                .windows
                .get(sheet)
                .and_then(|w| w.as_ref())
                .is_some_and(|have| covers(have, &view))
        {
            return Ok(false);
        }
        // Reopen over a cheap Arc clone — no package-byte copy on scroll.
        // Dimension sheets use SeekTail (byte scan); preserve merges/CF if the shell was loaded.
        let preserved = self.sheets.get(sheet).and_then(|s| s.as_ref()).map(|ws| {
            (
                ws.merges.clone(),
                ws.conditional_formats.clone(),
                ws.hyperlinks.clone(),
                ws.view.selection.clone(),
            )
        });
        let had_tail = self.tail_complete.get(sheet).copied().unwrap_or(false);
        let pkg_source = self.source.clone();
        let mut pkg = pkg_source.open()?;
        self.load_sheet(&mut pkg, sheet, view, true)?;
        self.merge_pkg(&pkg);
        drop(pkg);
        drop(pkg_source);
        if had_tail {
            if let Some((merges, cf, hyperlinks, sel)) = preserved {
                if let Some(Some(ws)) = self.sheets.get_mut(sheet) {
                    ws.merges = merges;
                    ws.conditional_formats = cf;
                    ws.hyperlinks = hyperlinks;
                    ws.view.selection = sel;
                }
            }
            if let Some(slot) = self.truncated.get_mut(sheet) {
                *slot = false;
            }
            if let Some(slot) = self.tail_complete.get_mut(sheet) {
                *slot = true;
            }
        }
        Ok(true)
    }

    /// True when merges / CF / DV after `<sheetData>` are available for `sheet`
    /// (never early-stopped, or [`Self::ensure_sheet_complete`] already ran).
    pub fn is_sheet_complete(&self, sheet: usize) -> bool {
        if sheet >= self.workbook.sheets.len() {
            return true;
        }
        !self.truncated.get(sheet).copied().unwrap_or(false)
            || self.tail_complete.get(sheet).copied().unwrap_or(false)
    }

    /// Finish a dimension-truncated sheet so mergeCells / CF after `<sheetData>` are available.
    /// No-op when the sheet was already scanned through EOF. Used before selection expand.
    pub fn ensure_sheet_complete(&mut self, sheet: usize) -> Result<bool, String> {
        if sheet >= self.workbook.sheets.len() {
            return Err(format!("sheet index {sheet} out of range"));
        }
        if self.tail_complete.get(sheet).copied().unwrap_or(false) {
            return Ok(false);
        }
        if !self.truncated.get(sheet).copied().unwrap_or(false) {
            // Already finished via SkipRows on open/scroll.
            if let Some(slot) = self.tail_complete.get_mut(sheet) {
                *slot = true;
            }
            return Ok(false);
        }
        let view = self
            .logical_views
            .get(sheet)
            .and_then(|w| w.as_ref())
            .copied()
            .unwrap_or(ViewportRect {
                r0: 0,
                c0: 0,
                r1: 40,
                c1: 16,
            });
        // Re-stream without early stop; preserve runtime selection if any.
        let kept_sel = self
            .sheets
            .get(sheet)
            .and_then(|s| s.as_ref())
            .and_then(|s| s.view.selection.clone());
        let pkg_source = self.source.clone();
        let mut pkg = pkg_source.open()?;
        self.load_sheet(&mut pkg, sheet, view, false)?;
        self.merge_pkg(&pkg);
        drop(pkg);
        drop(pkg_source);
        if let Some(sel) = kept_sel {
            if let Some(Some(ws)) = self.sheets.get_mut(sheet) {
                ws.view.selection = Some(sel);
            }
        }
        if let Some(slot) = self.tail_complete.get_mut(sheet) {
            *slot = true;
        }
        Ok(true)
    }

    /// Fill the open-time calc cache when the workbook needs it (#680): `fullCalcOnLoad`
    /// is set, or `has_unvalued` reports a formula cell without a cached value in the
    /// grid just parsed. Runs the engine at most once; a failed run caches empty so a
    /// later scroll does not retry it. Spill cells are not cached (TODO(#680) follow-up:
    /// dynamic-array spill values on open).
    fn ensure_open_calc(&mut self, has_unvalued: bool) {
        if self.open_calc.is_some() {
            return;
        }
        let full = self.workbook.full_calc_on_load == Some(true);
        if !full && !has_unvalued {
            return;
        }
        let mut values = HashMap::new();
        // The formula engine needs the whole package; a range source reads it here, explicitly.
        let loaded = self
            .source
            .whole_package()
            .and_then(|bytes| CalcEngine::load(bytes.as_ref()).map_err(|e| e.to_string()));
        if let Ok(mut engine) = loaded {
            if full {
                engine.recalculate_all();
            } else {
                engine.recalculate_unvalued();
            }
            for cell in engine.export_calculated() {
                if cell.has_formula || cell.data_table {
                    values.insert((cell.sheet, cell.row, cell.col), cell.value);
                }
            }
        }
        self.open_calc = Some(OpenCalc { values, full });
    }

    /// Overwrite formula-cell values in the stored window for `sheet` with open-time
    /// computed values (#680).
    fn apply_open_calc(&mut self, sheet: usize) {
        let has_unvalued = self
            .sheets
            .get(sheet)
            .and_then(|s| s.as_ref())
            .is_some_and(|ws| {
                ws.cells
                    .iter()
                    .any(|cell| cell.formula.is_some() && matches!(cell.value, DumpCellValue::Null))
            });
        self.ensure_open_calc(has_unvalued);
        let Some(cache) = self.open_calc.as_ref() else {
            return;
        };
        let Some(ws) = self.sheets.get_mut(sheet).and_then(|s| s.as_mut()) else {
            return;
        };
        apply_open_calc_values(cache, sheet as u32, ws);
    }

    /// Apply open-time computed values to an externally parsed grid (#680): the search /
    /// hyperlink path materialises every sheet outside the lazy loader, so it would
    /// otherwise lose the values [`Self::apply_open_calc`] paints in windows.
    pub fn apply_open_calc_to(&mut self, sheets: &mut [Option<ActiveWorksheet>]) {
        let has_unvalued = sheets.iter().flatten().any(|ws| {
            ws.cells
                .iter()
                .any(|cell| cell.formula.is_some() && matches!(cell.value, DumpCellValue::Null))
        });
        self.ensure_open_calc(has_unvalued);
        let Some(cache) = self.open_calc.as_ref() else {
            return;
        };
        for (index, slot) in sheets.iter_mut().enumerate() {
            if let Some(ws) = slot.as_mut() {
                apply_open_calc_values(cache, index as u32, ws);
            }
        }
    }

    /// Every worksheet, fully read, for the editor. Picks up where [`Self::warm_edit`] stopped.
    pub fn materialize_worksheets_for_edit(
        &mut self,
    ) -> Result<(WorkbookSlice, Vec<ActiveWorksheet>), String> {
        self.warm_edit_steps(|| false)?;
        let warm = self.edit_warm.take().unwrap_or_default();
        let mut workbook = self.workbook.clone();
        workbook.active_worksheet = None;
        for w in warm.warnings {
            if !workbook.warnings.contains(&w) {
                workbook.warnings.push(w);
            }
        }
        workbook.shared_strings = warm.sst.unwrap_or_default();
        let mut sheets = warm.sheets;
        for (sheet, ws) in sheets.iter_mut().enumerate() {
            // The selection the person made while the sheets were read.
            if let Some(sel) = self
                .sheets
                .get(sheet)
                .and_then(|s| s.as_ref())
                .and_then(|s| s.view.selection.clone())
            {
                ws.view.selection = Some(sel);
            }
            if !self.sheet_is_worksheet.get(sheet).copied().unwrap_or(false)
                || self.workbook.sheets[sheet].part_name.is_none()
            {
                continue;
            }
            self.windows[sheet] = None;
            self.logical_views[sheet] = None;
            // parse_worksheet always reads the full part (no dimension early-stop).
            if let Some(slot) = self.truncated.get_mut(sheet) {
                *slot = false;
            }
            if let Some(slot) = self.tail_complete.get_mut(sheet) {
                *slot = true;
            }
        }
        Ok((workbook, sheets))
    }

    /// Read the worksheets the editor needs until `out_of_time()` (#1399): the percent read, or -1
    /// when everything is read (or there is nothing this view can read ahead). The viewer keeps
    /// working between calls; [`Self::materialize_worksheets_for_edit`] reads whatever is left.
    pub fn warm_edit(&mut self, out_of_time: impl FnMut() -> bool) -> i32 {
        // A random-access source reads each part over the network: read it in one go on unlock.
        if matches!(self.source, PkgSource::Range(_)) {
            return -1;
        }
        match self.warm_edit_steps(out_of_time) {
            Ok(true) | Err(_) => -1,
            Ok(false) => self.warm_edit_percent(),
        }
    }

    /// True once [`Self::warm_edit`] has started reading for the editor.
    pub fn edit_warm_started(&self) -> bool {
        self.edit_warm.is_some()
    }

    fn warm_edit_percent(&self) -> i32 {
        let n = self.workbook.sheets.len().max(1);
        let Some(warm) = &self.edit_warm else {
            return 0;
        };
        let current = warm
            .current
            .as_ref()
            .map_or(0, |(_, job)| job.percent() as usize);
        ((warm.sheets.len() * 100 + current) / n).min(99) as i32
    }

    /// One piece of work at a time, asking `out_of_time()` before each: true when all is read.
    fn warm_edit_steps(&mut self, mut out_of_time: impl FnMut() -> bool) -> Result<bool, String> {
        let n = self.workbook.sheets.len();
        loop {
            let warm = self.edit_warm.get_or_insert_with(EditWarm::default);
            if warm.sst.is_some() && warm.current.is_none() && warm.sheets.len() >= n {
                return Ok(true);
            }
            if out_of_time() {
                return Ok(false);
            }
            let source = self.source.clone();
            let mut pkg = source.open()?;
            let warm = self.edit_warm.get_or_insert_with(EditWarm::default);
            if warm.sst.is_none() {
                let mut sst = Vec::new();
                if let Some(part) = self.strings_part.clone() {
                    let strings_xml = pkg
                        .text(&part)
                        .map_err(|e| e.to_string())?
                        .map(str::to_owned);
                    sst = parse_shared_strings(
                        strings_xml.as_deref(),
                        self.workbook.palette.as_deref(),
                    );
                }
                warm.sst = Some(sst);
            } else if let Some((mut ctx, job)) = warm.current.take() {
                let sheet = warm.sheets.len();
                let stub = &self.workbook.sheets[sheet];
                let part = stub.part_name.clone().unwrap_or_default();
                if job.is_done() {
                    let ws = parse_worksheet_prepared(
                        &mut ctx,
                        &mut pkg,
                        &part,
                        &stub.name,
                        stub.sheet_id,
                        stub.state,
                        Some(job),
                    );
                    let mut ws = ws;
                    let sst = std::mem::take(&mut ctx.shared_strings);
                    // Dump / edit / paint read `.cells`; match parse_all_worksheets.
                    ws.ensure_dump_cells(&sst);
                    warm.sst = Some(sst);
                    warm.warnings.append(&mut ctx.warnings);
                    warm.sheets.push(ws);
                } else {
                    let mut job = job;
                    job.step(&mut ctx, &part, &mut out_of_time);
                    warm.current = Some((ctx, job));
                }
            } else {
                let sheet = warm.sheets.len();
                let is_ws = self.sheet_is_worksheet.get(sheet).copied().unwrap_or(false);
                let stub = &self.workbook.sheets[sheet];
                if !is_ws || stub.part_name.is_none() {
                    warm.sheets.push(non_worksheet_sheet(&mut pkg, stub));
                } else {
                    let part = stub.part_name.clone().unwrap_or_default();
                    let ctx = WorksheetContext {
                        shared_strings: warm.sst.take().unwrap_or_default(),
                        xf_map: self.workbook.xf_map.clone(),
                        date1904: self.workbook.date1904,
                        palette: self.workbook.palette.clone(),
                        dxfs: self.workbook.dxfs.clone(),
                        dynamic_cells: self.dynamic_cells.clone(),
                        warnings: Vec::new(),
                    };
                    let job = SheetDataJob::begin(&mut pkg, &part);
                    warm.current = Some((ctx, job));
                }
            }
            self.merge_pkg(&pkg);
        }
    }

    /// Package buffer shared with the caller when opened via [`open_first_view_arc`].
    pub fn package_bytes(&self) -> Option<&Arc<[u8]>> {
        match &self.source {
            PkgSource::Bytes(bytes) => Some(bytes),
            PkgSource::Range(_) => None,
        }
    }

    pub fn sheet(&self, sheet: usize) -> Option<&ActiveWorksheet> {
        self.sheets.get(sheet).and_then(|s| s.as_ref())
    }

    /// Move the stored sheet out (viewer open takes ownership so `XlsxState` does not clone
    /// the viewport sheet while `lazy` still holds a second copy — #30 peak_mem).
    pub fn take_sheet(&mut self, sheet: usize) -> Option<ActiveWorksheet> {
        self.sheets.get_mut(sheet).and_then(|s| s.take())
    }

    /// Styles, theme and sheet stubs. [`WorkbookSlice::shared_strings`] stays empty; string cells
    /// in the window already hold their text.
    pub fn workbook(&self) -> &WorkbookSlice {
        &self.workbook
    }

    /// Parts whose inflate started, including streams that stopped early.
    pub fn touched_parts(&self) -> &[String] {
        &self.touched
    }

    /// `<row>` elements visited on `sheet` for the current window (not the sheet's row count).
    pub fn rows_visited(&self, sheet: usize) -> u32 {
        self.rows_visited.get(sheet).copied().unwrap_or(0)
    }

    /// Shared-string entries materialised for viewport cells, not `uniqueCount`.
    pub fn shared_strings_resolved(&self) -> usize {
        self.resolved_sst.len()
    }

    fn load_sheet(
        &mut self,
        pkg: &mut Package,
        sheet: usize,
        view: ViewportRect,
        allow_early_stop: bool,
    ) -> Result<(), String> {
        let is_ws = self.sheet_is_worksheet.get(sheet).copied().unwrap_or(false);
        let stub = self
            .workbook
            .sheets
            .get(sheet)
            .ok_or_else(|| format!("sheet index {sheet} out of range"))?;
        if !is_ws || stub.part_name.is_none() {
            // A chart sheet carries its chart; other non-worksheet stubs carry no grid part.
            self.sheets[sheet] = Some(non_worksheet_sheet(pkg, stub));
            self.windows[sheet] = Some(expand_view(view));
            self.logical_views[sheet] = Some(view);
            self.rows_visited[sheet] = 0;
            if let Some(slot) = self.truncated.get_mut(sheet) {
                *slot = false;
            }
            return Ok(());
        }
        let part = stub.part_name.clone().unwrap_or_default();
        let name = stub.name.clone();
        let sheet_id = stub.sheet_id;
        let state = stub.state;
        let req = sheet::SheetRequest {
            part_name: &part,
            view,
            xf_map: &self.workbook.xf_map,
            date1904: self.workbook.date1904,
            palette: self.workbook.palette.as_deref(),
            dxfs: &self.workbook.dxfs,
            dynamic_cells: &self.dynamic_cells,
            strings_part: self.strings_part.as_deref(),
            name: &name,
            sheet_id,
            state,
            allow_early_stop,
            full_sheet: false,
        };
        let mut warnings = Vec::new();
        let (ws, visited, truncated) =
            sheet::load_sheet_window(pkg, &req, &mut self.resolved_sst, &mut warnings)?;
        for w in warnings {
            if !self.workbook.warnings.contains(&w) {
                self.workbook.warnings.push(w);
            }
        }
        self.rows_visited[sheet] = visited;
        self.sheets[sheet] = Some(ws);
        self.windows[sheet] = Some(expand_view(view));
        self.logical_views[sheet] = Some(view);
        if let Some(slot) = self.truncated.get_mut(sheet) {
            *slot = truncated;
        }
        if !truncated {
            if let Some(slot) = self.tail_complete.get_mut(sheet) {
                *slot = true;
            }
        }
        // #680: a formula without a cached value paints its computed value, and the
        // cached values survive every re-stream of this window.
        self.apply_open_calc(sheet);
        Ok(())
    }

    fn merge_pkg(&mut self, pkg: &Package) {
        for part in pkg.touched_parts() {
            push_unique(&mut self.touched, part);
        }
        for part in pkg.parts_read() {
            push_unique(&mut self.parts_read, part);
        }
    }
}

/// Overwrite formula-cell values in `ws` from the open-time cache (#680): cells without
/// a cached value, or every formula cell when the workbook asks for `fullCalcOnLoad`.
fn apply_open_calc_values(cache: &OpenCalc, sheet: u32, ws: &mut ActiveWorksheet) {
    for cell in &mut ws.cells {
        if cell.formula.is_none() {
            continue;
        }
        let Some(computed) = cache.values.get(&(sheet, cell.row, cell.col)) else {
            continue;
        };
        if cache.full || matches!(cell.value, DumpCellValue::Null) {
            cell.value = computed.clone();
        }
    }
}

fn expand_view(view: ViewportRect) -> ViewportRect {
    ViewportRect {
        r0: view.r0.saturating_sub(ROW_SLOP),
        c0: view.c0.saturating_sub(COL_SLOP),
        r1: view.r1.saturating_add(ROW_SLOP),
        c1: view.c1.saturating_add(COL_SLOP),
    }
}

fn covers(have: &ViewportRect, view: &ViewportRect) -> bool {
    view.r0 >= have.r0 && view.r1 <= have.r1 && view.c0 >= have.c0 && view.c1 <= have.c1
}

fn push_unique(list: &mut Vec<String>, part: &str) {
    if !list.iter().any(|p| p == part) {
        list.push(part.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DumpCellValue;
    use crate::sheet_access::CellIndex;
    use crate::view::cell_view::{cell_view, CellViewOptions};
    use crate::view::metrics::{create_grid_metrics, GridMetricsOptions};
    use crate::workbook::{load_workbook, parse_all_worksheets, parse_worksheet_at};

    fn cell_texts(
        book: &WorkbookSlice,
        sheet: &ActiveWorksheet,
        rect: ViewportRect,
    ) -> Vec<String> {
        let index = CellIndex::build(sheet);
        let mut out = Vec::new();
        for row in rect.r0..=rect.r1 {
            for col in rect.c0..=rect.c1 {
                let text = cell_view(
                    book,
                    sheet,
                    &index,
                    row,
                    col,
                    CellViewOptions {
                        sheet_index: Some(0),
                        ..CellViewOptions::default()
                    },
                )
                .text;
                out.push(text);
            }
        }
        out
    }

    fn assert_rect_matches(bytes: &[u8], rect: ViewportRect) {
        let full = load_workbook(bytes).expect("full workbook");
        let mut full_sheet = full
            .active_worksheet
            .clone()
            .expect("active sheet on the full path");
        full_sheet.ensure_dump_cells(&full.shared_strings);
        let lazy = open_first_view(bytes, rect).expect("first view");
        let lazy_sheet = lazy.sheet(full.active_sheet as usize).expect("lazy sheet");
        let left = cell_texts(&full, &full_sheet, rect);
        let right = cell_texts(lazy.workbook(), lazy_sheet, rect);
        assert_eq!(left, right);
    }

    // Catches: lazy first-view dropping row `ht` below the cell window so topLeft reveal scrolls short.
    #[test]
    fn lazy_keeps_row_heights_below_viewport() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/real/xlsx/poi-45540_classic_Footer.xlsx");
        let bytes = std::fs::read(&path).expect("fixture");
        let full = load_workbook(&bytes).expect("full");
        let full_sheet =
            parse_worksheet_at(&bytes, &full, full.active_sheet as usize).expect("full sheet");
        let lazy = open_first_view(
            &bytes,
            ViewportRect {
                r0: 0,
                c0: 0,
                r1: 36,
                c1: 14,
            },
        )
        .expect("first view");
        let lazy_sheet = lazy.sheet(full.active_sheet as usize).expect("lazy sheet");
        let full_m = create_grid_metrics(&full_sheet, GridMetricsOptions::default());
        let lazy_m = create_grid_metrics(lazy_sheet, GridMetricsOptions::default());
        // A91 is topLeftCell; row tops through that cell must match the full load.
        assert_eq!(lazy_m.row_top(90), full_m.row_top(90));
        assert_eq!(lazy_m.row_height(90), full_m.row_height(90));
    }

    // Catches: Apache POI 56644 (real corpus) lazy first-view must paint Customer row like full load.
    #[test]
    fn poi_56644_viewport_cell_text_matches_full_load() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/real/xlsx/poi-56644.xlsx");
        let bytes = std::fs::read(&path).expect("fixture");
        assert_rect_matches(
            &bytes,
            ViewportRect {
                r0: 0,
                c0: 0,
                r1: 36,
                c1: 14,
            },
        );
    }

    // Catches: a viewport-sized parse dropping or rewriting cell text relative to load_workbook.
    #[test]
    fn viewport_cell_text_matches_full_load() {
        let cells_1k = include_bytes!("../../../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let cells_100k = include_bytes!("../../../../../fixtures/generated/xlsx/cells_100k.xlsx");
        let top = ViewportRect {
            r0: 0,
            c0: 0,
            r1: 30,
            c1: 8,
        };
        assert_rect_matches(cells_1k, top);
        assert_rect_matches(cells_100k, top);
        let scrolled = ViewportRect {
            r0: 400,
            c0: 0,
            r1: 440,
            c1: 10,
        };
        let full = load_workbook(cells_100k).expect("full");
        let mut full_sheet = full.active_worksheet.clone().expect("sheet");
        full_sheet.ensure_dump_cells(&full.shared_strings);
        let mut lazy = open_first_view(cells_100k, top).expect("first view");
        assert!(lazy.ensure_viewport(0, scrolled).expect("scroll"));
        let lazy_sheet = lazy.sheet(0).expect("scrolled sheet");
        assert_eq!(
            cell_texts(&full, &full_sheet, scrolled),
            cell_texts(lazy.workbook(), lazy_sheet, scrolled)
        );
        let total_rows = full_sheet.cells.iter().map(|c| c.row).max().unwrap_or(0) + 1;
        assert!(
            lazy.rows_visited(0) * 4 < total_rows,
            "rows_visited {} should be well under {total_rows}",
            lazy.rows_visited(0)
        );
        assert!(lazy.shared_strings_resolved() < full.shared_strings.len() / 2);
        assert!(lazy.shared_strings_resolved() < 200);
    }

    // Catches: formulas without a cached value (openpyxl output, fullCalcOnLoad) opening blank (#680).
    #[test]
    fn open_first_view_computes_formula_without_cached_value() {
        let bytes = include_bytes!("../../../../../fixtures/agent-generated/openpyxl.xlsx");
        let view = ViewportRect {
            r0: 0,
            c0: 0,
            r1: 20,
            c1: 8,
        };
        let mut lazy = open_first_view(bytes, view).expect("first view");
        let b3 = lazy
            .sheet(0)
            .expect("sheet")
            .cells
            .iter()
            .find(|cell| cell.row == 2 && cell.col == 1)
            .expect("B3");
        assert_eq!(b3.formula.as_deref(), Some("SUM(B2:B2)"));
        assert!(
            matches!(b3.value, DumpCellValue::Number(n) if n == 42.0),
            "B3 must paint SUM(B2:B2) as 42 on open, got {:?}",
            b3.value
        );
        // Scrolling away and back re-streams the window; the computed value must survive.
        let far = ViewportRect {
            r0: 30,
            c0: 0,
            r1: 40,
            c1: 8,
        };
        lazy.ensure_sheet(0, far).expect("far");
        lazy.ensure_sheet(0, view).expect("back");
        let b3 = lazy
            .sheet(0)
            .expect("sheet")
            .cells
            .iter()
            .find(|cell| cell.row == 2 && cell.col == 1)
            .expect("B3");
        assert!(
            matches!(b3.value, DumpCellValue::Number(n) if n == 42.0),
            "B3 must keep 42 after re-stream, got {:?}",
            b3.value
        );
    }

    // Catches: edit soft-share materialize_worksheets_for_edit keeping a viewport-sized cell
    // store instead of the full sheet grid.
    #[test]
    fn materialize_for_edit_loads_full_sheet_not_viewport() {
        let cells_1k = include_bytes!("../../../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let view = ViewportRect {
            r0: 0,
            c0: 0,
            r1: 20,
            c1: 8,
        };
        let mut lazy = open_first_view(cells_1k, view).expect("first view");
        let viewport_cells = lazy.sheet(0).map(|s| s.cells.len()).unwrap_or(0);
        assert!(
            viewport_cells < 500,
            "precondition: viewport store is sparse ({viewport_cells} cells)"
        );
        let (_, sheets) = lazy
            .materialize_worksheets_for_edit()
            .expect("materialize for edit");
        let full = load_workbook(cells_1k).expect("full");
        let open_sheets = parse_all_worksheets(cells_1k, &full).expect("parse all");
        let open_count = open_sheets[0].as_ref().map(|s| s.cells.len()).unwrap_or(0);
        assert_eq!(sheets[0].cells.len(), open_count);
        assert!(sheets[0].cells.len() > viewport_cells);
    }

    // Catches: ensure_viewport / open_first_view allocating a second full copy of the package
    // (Handle + FirstView double retain, or scroll cloning Vec<u8>).
    #[test]
    fn first_view_shares_package_arc_across_scroll() {
        let raw = include_bytes!("../../../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = Arc::<[u8]>::from(raw.as_slice());
        let top = ViewportRect {
            r0: 0,
            c0: 0,
            r1: 20,
            c1: 8,
        };
        let scrolled = ViewportRect {
            r0: 40,
            c0: 0,
            r1: 60,
            c1: 8,
        };
        let mut lazy = open_first_view_arc(Arc::clone(&bytes), top).expect("first view");
        assert!(
            Arc::ptr_eq(&bytes, lazy.package_bytes().expect("bytes source")),
            "FirstView must retain the caller's Arc, not a fresh buffer"
        );
        assert_eq!(Arc::strong_count(&bytes), 2);
        assert!(lazy.ensure_viewport(0, scrolled).expect("scroll"));
        assert!(
            Arc::ptr_eq(&bytes, lazy.package_bytes().expect("bytes source")),
            "scroll must reopen over the same Arc"
        );
        assert_eq!(
            Arc::strong_count(&bytes),
            2,
            "scroll must not clone package bytes into another Arc/Vec"
        );
    }

    // Catches: first view inflating sheet2, pad.bin, the whole shared-string table, or every row.
    #[test]
    fn first_view_skips_other_sheets_pad_and_full_tables() {
        let pad = include_bytes!("../../../../../fixtures/generated/xlsx/cells_1k_pad_s.xlsx");
        let view = open_first_view(
            pad,
            ViewportRect {
                r0: 0,
                c0: 0,
                r1: 20,
                c1: 5,
            },
        )
        .expect("pad fixture");
        assert!(
            view.touched_parts().iter().any(|p| p.contains("sheet1")),
            "active sheet should be touched, got {:?}",
            view.touched_parts()
        );
        assert!(
            !view.touched_parts().iter().any(|p| p.contains("pad.bin")),
            "pad.bin was inflated: {:?}",
            view.touched_parts()
        );
        // Active sheet is streamed through EOF so merges/CF after sheetData are available, but
        // pad.bin and other sheets must stay untouched.
        assert!(
            view.parts_read.iter().any(|p| p.contains("sheet1")),
            "active sheet should finish so the post-sheetData tail is captured: {:?}",
            view.parts_read
        );

        let bytes = two_sheet_package();
        let full = load_workbook(&bytes).expect("full synthetic");
        let all = parse_all_worksheets(&bytes, &full).expect("editor path reads every sheet");
        let mut sheet2 = all.get(1).and_then(|s| s.as_ref()).expect("sheet2").clone();
        sheet2.ensure_dump_cells(&full.shared_strings);
        assert!(
            sheet2.cells.iter().any(|c| matches!(
                &c.value,
                DumpCellValue::String(s) if &**s == "only-sheet2"
            )),
            "parse_all_worksheets must still materialise sheet2"
        );
        let lazy = open_first_view(
            &bytes,
            ViewportRect {
                r0: 0,
                c0: 0,
                r1: 5,
                c1: 2,
            },
        )
        .expect("lazy synthetic");
        assert!(lazy.sheet(1).is_none());
        assert!(
            !lazy.touched_parts().iter().any(|p| p.contains("sheet2")),
            "sheet2 touched: {:?}",
            lazy.touched_parts()
        );
        assert!(
            !lazy.touched_parts().iter().any(|p| p.contains("pad.bin")),
            "synthetic pad touched: {:?}",
            lazy.touched_parts()
        );
        assert!(lazy.shared_strings_resolved() < 40);
        assert!(lazy.shared_strings_resolved() * 3 < full.shared_strings.len());
        assert!(
            !lazy.parts_read.iter().any(|p| p.contains("sharedStrings")),
            "shared strings inflated to EOF: {:?}",
            lazy.parts_read
        );
        assert!(lazy.rows_visited(0) < 40);
        // Viewport cell store stays small even though the sheet part finished.
        let cells = lazy.sheet(0).map(|s| s.cells.len()).unwrap_or(0);
        assert!(
            cells < 80,
            "kept {cells} cells; viewport should stay sparse"
        );
    }

    // Catches: early sheetData stop dropping mergeCells / used-range so selection parity fails.
    #[test]
    fn first_view_keeps_merges_and_used_extent() {
        let bytes = include_bytes!("../../../../../fixtures/generated/xlsx/cells_1k_merges.xlsx");
        let lazy = open_first_view(
            bytes,
            ViewportRect {
                r0: 0,
                c0: 0,
                r1: 25,
                c1: 10,
            },
        )
        .expect("merges fixture");
        let sheet = lazy.sheet(0).expect("active sheet");
        assert!(
            sheet.merges.iter().any(|m| {
                m.start.row == 0 && m.start.col == 0 && m.end.row == 1 && m.end.col == 1
            }),
            "A1:B2 merge missing: {:?}",
            sheet.merges
        );
        let dim = sheet.dimension.as_ref().expect("dimension");
        assert!(
            dim.end.row >= 49 && dim.end.col >= 19,
            "used extent should cover A1:T50-ish, got {:?}:{:?}",
            dim.start,
            dim.end
        );
        assert!(
            sheet.cells.len() < 600,
            "must not keep all 1k cells, kept {}",
            sheet.cells.len()
        );
        assert!(
            sheet.cells.len() < 1000,
            "viewport+slop store must stay under the full sheet"
        );
        assert!(lazy.rows_visited(0) < 50);
    }

    // Catches: trustworthy `<dimension>` not driving used extent / early-stop so first view
    // inflates the whole sheet (dim.end, A1 present, sheet1 touched but not finished).
    #[test]
    fn dimension_stops_inflate_at_viewport() {
        let bytes = sheet_with_dimension(200, "A1:B200");
        let view = ViewportRect {
            r0: 0,
            c0: 0,
            r1: 20,
            c1: 1,
        };
        let lazy = open_first_view(&bytes, view).expect("dimension sheet");
        let sheet = lazy.sheet(0).expect("active");
        let dim = sheet.dimension.as_ref().expect("dimension retained");
        assert!(
            dim.end.row >= 199 && dim.end.col >= 1,
            "extent should come from dimension, got {:?}:{:?}",
            dim.start,
            dim.end
        );
        assert!(
            lazy.rows_visited(0) < 50,
            "rows_visited {} should be O(viewport), not the full 200",
            lazy.rows_visited(0)
        );
        assert!(
            !lazy.parts_read.iter().any(|p| p.contains("sheet1")),
            "sheet1 must stop early (not in parts_read): {:?}",
            lazy.parts_read
        );
        assert!(
            lazy.touched_parts().iter().any(|p| p.contains("sheet1")),
            "sheet1 must still be touched"
        );
        assert!(
            sheet.cells.iter().any(|c| c.row == 0 && c.col == 0),
            "viewport cell A1 missing"
        );
    }

    // Catches: ensure_sheet_complete still SkipRows-tokenizing every post-viewport row when a
    // trustworthy `<dimension>` is present (should SeekTail instead).
    #[test]
    fn ensure_sheet_complete_seeks_tail_without_tokenizing_rows() {
        let bytes = sheet_with_dimension_and_merge(200, "A1:B200", "A1:B2");
        let view = ViewportRect {
            r0: 0,
            c0: 0,
            r1: 20,
            c1: 1,
        };
        let mut lazy = open_first_view(&bytes, view).expect("dimension sheet");
        assert!(
            !lazy.parts_read.iter().any(|p| p.contains("sheet1")),
            "first open must early-stop: {:?}",
            lazy.parts_read
        );
        assert!(
            lazy.rows_visited(0) < 50,
            "rows_visited {} should be O(viewport)",
            lazy.rows_visited(0)
        );
        assert!(
            lazy.sheet(0).map(|s| s.merges.is_empty()).unwrap_or(true),
            "merges absent until SeekTail complete"
        );
        assert!(lazy.ensure_sheet_complete(0).expect("SeekTail complete"));
        let sheet = lazy.sheet(0).expect("active");
        assert!(
            sheet.merges.iter().any(|m| {
                m.start.row == 0 && m.start.col == 0 && m.end.row == 1 && m.end.col == 1
            }),
            "SeekTail must keep mergeCells: {:?}",
            sheet.merges
        );
        assert!(
            lazy.parts_read.iter().any(|p| p.contains("sheet1")),
            "SeekTail must finish the part: {:?}",
            lazy.parts_read
        );
        assert!(
            lazy.rows_visited(0) < 50,
            "SeekTail must not count skipped rows as visited: {}",
            lazy.rows_visited(0)
        );
        assert!(!lazy.ensure_sheet_complete(0).expect("idempotent"));
    }

    // Catches: is_sheet_complete reporting true while merges are still unloaded after early-stop.
    #[test]
    fn is_sheet_complete_false_until_ensure_sheet_complete() {
        let bytes = sheet_with_dimension_and_merge(120, "A1:B120", "A1:B2");
        let view = ViewportRect {
            r0: 0,
            c0: 0,
            r1: 15,
            c1: 1,
        };
        let mut lazy = open_first_view(&bytes, view).expect("open");
        assert!(
            !lazy.is_sheet_complete(0),
            "truncated early-stop must report incomplete"
        );
        assert!(lazy.ensure_sheet_complete(0).expect("complete"));
        assert!(
            lazy.is_sheet_complete(0),
            "complete must flip is_sheet_complete"
        );
    }

    // Catches: a too-small `<dimension>` early-stopping and reporting a wrong used extent while
    // rows past the ref still exist (must fall back to SkipRows).
    #[test]
    fn undersized_dimension_falls_back_to_skip_rows() {
        let bytes = sheet_with_dimension(80, "A1:B2");
        let view = ViewportRect {
            r0: 0,
            c0: 0,
            r1: 20,
            c1: 1,
        };
        let lazy = open_first_view(&bytes, view).expect("undersized dimension");
        let sheet = lazy.sheet(0).expect("active");
        // Fallback finishes the part so merges/extents from the stream are available.
        assert!(
            lazy.parts_read.iter().any(|p| p.contains("sheet1")),
            "undersized dimension must fall back to full sheetData scan: {:?}",
            lazy.parts_read
        );
        // Catch is that we did not early-stop (parts_read); extent may still use the XML ref.
        assert!(
            sheet.dimension.as_ref().is_some_and(|d| d.end.row >= 1),
            "dimension should surface after fallback"
        );
        assert!(lazy.rows_visited(0) < 50);
    }

    fn sheet_with_dimension(n_rows: u32, dim_ref: &str) -> Vec<u8> {
        sheet_with_dimension_and_merge(n_rows, dim_ref, "")
    }

    fn sheet_with_dimension_and_merge(n_rows: u32, dim_ref: &str, merge_ref: &str) -> Vec<u8> {
        let mut rows = String::new();
        for r in 1..=n_rows {
            rows.push_str(&format!(
                "<row r=\"{r}\"><c r=\"A{r}\"><v>{r}</v></c><c r=\"B{r}\"><v>{}</v></c></row>",
                r * 2
            ));
        }
        let merge_xml = if merge_ref.is_empty() {
            String::new()
        } else {
            format!("<mergeCells count=\"1\"><mergeCell ref=\"{merge_ref}\"/></mergeCells>")
        };
        let sheet1 = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><dimension ref=\"{dim_ref}\"/><sheetData>{rows}</sheetData>{merge_xml}</worksheet>"
        );
        let workbook = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>";
        let wb_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>";
        let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>";
        let styles = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border/></borders><cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"1\"><xf xfId=\"0\"/></cellXfs></styleSheet>";
        let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/></Types>";
        stored_zip(&[
            ("[Content_Types].xml", content_types.as_bytes()),
            ("_rels/.rels", root_rels.as_bytes()),
            ("xl/workbook.xml", workbook.as_bytes()),
            ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet1.as_bytes()),
            ("xl/styles.xml", styles.as_bytes()),
        ])
    }

    fn two_sheet_package() -> Vec<u8> {
        let sst_count = 280;
        let mut sis = String::new();
        for i in 0..sst_count {
            sis.push_str(&format!("<si><t>s{i}</t></si>"));
        }
        let sst = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><sst xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" count=\"{sst_count}\" uniqueCount=\"{sst_count}\">{sis}</sst>"
        );
        let mut rows = String::new();
        for r in 1..=80 {
            rows.push_str(&format!(
                "<row r=\"{r}\"><c r=\"A{r}\" t=\"s\"><v>{}</v></c><c r=\"B{r}\"><v>{}</v></c></row>",
                r - 1,
                r * 3
            ));
        }
        let sheet1 = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData>{rows}</sheetData></worksheet>"
        );
        let sheet2 = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>only-sheet2</t></is></c></row></sheetData></worksheet>";
        let workbook = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"Sheet2\" sheetId=\"2\" r:id=\"rId2\"/></sheets></workbook>";
        let wb_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet2.xml\"/><Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings\" Target=\"sharedStrings.xml\"/><Relationship Id=\"rId4\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>";
        let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>";
        let styles = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border/></borders><cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"1\"><xf xfId=\"0\"/></cellXfs></styleSheet>";
        let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/worksheets/sheet2.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/sharedStrings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/><Override PartName=\"/xl/media/pad.bin\" ContentType=\"application/octet-stream\"/></Types>";
        let pad = vec![0xABu8; 64];
        stored_zip(&[
            ("[Content_Types].xml", content_types.as_bytes()),
            ("_rels/.rels", root_rels.as_bytes()),
            ("xl/workbook.xml", workbook.as_bytes()),
            ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet1.as_bytes()),
            ("xl/worksheets/sheet2.xml", sheet2.as_bytes()),
            ("xl/sharedStrings.xml", sst.as_bytes()),
            ("xl/styles.xml", styles.as_bytes()),
            ("xl/media/pad.bin", &pad),
        ])
    }

    /// One-sheet book around `sheet_xml` (a whole worksheet part).
    fn book_with_sheet(sheet_xml: &str) -> Vec<u8> {
        let workbook = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>";
        let wb_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>";
        let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>";
        let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/></Types>";
        stored_zip(&[
            ("[Content_Types].xml", content_types.as_bytes()),
            ("_rels/.rels", root_rels.as_bytes()),
            ("xl/workbook.xml", workbook.as_bytes()),
            ("xl/_rels/workbook.xml.rels", wb_rels.as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet_xml.as_bytes()),
        ])
    }

    #[test]
    fn rows_and_columns_no_sheet_has_do_not_stop_the_workbook() {
        // Catches: a `<row r="0">`, a `<col min="0">` or a row a billion points high in a damaged file stopping the whole
        // workbook from opening (#882).
        let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetFormatPr defaultRowHeight="1e308"/><cols><col min="0" max="2" width="20" customWidth="1"/><col min="7" max="0" width="9"/><col min="5" max="99999999999" width="12"/></cols><sheetData><row r="0" ht="4294967295" customHeight="1"><c><v>7</v></c></row><row r="4294967295" ht="20"/></sheetData></worksheet>"#;
        let bytes = book_with_sheet(sheet);
        let wb = crate::load_workbook(&bytes).expect("workbook");
        let sheets = crate::parse_all_worksheets(&bytes, &wb).expect("sheets");
        let sheet = sheets[0].as_ref().expect("a worksheet");
        assert!(sheet.row_info.keys().all(|r| *r <= crate::address::MAX_ROW));
        assert_eq!(sheet.columns.len(), 2);
        assert_eq!(sheet.columns[0].min, 0);
        assert!(!crate::dump_xlsx_view_ir_string(&wb, &sheets).is_empty());
    }

    /// Rows that only read right when slices end in the right places: a shared formula and a
    /// spill reaching rows read later, rows without `r` (numbered from the row before), a
    /// self-closing row and a row with its own height.
    fn tricky_rows(p: &str) -> String {
        let mut rows = format!(
            r#"<{p}row r="1"><{p}c r="A1"><{p}v>1</{p}v></{p}c><{p}c r="B1"><{p}f t="shared" ref="B1:B60" si="0">A1*2</{p}f><{p}v>2</{p}v></{p}c><{p}c r="C1" cm="1"><{p}f t="array" ref="C1:C40">SEQUENCE(40)</{p}f><{p}v>1</{p}v></{p}c></{p}row>"#
        );
        for r in 2..=60u32 {
            let attrs = match r {
                // A run of rows that carry no `r`: Excel numbers them after the row before.
                20..=29 => String::new(),
                30 => r#" r="30" ht="30" customHeight="1""#.to_owned(),
                _ => format!(r#" r="{r}""#),
            };
            if r == 45 {
                rows.push_str(&format!(r#"<{p}row r="45"/>"#));
                continue;
            }
            // Cells of an unnumbered row carry no address either: their place comes from the row's.
            let at = |col: &str| {
                if attrs.is_empty() {
                    String::new()
                } else {
                    format!(r#" r="{col}{r}""#)
                }
            };
            let spill = if r <= 40 {
                format!(r#"<{p}c{}><{p}v>{r}</{p}v></{p}c>"#, at("C"))
            } else {
                String::new()
            };
            rows.push_str(&format!(
                r#"<{p}row{attrs}><{p}c{}><{p}v>{r}</{p}v></{p}c><{p}c{}><{p}f t="shared" si="0"/><{p}v>{}</{p}v></{p}c>{spill}</{p}row>"#,
                at("A"),
                at("B"),
                r * 2
            ));
        }
        rows
    }

    // Catches: reading a sheet's rows a slice at a time (#1399) giving a different sheet than
    // reading it in one go: shared-formula children or spill cells that land in a later slice,
    // rows without `r` renumbered from the slice start, prefixed (`x:row`) parts cut in the wrong
    // place, or the `<dimension>` reserve / trailer read twice.
    #[test]
    fn sheet_read_in_slices_equals_one_go() {
        use crate::worksheet::{parse_worksheet, TEST_SLICE_BYTES};
        for p in ["", "x:"] {
            let ns = if p.is_empty() {
                r#"xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main""#
            } else {
                r#"xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main""#
            };
            let sheet = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><{p}worksheet {ns}><{p}dimension ref="A1:C60"/><{p}sheetData>{}</{p}sheetData><{p}mergeCells count="1"><{p}mergeCell ref="D1:E2"/></{p}mergeCells></{p}worksheet>"#,
                tricky_rows(p)
            );
            let bytes = book_with_sheet(&sheet);
            let ctx = || WorksheetContext {
                shared_strings: Vec::new(),
                xf_map: Vec::new(),
                date1904: false,
                palette: None,
                dxfs: Vec::new(),
                dynamic_cells: [1].into_iter().collect(),
                warnings: Vec::new(),
            };
            let part = "xl/worksheets/sheet1.xml";
            let state = crate::model::SheetState::Visible;
            let mut want = {
                let mut pkg = nitro_xml_opc::opc::Package::open(&bytes).expect("package");
                parse_worksheet(&mut ctx(), &mut pkg, part, "Sheet1", 1, state)
            };
            want.ensure_dump_cells(&[]);
            assert!(
                want.cells
                    .iter()
                    .any(|c| c.row == 55 && c.col == 1 && c.formula.as_deref() == Some("A56*2")),
                "fixture must exercise a late shared child ({p})"
            );
            assert!(
                want.cells
                    .iter()
                    .any(|c| c.row == 38 && c.col == 2 && c.spill_anchor().is_some()),
                "fixture must exercise a late spill cell ({p})"
            );
            assert!(
                want.cells.iter().any(|c| c.row == 24 && c.col == 0),
                "rows without r numbered after the row before ({p})"
            );
            for slice in [1, 60, 333, 1 << 20] {
                TEST_SLICE_BYTES.with(|c| c.set(slice));
                let mut pkg = nitro_xml_opc::opc::Package::open(&bytes).expect("package");
                let mut c = ctx();
                let mut job = SheetDataJob::begin(&mut pkg, part);
                let mut steps = 0;
                while !job.is_done() {
                    job.step(&mut c, part, || true);
                    steps += 1;
                    assert!(steps < 10_000, "a step reads something");
                }
                let mut got =
                    parse_worksheet_prepared(&mut c, &mut pkg, part, "Sheet1", 1, state, Some(job));
                got.ensure_dump_cells(&[]);
                assert_eq!(got, want, "prefix {p:?}, slice {slice}");
                if slice == 1 {
                    assert!(steps > 40, "tiny slices take many steps ({steps})");
                }
            }
            TEST_SLICE_BYTES.with(|c| c.set(256 * 1024));
        }
    }

    // Catches: turning editing on after a warm-up read in slices giving the editor different
    // sheets or strings than reading everything at unlock, or the warm-up never finishing.
    #[test]
    fn edit_warm_in_slices_equals_materialize_in_one_go() {
        use crate::worksheet::TEST_SLICE_BYTES;
        let cells_1k = include_bytes!("../../../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let view = ViewportRect {
            r0: 0,
            c0: 0,
            r1: 20,
            c1: 8,
        };
        for bytes in [two_sheet_package(), cells_1k.to_vec()] {
            TEST_SLICE_BYTES.with(|c| c.set(256 * 1024));
            let mut once = open_first_view(&bytes, view).expect("first view");
            let want = once.materialize_worksheets_for_edit().expect("one go");
            TEST_SLICE_BYTES.with(|c| c.set(500));
            let mut sliced = open_first_view(&bytes, view).expect("first view");
            assert!(!sliced.edit_warm_started());
            let mut calls = 0;
            let mut last = 0;
            loop {
                // One piece of work per call, as a worker out of time after each would do.
                let mut asked = 0;
                let p = sliced.warm_edit(|| {
                    asked += 1;
                    asked > 1
                });
                calls += 1;
                assert!(calls < 100_000);
                if p == -1 {
                    break;
                }
                assert!((last..=99).contains(&p), "progress {last} -> {p}");
                last = p;
            }
            assert!(calls > 5, "read in many calls ({calls})");
            let got = sliced
                .materialize_worksheets_for_edit()
                .expect("after warm-up");
            assert_eq!(got.1, want.1);
            assert_eq!(got.0.shared_strings, want.0.shared_strings);
            assert_eq!(got.0.warnings, want.0.warnings);
            assert_eq!(got.0.sheets.len(), want.0.sheets.len());
        }
        TEST_SLICE_BYTES.with(|c| c.set(256 * 1024));
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc: u32 = 0xFFFF_FFFF;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn stored_zip(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in parts {
            let offset = u32::try_from(out.len()).unwrap_or(u32::MAX);
            let crc = crc32(data);
            let size = u32::try_from(data.len()).unwrap_or(u32::MAX);
            let name_len = u16::try_from(name.len()).unwrap_or(u16::MAX);
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&name_len.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);

            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&size.to_le_bytes());
            central.extend_from_slice(&name_len.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = u32::try_from(out.len()).unwrap_or(u32::MAX);
        let count = u16::try_from(parts.len()).unwrap_or(u16::MAX);
        let cd_size = u32::try_from(central.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }
}
