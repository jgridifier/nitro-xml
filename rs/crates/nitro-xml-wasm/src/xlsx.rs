// SPDX-License-Identifier: MIT
//! Xlsx viewer state and engine API (#19).

use crate::events::{Event, MOD_ALT, MOD_CTRL, MOD_META, MOD_SHIFT};
use crate::transport::StringTable;
use crate::xlsx_edit::{apply_surface_key, arrow_delta};
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::editor::EditorSession;
use nitro_xml_xlsx::model::ActiveWorksheet;
use nitro_xml_xlsx::model::{CellAddress, CellRange, SheetSelection};
use nitro_xml_xlsx::render::{
    all_range, arrow_origin, clamped_hit, ctrl_arrow_target, current_region_or_all,
    extend_selection, header_sizes, hit, last_used_cell, moving_end, navigate_arrow,
    scroll_to_reveal, select_cell, selection_ref, Arrow, HitArea, HitInput,
};
use nitro_xml_xlsx::render::{EditOverlay, EditorPaintHints};
use nitro_xml_xlsx::tab_color::read_tab_colors;
use nitro_xml_xlsx::view::metrics::{create_grid_metrics, GridMetrics, GridMetricsOptions};
use nitro_xml_xlsx::view::sheets_ref::AllSheetsRef;
use std::collections::HashMap;
use std::sync::Arc;

use nitro_xml_xlsx::{
    cell_range_json, cell_values_json, clipped_dims, column_display_texts, hyperlink_at,
    load_workbook_meta, open_first_view_arc, paint_grid_frame, paint_grid_frame_host,
    parse_all_worksheets, parse_range, parse_worksheet_at, search_sheets, search_workbook,
    visible_cell_text_tsv, visible_cell_text_tsv_dense, visible_sheets_json, FirstView,
    GridPaintViewport, SearchOptions, ViewportRect, WorkbookSlice,
};
use serde_json::Value;
const DEFAULT_W: i32 = 800;
const DEFAULT_H: i32 = 600;

/// Pointer drag of an inserted chart (#606): move from the body, resize from one of the eight handles.
struct ChartDrag {
    id: u32,
    /// The handle grabbed, or `None` when the body moves the chart.
    handle: Option<nitro_xml_xlsx::edit::chart::ChartHandle>,
    start: (i32, i32),
    /// Plane box `(x, y, w, h)` at 100% zoom when the drag began.
    orig: (i64, i64, i64, i64),
    /// Where the chart was anchored when the drag began.
    was: nitro_xml_xlsx::model::DrawingAnchor,
    /// Box the pointer has dragged it to; `None` until it moves.
    now: Option<(i64, i64, i64, i64)>,
}

/// Reach (px, each way from its centre) of a selected chart's resize handle.
const CHART_HANDLE_HIT_PX: i64 = 6;

/// Fill-handle drag: `src` is the selection being extended, `to` the pending extension.
struct FillDrag {
    src: CellRange,
    to: Option<(&'static str, u32)>,
}

impl FillDrag {
    /// The block the fill will occupy (source plus extension).
    fn area(&self) -> CellRange {
        let mut r = self.src.clone();
        match self.to {
            Some(("down", n)) => r.end.row += n,
            Some(("up", n)) => r.start.row -= n.min(r.start.row),
            Some(("right", n)) => r.end.col += n,
            Some(("left", n)) => r.start.col -= n.min(r.start.col),
            _ => {}
        }
        r
    }
}

/// A finished fill-handle drag (or double-click), as the Auto Fill Options button re-does it.
#[derive(Clone)]
pub(crate) struct LastFill {
    src: CellRange,
    dir: &'static str,
    count: u32,
    /// The mode of the fill now on the sheet: "series", "copy", "formats" or "noformats".
    mode: &'static str,
    /// The undo history's shape right after the fill (steps done, steps waiting for a redo): any later edit or undo moves it.
    shape: (usize, usize),
}

impl LastFill {
    /// The block the fill covers: the source plus the lines added.
    fn area(&self) -> CellRange {
        FillDrag {
            src: self.src.clone(),
            to: Some((self.dir, self.count)),
        }
        .area()
    }
}

pub struct XlsxState {
    pub workbook: WorkbookSlice,
    pub sheets: Vec<Option<ActiveWorksheet>>,
    pub active: usize,
    pub scroll_x: i32,
    pub scroll_y: i32,
    pub viewport_w: i32,
    pub viewport_h: i32,
    /// Shell-driven zoom percent; `None` uses sheet view zoom.
    pub zoom_pct: Option<f64>,
    /// Last cell visited while a primary-button cell drag is active.
    drag: Option<(u32, u32)>,
    /// A point-mode drag is extending the reference being typed into a formula.
    point_drag: bool,
    /// Pointing changed the text being edited from the grid: the formula bar has to follow.
    edit_text_moved: bool,
    /// In-flight fill-handle drag (#fill): the source block and the area it will cover.
    fill: Option<FillDrag>,
    /// The fill the Auto Fill Options button can still re-do: nothing has been edited, selected or typed since.
    pub(crate) last_fill: Option<LastFill>,
    /// The inserted chart (by id) drawn as selected; Delete removes it.
    pub(crate) selected_chart: Option<u32>,
    /// The buttons of the slicers on the sheet shown, worked out for that sheet (`slicers_for`) until an edit touches
    /// what they read.
    pub(crate) slicers: nitro_xml_xlsx::render::SlicerPaint,
    pub(crate) slicers_for: Option<usize>,
    /// The PivotTables those buttons were worked out from.
    pub(crate) slicers_pivots: std::collections::BTreeMap<u32, usize>,
    chart_drag: Option<ChartDrag>,
    /// Viewport-sized workbook. `None` after a search or hyperlink lookup upgrades to the full
    /// full materialise path (those need every cell, not the painted window).
    pub(crate) lazy: Option<FirstView>,
    /// Live edit session when the document is not read-only (#69).
    pub edit: Option<EditorSession>,
    /// Re-apply `topLeftCell` after the host's first real `Resize` (open uses a default
    /// 800×600 until the visual/loader reports the stage size).
    pending_view_scroll: bool,
    /// Defer `ensure_sheet_complete` until the next frame so first paint stays O(viewport).
    /// Set after the first paint when the active sheet is still truncated.
    pending_tail_complete: bool,
    /// The grid part (everything before the overlay) of the last frame the host took: what its page holds.
    painted_base: Vec<u8>,
    /// The grid part of the last frame painted, when it differs from `painted_base`; the host holds it once the
    /// frame is taken. `None`: the same grid as `painted_base`.
    next_base: Option<Vec<u8>>,
    /// Edit host owns the full grid; viewer `sheets` slots stay empty until a structure sync.
    pub(crate) grid_in_host: bool,
    /// Host `gridlines` option (`Some(false)` = hide): paint-only, never saved.
    pub gridlines: Option<bool>,
    /// Host `headings` option (`Some(false)` = hide), paint-only like `gridlines`.
    pub headings: Option<bool>,
    /// Paint pivots as plain cells (visual parity harness only), see `GridPaintViewport::hide_pivots`.
    pub hide_pivots: bool,
    /// `sheetPr/tabColor` by sheet id, read once at open (#765).
    tab_colors: HashMap<u32, String>,
    /// `(origin col, row, col)` of the last Tab move. Enter returns to the origin column while
    /// the active cell is still where that Tab left it (Excel's type-across-a-row-then-Enter).
    pub(crate) tab_trail: Option<(u32, u32, u32)>,
    /// Last fill colour applied from the ribbon, as 6-char hex or "none". Synced to chrome render.
    pub last_fill_color: String,
    /// Last font colour applied from the ribbon, as 6-char hex or "auto".
    pub last_font_color: String,
    /// A commit the data-validation rules refused; the cell editor stays open until answered (#777).
    pub(crate) pending_validation: Option<crate::xlsx_edit::PendingValidation>,
    /// The user accepted a Warning/Information alert: the next commit skips the check.
    pub(crate) validation_allow: bool,
    /// Print pass: the plan of the active sheet and the page being painted in place of the grid view.
    print: Option<(nitro_xml_xlsx::print::PrintPlan, Option<usize>)>,
    /// Go To's recent references, most recent first (`Sheet2!$A$1:$B$4`); session-only, never saved (#1060).
    pub(crate) recent_goto: Vec<String>,
    /// Formulas > Trace Precedents / Dependents: the arrows shown, session-only.
    pub(crate) trace: nitro_xml_xlsx::trace::Trace,
    /// The formula an open Evaluate Formula dialog is working through.
    pub(crate) evaluation: Option<nitro_xml_xlsx::formula::evaluate::Evaluation>,
}

/// What `getRange()` reads besides values (#630).
#[derive(Clone, Copy, Default)]
pub struct RangeReads {
    pub formulas: bool,
    pub formats: bool,
    pub styles: bool,
}

impl XlsxState {
    /// Open via the shared package `Arc` so [`FirstView`] does not retain a second copy.
    pub fn open(bytes: Arc<[u8]>) -> Result<(Self, Vec<String>), String> {
        let mut first = open_first_view_arc(Arc::clone(&bytes), default_cell_rect())?;
        let warnings = first.workbook().warnings.clone();
        let workbook = first.workbook().clone();
        let tab_colors = read_tab_colors(&bytes, &workbook)?;
        let mut sheets: Vec<Option<ActiveWorksheet>> = vec![None; workbook.sheets.len()];
        let active = workbook.active_sheet as usize;
        // `workbook.active_worksheet` stays `None`: nothing in the wasm path reads it (it only feeds
        // the dump/JSON oracle), and filling it cost a full second copy of the sheet.
        // When the first-view sheet is already complete, take it out of FirstView so open does
        // not hold two copies (#30 peak_mem). Truncated sheets keep a clone — `ensure_sheet`
        // still needs the lazy copy to preserve merges/CF across re-stream.
        if active < sheets.len() {
            sheets[active] = if first.is_sheet_complete(active) {
                first.take_sheet(active)
            } else {
                first.sheet(active).cloned()
            };
        }
        Ok((
            Self {
                workbook,
                sheets,
                active,
                scroll_x: 0,
                scroll_y: 0,
                viewport_w: DEFAULT_W,
                viewport_h: DEFAULT_H,
                zoom_pct: None,
                drag: None,
                point_drag: false,
                edit_text_moved: false,
                fill: None,
                last_fill: None,
                selected_chart: None,
                slicers: Default::default(),
                slicers_for: None,
                slicers_pivots: Default::default(),
                chart_drag: None,
                lazy: Some(first),
                edit: None,
                // Apply after the host Resize so reveal uses the real stage size.
                pending_view_scroll: true,
                pending_tail_complete: false,
                painted_base: Vec::new(),
                next_base: None,
                grid_in_host: false,
                gridlines: None,
                hide_pivots: false,
                headings: None,
                tab_colors,
                tab_trail: None,
                last_fill_color: "FFFF00".to_string(),
                last_font_color: "FF0000".to_string(),
                pending_validation: None,
                validation_allow: false,
                print: None,
                recent_goto: Vec::new(),
                trace: Default::default(),
                evaluation: None,
            },
            warnings,
        ))
    }

    /// Mutable worksheet for navigation / selection (viewer slot or edit host when [`grid_in_host`]).
    pub(crate) fn sheet_mut(&mut self, index: usize) -> Option<&mut ActiveWorksheet> {
        if self.grid_in_host {
            return self
                .edit
                .as_mut()
                .and_then(|e| e.host_mut().sheets.get_mut(index));
        }
        self.sheets.get_mut(index)?.as_mut()
    }

    pub(crate) fn sheet_ref(&self, index: usize) -> Option<&ActiveWorksheet> {
        if self.grid_in_host {
            return self.edit.as_ref().and_then(|e| e.host().sheets.get(index));
        }
        self.sheets.get(index)?.as_ref()
    }

    /// True when the active sheet's post-`sheetData` shell (merges/CF/DV) is loaded.
    pub fn sheet_tail_complete(&self) -> bool {
        match &self.lazy {
            None => true,
            Some(lazy) => lazy.is_sheet_complete(self.active) && !self.pending_tail_complete,
        }
    }

    /// Run deferred `ensure_sheet_complete` once (next tick after first paint).
    /// Returns true when the shell was (re)loaded and a repaint is required.
    pub fn flush_pending_tail(&mut self) -> bool {
        if !self.pending_tail_complete {
            return false;
        }
        // Editing is being turned on: that read takes the whole part, merges and formats included,
        // so a second read of the sheet's tail would only hold the worker up (#1399).
        if self.edit.is_none() && self.lazy.as_ref().is_some_and(|l| l.edit_warm_started()) {
            return false;
        }
        self.pending_tail_complete = false;
        match self.ensure_merges_ready() {
            Ok(()) => true,
            Err(_) => false,
        }
    }

    pub fn set_zoom_pct(&mut self, zoom_pct: f64) {
        self.zoom_pct = Some(zoom_pct);
    }

    /// Active sheet `zoomScale` (percent). Used to seed shell zoom on open/sheet switch
    /// so live paint matches upstream (`sheet.view.zoom` when no override).
    pub fn active_view_zoom(&self) -> f64 {
        self.sheet_ref(self.active)
            .map(|s| s.view.zoom)
            .filter(|z| z.is_finite() && *z > 0.0)
            .unwrap_or(100.0)
    }

    /// Apply an A1 selection ref to the active sheet view (paints `.xg-outline`).
    /// Returns the normalized ref string (`A1` / `A1:B2`) for shell UI parity.
    ///
    /// `A1:C5|B2` selects the range with `B2` as its active cell (the cell typing goes into); without the `|` the
    /// active cell is the range's top-left corner. An active cell outside the range is refused.
    pub fn apply_selection_ref(&mut self, range_ref: &str) -> Result<String, String> {
        self.selected_chart = None;
        let _ = self.ensure_merges_ready();
        let (range_ref, active_ref) = match range_ref.split_once('|') {
            Some((range, active)) => (range, Some(active)),
            None => (range_ref, None),
        };
        let range = parse_range(range_ref).ok_or_else(|| format!("invalid range {range_ref}"))?;
        let active = match active_ref {
            None => range.start,
            Some(text) => {
                let cell = nitro_xml_xlsx::address::parse_address(text)
                    .ok_or_else(|| format!("invalid active cell {text}"))?;
                let inside = (range.start.row..=range.end.row).contains(&cell.row)
                    && (range.start.col..=range.end.col).contains(&cell.col);
                if !inside {
                    return Err(format!("active cell {text} is outside {range_ref}"));
                }
                cell
            }
        };
        // The viewer syncs its own selection here: any other block than the one just filled ends the fill's options.
        if self.last_fill.as_ref().is_some_and(|l| l.area() != range) {
            self.last_fill = None;
        }
        let sheet = self
            .sheet_mut(self.active)
            .ok_or_else(|| "no active sheet".to_string())?;
        let selection = SheetSelection {
            active,
            anchor: range.start,
            ranges: vec![CellRange {
                start: range.start,
                end: range.end,
            }],
        };
        let normalized = selection_ref(&selection);
        sheet.view.selection = Some(selection);
        Ok(normalized)
    }

    /// Load post-`sheetData` merges/CF/DV when first-view stopped early on `<dimension>`.
    /// Called from selection and from the deferred post-first-paint flush — not from the
    /// first paint itself (that stays O(viewport) for WASM TTFV).
    fn ensure_merges_ready(&mut self) -> Result<(), String> {
        self.pending_tail_complete = false;
        if self.edit.is_some() || self.grid_in_host {
            return Ok(());
        }
        let Some(lazy) = self.lazy.as_mut() else {
            return Ok(());
        };
        let active = self.active;
        if !lazy.ensure_sheet_complete(active)? {
            return Ok(());
        }
        let Some(ws) = lazy.sheet(active).cloned() else {
            return Ok(());
        };
        let kept_sel = self
            .sheets
            .get(active)
            .and_then(|s| s.as_ref())
            .and_then(|s| s.view.selection.clone());
        let mut ws = ws;
        if let Some(sel) = kept_sel {
            ws.view.selection = Some(sel);
        }
        if let Some(slot) = self.sheets.get_mut(active) {
            *slot = Some(ws);
        }
        Ok(())
    }

    /// Painted selection as an A1 ref (`1:1048576` for the whole sheet).
    pub fn selection_ref_now(&self) -> Option<String> {
        self.sheet_ref(self.active)
            .and_then(|s| s.view.selection.as_ref())
            .map(selection_ref)
    }

    /// Scroll so `(row, col)` is fully visible (upstream `GridView.reveal` / `scrollToReveal`).
    pub fn scroll_to_cell(&mut self, row: u32, col: u32) {
        let Some((metrics, header, frozen_rows, frozen_cols)) =
            self.sheet_ref(self.active).map(|sheet| {
                let metrics = grid_metrics(sheet, self.zoom_pct, self.headings);
                let header = header_sizes(sheet, &metrics, metrics.last_row);
                let (frozen_rows, frozen_cols) = sheet
                    .view
                    .freeze
                    .as_ref()
                    .map(|f| (f.rows, f.cols))
                    .unwrap_or((0, 0));
                (metrics, header, frozen_rows, frozen_cols)
            })
        else {
            self.scroll_x = 0;
            self.scroll_y = 0;
            return;
        };
        let (sx, sy) = scroll_to_reveal(
            &metrics,
            self.scroll_x,
            self.scroll_y,
            self.viewport_w,
            self.viewport_h,
            header.w,
            header.h,
            frozen_rows,
            frozen_cols,
            row,
            col,
        );
        self.scroll_x = sx;
        self.scroll_y = sy;
    }

    /// Apply `sheetView/@topLeftCell` like upstream `grid/index.ts` on workbook/sheet show:
    /// reset scroll to origin, then `reveal(topLeft)`.
    pub fn apply_saved_top_left(&mut self) {
        self.scroll_x = 0;
        self.scroll_y = 0;
        let top = self.sheet_ref(self.active).and_then(|s| s.view.top_left);
        if let Some(addr) = top {
            self.scroll_to_cell(addr.row, addr.col);
        }
    }

    pub(crate) fn ensure_sheet_parsed(&mut self, bytes: &[u8], index: usize) -> Result<(), String> {
        if index >= self.sheets.len() {
            return Err(format!("sheet index {} out of range", index));
        }
        if self.lazy.is_some() {
            let rect = self.current_cell_rect();
            return self.sync_lazy_sheet(index, rect);
        }
        if self.sheets[index].is_none() {
            let ws = parse_worksheet_at(bytes, &self.workbook, index)?;
            self.sheets[index] = Some(ws);
        }
        Ok(())
    }

    /// Drop the lazy first-view (and any deferred SeekTail). Used when materialising the
    /// full workbook for search / hyperlinks — not on `ensure_edit` (heap cost).
    pub fn drop_lazy_view(&mut self) {
        self.lazy = None;
        self.pending_tail_complete = false;
    }

    /// Test seam: whether the open path still holds a lazy FirstView.
    #[cfg(test)]
    pub fn lazy_is_some_for_test(&self) -> bool {
        self.lazy.is_some()
    }

    pub(crate) fn lazy_first_view_mut(&mut self) -> Option<&mut FirstView> {
        self.lazy.as_mut()
    }

    pub(crate) fn clear_pending_tail_complete(&mut self) {
        self.pending_tail_complete = false;
    }

    /// Replace the lazy window with a full parse so search and hyperlinks see every cell.
    pub(crate) fn materialise_full(&mut self, bytes: &[u8]) -> Result<(), String> {
        if self.lazy.is_none() {
            return Ok(());
        }
        let sels: Vec<Option<SheetSelection>> = self
            .sheets
            .iter()
            .map(|s| s.as_ref().and_then(|sh| sh.view.selection.clone()))
            .collect();
        let workbook = load_workbook_meta(bytes)?;
        let mut parsed = parse_all_worksheets(bytes, &workbook)?;
        for (i, sel) in sels.into_iter().enumerate() {
            if let (Some(sel), Some(Some(sh))) = (sel, parsed.get_mut(i)) {
                sh.view.selection = Some(sel);
            }
        }
        self.sheets = parsed;
        self.workbook = workbook;
        // Search / hyperlinks parse outside the lazy loader: keep the open-time formula
        // values (#680) the windows were painting.
        if let Some(lazy) = self.lazy.as_mut() {
            lazy.apply_open_calc_to(&mut self.sheets);
        }
        self.drop_lazy_view();
        Ok(())
    }

    /// A chart whose series have `c:f` references and no cached values is drawn from the cells it
    /// names. Load the sheets those references point at (through defined names too) and no others.
    /// In lazy mode only the first-view window of the active sheet is held and there is no per-sheet
    /// full load, so that case falls back to the full parse search uses (`materialise_full`).
    /// Charts with caches never trigger either.
    fn ensure_chart_cells(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.ensure_chart_cells_with(bytes, parse_worksheet_at)
    }

    /// [`Self::ensure_chart_cells`] with the one-sheet loader passed in (a test fails or records it).
    pub(crate) fn ensure_chart_cells_with(
        &mut self,
        bytes: &[u8],
        load: fn(&[u8], &WorkbookSlice, usize) -> Result<ActiveWorksheet, String>,
    ) -> Result<(), String> {
        // With an edit session every sheet is already in the edit host (the viewer's copy is synced from it):
        // loading again would re-parse the file as opened over the edits (`materialise_full` in lazy mode).
        if self.edit.is_some() {
            return Ok(());
        }
        let active = self.active;
        let Some(sheet) = self.sheet_ref(active) else {
            return Ok(());
        };
        let scope = Some(active as u32);
        let mut wanted: Vec<usize> = Vec::new();
        for d in &sheet.drawings {
            if let nitro_xml_xlsx::model::DrawingObject::Chart { chart_xml, .. } = d {
                for i in nitro_xml_xlsx::render::chart_ref_sheets(&self.workbook, chart_xml, scope)
                {
                    if !wanted.contains(&i) {
                        wanted.push(i);
                    }
                }
            }
        }
        if wanted.is_empty() {
            return Ok(());
        }
        if self.lazy.is_some() {
            return self.materialise_full(bytes);
        }
        let mut failed = Vec::new();
        for i in wanted {
            if self.sheets.get(i).is_some_and(|s| s.is_none()) {
                match load(bytes, &self.workbook, i) {
                    Ok(ws) => self.sheets[i] = Some(ws),
                    Err(e) => failed.push(format!("sheet {i}: {e}")),
                }
            }
        }
        if failed.is_empty() {
            Ok(())
        } else {
            Err(failed.join("; "))
        }
    }

    fn sync_lazy_sheet(&mut self, index: usize, rect: ViewportRect) -> Result<(), String> {
        let lazy = self
            .lazy
            .as_mut()
            .ok_or_else(|| "lazy view closed".to_string())?;
        let has_prev = self.sheets.get(index).and_then(|s| s.as_ref()).is_some();
        // Covered window + local sheet: keep runtime selection / view state (no 1M-cell clone).
        if has_prev && lazy.covers_viewport(index, rect) {
            return Ok(());
        }
        let prev = self.sheets.get(index).and_then(|s| s.as_ref()).cloned();
        let reloaded = lazy.ensure_sheet(index, rect)?;
        if !reloaded && prev.is_some() {
            return Ok(());
        }
        let ws = self
            .lazy
            .as_ref()
            .and_then(|lazy| lazy.sheet(index).cloned());
        if let Some(mut ws) = ws {
            if let Some(old) = prev {
                // FirstView clones the file's sheetView; preserve the live selection.
                ws.view.selection = old.view.selection;
            }
            if index < self.sheets.len() {
                self.sheets[index] = Some(ws);
            }
        }
        Ok(())
    }

    fn current_cell_rect(&self) -> ViewportRect {
        let Some(sheet) = self.sheet_ref(self.active) else {
            return default_cell_rect();
        };
        let metrics = grid_metrics(sheet, self.zoom_pct, self.headings);
        let header = header_sizes(sheet, &metrics, metrics.last_row);
        let (frozen_rows, frozen_cols) = sheet
            .view
            .freeze
            .as_ref()
            .map(|f| (f.rows, f.cols))
            .unwrap_or((0, 0));
        let frozen_h = if frozen_rows > 0 {
            metrics.row_top(frozen_rows)
        } else {
            0
        };
        let frozen_w = if frozen_cols > 0 {
            metrics.col_left(frozen_cols)
        } else {
            0
        };
        let top = frozen_h + self.scroll_y.max(0);
        let left = frozen_w + self.scroll_x.max(0);
        let bottom = top + (self.viewport_h - header.h - frozen_h).max(0);
        let right = left + (self.viewport_w - header.w - frozen_w).max(0);
        let r0 = metrics.row_at(top);
        let r1 = metrics.row_at(bottom.saturating_sub(1).max(top));
        let c0 = metrics.col_at(left);
        let c1 = metrics.col_at(right.saturating_sub(1).max(left));
        ViewportRect {
            r0: r0.min(r1),
            c0: c0.min(c1),
            r1: r0.max(r1),
            c1: c0.max(c1),
        }
    }

    pub fn set_active_sheet(&mut self, bytes: &[u8], index: usize) -> Result<(), String> {
        if index >= self.workbook.sheets.len() {
            return Err(format!("sheet index {} out of range", index));
        }
        if self.edit.is_none() && !self.grid_in_host {
            self.ensure_sheet_parsed(bytes, index)?;
        }
        // The edit host's workbook is what a save writes `activeTab` from: it must follow the tab the user is on.
        if let Some(edit) = self.edit.as_mut() {
            let host = edit.host_mut();
            if index >= host.sheets.len() {
                return Err(format!(
                    "sheet index {index} out of range for the edit session ({} sheets)",
                    host.sheets.len()
                ));
            }
            host.workbook.active_sheet = index as u32;
        }
        self.active = index;
        self.workbook.active_sheet = index as u32;
        // Upstream resets scroll then reveal(topLeft) on sheet change.
        self.apply_saved_top_left();
        self.pending_view_scroll = false;
        Ok(())
    }

    /// Set absolute host scroll offsets, bounded by the rendered grid extent. Refused (not dropped)
    /// when the active sheet is unreachable.
    pub fn set_host_scroll(&mut self, left: Option<f64>, top: Option<f64>) -> Result<(), String> {
        // The edit host owns the grid once it is open, so `sheets[active]` is empty there.
        let Some(sheet) = self.sheet_ref(self.active) else {
            return Err(format!("no active sheet {} to scroll", self.active));
        };
        let m = grid_metrics(sheet, self.zoom_pct, self.headings);
        let max_x = (m.col_left(m.last_col + 1) - self.viewport_w).max(0);
        let max_y = (m.row_top(m.last_row + 1) - self.viewport_h).max(0);
        if let Some(v) = left {
            self.scroll_x = (v as i32).clamp(0, max_x);
        }
        if let Some(v) = top {
            self.scroll_y = (v as i32).clamp(0, max_y);
        }
        self.pending_view_scroll = false;
        Ok(())
    }

    pub fn viewport(&self) -> GridPaintViewport {
        // The edit host owns the grid once it is open (`grid_in_host`), so ask for the live sheet.
        let (frozen_rows, frozen_cols) = self.frozen_counts();
        GridPaintViewport {
            scroll_x: self.scroll_x,
            scroll_y: self.scroll_y,
            width: self.viewport_w,
            height: self.viewport_h,
            frozen_rows,
            frozen_cols,
            zoom_pct: self.zoom_pct,
            gridlines: self.gridlines,
            headings: self.headings,
            hide_pivots: self.hide_pivots,
        }
    }

    /// Plan the active sheet's printout and keep the plan for [`Self::print_page`]. Parses the whole
    /// sheet: the viewer's first view holds only the rows near the screen.
    pub fn print_plan(&mut self, bytes: &[u8]) -> Result<Value, nitro_xml_xlsx::print::PrintError> {
        // With an edit session the host holds the whole, current workbook. `materialise_full` re-parses
        // the file as opened, so using it here would print the sheet without the edits made since
        // (a fill leaves the viewer's copy to a later sync, and an empty file printed as empty).
        if self.edit.is_none() {
            self.materialise_full(bytes)
                .map_err(|message| nitro_xml_xlsx::print::PrintError {
                    code: "open_failed",
                    message,
                })?;
        }
        let active = self.active;
        let (workbook, sheet) = match self.edit.as_ref() {
            Some(edit) => (&edit.host().workbook, edit.host().sheets.get(active)),
            None => (&self.workbook, self.sheet_ref(active)),
        };
        let sheet = sheet.ok_or_else(|| nitro_xml_xlsx::print::PrintError {
            code: "print_empty",
            message: "the active sheet is not loaded".into(),
        })?;
        let plan = nitro_xml_xlsx::print::plan_sheet(workbook, active, sheet)?;
        let json = plan.to_json(&sheet.name);
        self.print = Some((plan, None));
        Ok(json)
    }

    /// Paint page `index` of the plan in place of the grid view; `None` goes back to the view.
    pub fn print_page(&mut self, index: Option<usize>) -> Result<(), String> {
        let Some((plan, page)) = self.print.as_mut() else {
            return Err("host-print-plan has not run".into());
        };
        if let Some(i) = index {
            if i >= plan.pages.len() {
                return Err(format!("print page {i} of {}", plan.pages.len()));
            }
        }
        *page = index;
        Ok(())
    }

    pub fn print_end(&mut self) {
        self.print = None;
    }

    pub fn paint(
        &mut self,
        bytes: &[u8],
        strings: &mut StringTable,
        commands: &mut nitro_xml_render::CommandBuffer,
        measures: &mut nitro_xml_render::MeasureBatch,
    ) {
        // Once cells have been edited a chart's cache may be out of date, so its series follow the cells.
        self.workbook.charts_follow_cells = self
            .edit
            .as_ref()
            .is_some_and(|edit| edit.host().cells_edited());
        if let Some((plan, Some(page))) = &self.print {
            let active = self.active;
            if let Some(sheet) = self.sheet_ref(active) {
                let all = if self.grid_in_host {
                    AllSheetsRef::Dense(&self.edit.as_ref().expect("grid_in_host").host().sheets)
                } else {
                    AllSheetsRef::Sparse(&self.sheets)
                };
                let mut intern = |s: &str| strings.intern(s);
                nitro_xml_xlsx::render::paint_print_page(
                    commands,
                    &mut intern,
                    measures,
                    &self.workbook,
                    sheet,
                    active,
                    all,
                    &plan.setup,
                    &plan.pages[*page],
                );
                return;
            }
        }
        if self.lazy.is_some() {
            // Inert lazy while editing: paint uses the edit-synced grid + cell_pos without
            // re-stream/replace (cells_1m edit-tick outliers).
            if self.edit.is_none() {
                // First paint stays O(viewport). Schedule post-sheetData shell for the next tick.
                let needs_tail = self
                    .lazy
                    .as_ref()
                    .is_some_and(|lazy| !lazy.is_sheet_complete(self.active));
                if needs_tail {
                    self.pending_tail_complete = true;
                }
                let rect = self.current_cell_rect();
                let active = self.active;
                if self.sync_lazy_sheet(active, rect).is_err() {
                    return;
                }
            }
        } else if !self.grid_in_host && self.ensure_sheet_parsed(bytes, self.active).is_err() {
            // With the grid in the edit host there is nothing to read from the file: a sheet added in this session
            // is not in it (the failed read left the previous sheet's cells on screen), and one that is was parsed again.
            return;
        }
        if !self.grid_in_host {
            // A failed load must not blank the grid: the chart's refs into the unloaded sheet are
            // reported as a notice (the load error's text included) and the rest paints.
            if let Err(e) = self.ensure_chart_cells(bytes) {
                nitro_xml::opc::opc::notices::note(nitro_xml::opc::opc::notices::Notice {
                    code: "unsupported_content",
                    part: String::new(),
                    message: format!("Chart data could not be loaded: {e}."),
                });
            }
        }
        self.ensure_slicers(bytes);
        let viewport = self.viewport();
        let hints = self.editor_paint_hints();
        let active = self.active;
        let workbook = &self.workbook;
        let mut intern = |s: &str| strings.intern(s);
        let overlay = if self.grid_in_host {
            let host_sheets = &self.edit.as_ref().expect("grid_in_host").host().sheets;
            paint_grid_frame_host(
                commands,
                &mut intern,
                measures,
                workbook,
                host_sheets,
                active,
                &viewport,
                &hints,
            )
        } else {
            let sheets_ref = &self.sheets;
            let sheet = sheets_ref[active].as_ref().expect("parsed");
            paint_grid_frame(
                commands,
                &mut intern,
                measures,
                workbook,
                sheet,
                active,
                sheets_ref,
                &viewport,
                &hints,
            )
        };
        self.mark_overlay(commands, overlay);
    }

    /// A frame that differs from the last one the host took only in its overlay (a selection or active-cell move)
    /// carries just that overlay: the grid is byte-identical, so the loader keeps the cells it already built.
    /// Anything else, including a first frame, is a whole frame with the overlay marked for the next one.
    fn mark_overlay(&mut self, commands: &mut nitro_xml_render::CommandBuffer, at: usize) {
        let same = commands.as_slice()[..at] == self.painted_base[..];
        self.next_base = if same {
            None
        } else {
            Some(commands.as_slice()[..at].to_vec())
        };
        commands.mark_overlay(at, same);
    }

    /// The host took the last frame: its page now holds that frame's grid.
    pub fn frame_taken(&mut self) {
        if let Some(base) = self.next_base.take() {
            self.painted_base = base;
        }
    }

    fn editor_paint_hints(&self) -> EditorPaintHints {
        let slicers = self.slicers.clone();
        let Some(edit) = &self.edit else {
            return EditorPaintHints {
                slicers,
                ..EditorPaintHints::default()
            };
        };
        let stale = edit.stale_cells(self.active as u32);
        let edit_overlay = if edit.cell().is_editing() && edit.cell().sheet() == self.active as u32
        {
            Some(EditOverlay {
                row: edit.cell().row(),
                col: edit.cell().col(),
                text: edit.cell().text().to_owned(),
                caret: edit.cell().focus(),
                anchor: edit.cell().anchor(),
                suggestions: edit
                    .cell()
                    .suggestions()
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                suggestion: edit.cell().suggestion_index(),
                tokens: edit.cell().ref_tokens(),
                tooltip: edit.cell().arg_tooltip().map(|t| {
                    (
                        t.name,
                        t.params.into_iter().map(str::to_owned).collect(),
                        t.current,
                    )
                }),
            })
        } else {
            None
        };
        let single = self
            .active_sheet()
            .and_then(|s| s.view.selection.as_ref())
            .is_some_and(|sel| sel.ranges.len() == 1);
        let selected_chart = self
            .selected_chart
            .and_then(|id| edit.host().chart_part(id));
        // A chart's own tab stands alone, as in Excel.
        let table_state = self
            .active_sheet()
            .filter(|_| selected_chart.is_none())
            .and_then(|s| {
                let at = s.view.selection.as_ref()?.active;
                nitro_xml_xlsx::edit::table_design::options_at(s, at.row, at.col)
            })
            .map(|v| v.to_string())
            .unwrap_or_default();
        EditorPaintHints {
            stale,
            chart_state: Some(selected_chart.is_some() && self.selected_slicer().is_none()),
            slicers,
            slicer_state: Some(self.slicer_state()),
            pivot_log: Some(self.pivot_log()),
            table_state: Some(table_state),
            spark_state: Some(
                self.active_sheet()
                    .filter(|s| !s.sparkline_groups.is_empty())
                    .and_then(|s| {
                        let at = self.selection_target();
                        nitro_xml_xlsx::edit::sparkline_ops::state_at(s, at.row, at.col)
                    })
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
            ),
            pivot_state: Some(
                self.edited_sheet()
                    .filter(|_| self.selected_slicer().is_none())
                    .map_or_else(String::new, |_| {
                        let at = self.selection_target();
                        nitro_xml_xlsx::edit::pivots::state_at(
                            edit.host(),
                            at.sheet,
                            at.row,
                            at.col,
                        )
                    }),
            ),
            protect_state: Some(
                self.edited_sheet()
                    .map_or("", nitro_xml_xlsx::edit::protection::state),
            ),
            selected_chart,
            edit: edit_overlay,
            trace: self.trace.arrows(edit.host(), self.active as u32),
            fill_handle: single,
            fill_preview: self
                .fill
                .as_ref()
                .filter(|f| f.to.is_some())
                .map(FillDrag::area),
        }
    }

    /// Apply a frame of input. Returns the new selection ref when the painted selection changed.
    pub fn process_events(&mut self, events: &[Event], strings: &StringTable) -> Option<String> {
        let mut changed = None;
        for ev in events {
            if let Some(r) = self.apply_event(ev, strings) {
                changed = Some(r);
            }
        }
        changed
    }

    fn apply_event(&mut self, ev: &Event, strings: &StringTable) -> Option<String> {
        match ev {
            Event::Resize { width, height, .. } => {
                self.viewport_w = (*width).max(1.0) as i32;
                self.viewport_h = (*height).max(1.0) as i32;
                if self.pending_view_scroll {
                    self.apply_saved_top_left();
                    self.pending_view_scroll = false;
                }
                None
            }
            Event::Wheel { dx, dy, .. } => {
                self.scroll_x = (self.scroll_x + *dx as i32).max(0);
                self.scroll_y = (self.scroll_y + *dy as i32).max(0);
                None
            }
            Event::Pointer {
                type_,
                button,
                x,
                y,
                mods,
                ..
            } => self.on_pointer(*type_, *button, *x, *y, *mods),
            Event::Keyboard {
                type_,
                key_id,
                mods,
                ..
            } if *type_ == 0 => {
                let key = strings.resolve(*key_id).unwrap_or("");
                self.on_key(key, *mods)
            }
            _ => None,
        }
    }

    pub(crate) fn on_pointer(
        &mut self,
        type_: u8,
        button: u8,
        x: f32,
        y: f32,
        mods: u8,
    ) -> Option<String> {
        // A press moves the selection (or starts a new fill): the last fill's options are gone.
        if type_ == 0 {
            self.last_fill = None;
        }
        let px = x.round() as i32;
        let py = y.round() as i32;
        match type_ {
            // Right button on a chart selects it (Excel's rule) without starting a drag, so its menu acts on it.
            0 if button == 2 => {
                let chart = self.chart_hit(px, py)?;
                self.selected_chart = Some(chart.id);
                self.selection_text()
            }
            0 if button == 0 => {
                let editing = self
                    .edit
                    .as_ref()
                    .is_some_and(|edit| edit.cell().is_editing());
                if editing {
                    // Point mode: a click on a cell while typing a formula inserts its reference.
                    if let Some(at) = self.cell_at(px, py) {
                        let extend = mods & MOD_SHIFT != 0;
                        let pointed = self
                            .edit
                            .as_mut()
                            .is_some_and(|e| e.cell_mut().point_ref(at.row, at.col, extend));
                        if pointed {
                            self.drag = None;
                            self.point_drag = true;
                            self.edit_text_moved = true;
                            return None;
                        }
                    }
                    let _ = self.commit_live_edit();
                    if self.pending_validation.is_some() {
                        // The rules refused the edit: the click must not move off the cell.
                        self.drag = None;
                        return None;
                    }
                }
                if let Some(chart) = self.chart_hit(px, py) {
                    self.selected_chart = Some(chart.id);
                    self.chart_drag = Some(chart);
                    self.drag = None;
                    return self.selection_text();
                }
                self.selected_chart = None;
                if let Some(src) = self.fill_handle_at(px, py) {
                    self.fill = Some(FillDrag { src, to: None });
                    self.drag = None;
                    return None;
                }
                let hit = {
                    let zoom = self.zoom_pct;
                    let scroll_x = self.scroll_x;
                    let scroll_y = self.scroll_y;
                    let width = self.viewport_w;
                    let height = self.viewport_h;
                    let sheet = self.active_sheet()?;
                    let metrics = grid_metrics(sheet, zoom, self.headings);
                    let input = grid_hit_input(&metrics, sheet, scroll_x, scroll_y, width, height);
                    hit(&input, px, py)
                };
                if hit.area != HitArea::Cell || hit.row < 0 || hit.col < 0 {
                    self.drag = None;
                    return None;
                }
                let at = CellAddress {
                    row: hit.row as u32,
                    col: hit.col as u32,
                };
                self.drag = Some((at.row, at.col));
                self.commit_selection(at, mods & MOD_SHIFT != 0)
            }
            1 if self.chart_drag.is_some() => self.chart_move(px, py, mods),
            2 if self.chart_drag.is_some() => self.chart_finish(),
            3 if self.chart_drag.is_some() => self.chart_cancel(),
            1 if self.point_drag => {
                if let Some(at) = self.clamped_cell_at(px, py) {
                    if let Some(edit) = self.edit.as_mut() {
                        edit.cell_mut().point_ref(at.row, at.col, true);
                        self.edit_text_moved = true;
                    }
                }
                None
            }
            2 | 3 if self.point_drag => {
                self.point_drag = false;
                None
            }
            1 if self.fill.is_some() => self.fill_move(px, py),
            2 if self.fill.is_some() => self.fill_finish(),
            3 if self.fill.is_some() => {
                self.fill = None;
                self.selection_text()
            }
            1 => {
                let (last_row, last_col) = self.drag?;
                let (row, col) = {
                    let zoom = self.zoom_pct;
                    let scroll_x = self.scroll_x;
                    let scroll_y = self.scroll_y;
                    let width = self.viewport_w;
                    let height = self.viewport_h;
                    let sheet = self.active_sheet()?;
                    let metrics = grid_metrics(sheet, zoom, self.headings);
                    let input = grid_hit_input(&metrics, sheet, scroll_x, scroll_y, width, height);
                    clamped_hit(&input, px, py)
                };
                if row == last_row && col == last_col {
                    return None;
                }
                self.drag = Some((row, col));
                self.commit_selection(CellAddress { row, col }, true)
            }
            2 | 3 => {
                self.drag = None;
                None
            }
            _ => None,
        }
    }

    /// The visible scrolling area of the active sheet as `(x, y, w, h)` in plane pixels at 100% zoom: right and below
    /// the frozen panes and the headers, from the scroll offset. `None` before the grid has a size.
    pub(crate) fn visible_plane_box(&self) -> Option<(i64, i64, i64, i64)> {
        let sheet = self.active_sheet()?;
        let metrics = grid_metrics(sheet, self.zoom_pct, self.headings);
        let input = grid_hit_input(
            &metrics,
            sheet,
            self.scroll_x,
            self.scroll_y,
            self.viewport_w,
            self.viewport_h,
        );
        let frozen_w = if input.frozen_cols > 0 {
            metrics.col_left(input.frozen_cols)
        } else {
            0
        };
        let frozen_h = if input.frozen_rows > 0 {
            metrics.row_top(input.frozen_rows)
        } else {
            0
        };
        let w = i64::from(input.width - input.header_w - frozen_w);
        let h = i64::from(input.height - input.header_h - frozen_h);
        if w <= 0 || h <= 0 {
            return None;
        }
        let zoom = self.zoom_pct.unwrap_or(100.0).max(1.0);
        let at100 = |px: i32| (f64::from(px) * 100.0 / zoom).round() as i64;
        Some((
            at100(frozen_w + self.scroll_x.max(0)),
            at100(frozen_h + self.scroll_y.max(0)),
            at100(w as i32),
            at100(h as i32),
        ))
    }

    /// The chart under `(px, py)` of the active sheet, topmost first; the handles of the selected chart come
    /// first (they reach out past its box). With frozen panes the point is read in the plane of the pane it is in,
    /// the one that paints it, so a chart across the freeze line is hit on both sides of it.
    fn chart_hit(&self, px: i32, py: i32) -> Option<ChartDrag> {
        let host = self.edit.as_ref()?.host();
        let sheet = self.active_sheet()?;
        // Bottom to top, as they are drawn: the ones made here and the ones the file came with.
        let charts: Vec<(u32, &nitro_xml_xlsx::model::DrawingAnchor)> = sheet
            .drawings
            .iter()
            .filter_map(|d| match d {
                nitro_xml_xlsx::model::DrawingObject::Chart {
                    part_name, anchor, ..
                } => Some((host.chart_id_of(part_name)?, anchor)),
                nitro_xml_xlsx::model::DrawingObject::Slicer(s)
                    if self.slicers.buttons.contains_key(&s.name) =>
                {
                    Some((host.slicer_id(&s.name)?, &s.anchor))
                }
                _ => None,
            })
            .collect();
        if charts.is_empty() {
            return None;
        }
        let metrics = grid_metrics(sheet, self.zoom_pct, self.headings);
        let input = grid_hit_input(
            &metrics,
            sheet,
            self.scroll_x,
            self.scroll_y,
            self.viewport_w,
            self.viewport_h,
        );
        if px < input.header_w || py < input.header_h {
            return None;
        }
        // The point in sheet-plane pixels: the frozen panes sit unscrolled, the scrolling pane at its scroll.
        let frozen_w = if input.frozen_cols > 0 {
            metrics.col_left(input.frozen_cols)
        } else {
            0
        };
        let frozen_h = if input.frozen_rows > 0 {
            metrics.row_top(input.frozen_rows)
        } else {
            0
        };
        let (vx, vy) = (px - input.header_w, py - input.header_h);
        let qx = i64::from(if vx < frozen_w {
            vx
        } else {
            vx + self.scroll_x.max(0)
        });
        let qy = i64::from(if vy < frozen_h {
            vy
        } else {
            vy + self.scroll_y.max(0)
        });
        let drag = |(id, anchor): (u32, &nitro_xml_xlsx::model::DrawingAnchor), handle| {
            Some(ChartDrag {
                id,
                handle,
                start: (px, py),
                orig: host.any_chart_box(id)?,
                was: anchor.clone(),
                now: None,
            })
        };
        let boxed = |anchor: &nitro_xml_xlsx::model::DrawingAnchor| {
            let b = nitro_xml_xlsx::view::anchors::anchor_to_pixel_box(anchor, &metrics);
            (b.x.into(), b.y.into(), b.w.into(), b.h.into())
        };
        let selected = charts
            .iter()
            .find(|(id, _)| Some(*id) == self.selected_chart);
        if let Some(chart) = selected {
            let b: (i64, i64, i64, i64) = boxed(chart.1);
            for handle in nitro_xml_xlsx::edit::chart::ChartHandle::ALL {
                let (cx, cy) = handle.center(b);
                if (qx - cx).abs() <= CHART_HANDLE_HIT_PX && (qy - cy).abs() <= CHART_HANDLE_HIT_PX
                {
                    return drag(*chart, Some(handle));
                }
            }
        }
        for chart in charts.iter().rev() {
            let (x, y, w, h): (i64, i64, i64, i64) = boxed(chart.1);
            if qx >= x && qx < x + w && qy >= y && qy < y + h {
                return drag(*chart, None);
            }
        }
        None
    }

    /// Live preview: the drawing follows the pointer; the model changes only on release. Shift on a corner handle
    /// keeps the chart's proportions.
    fn chart_move(&mut self, px: i32, py: i32, mods: u8) -> Option<String> {
        let zoom = self.zoom_pct.unwrap_or(100.0).max(1.0);
        let (id, handle, start, orig) = {
            let d = self.chart_drag.as_ref()?;
            (d.id, d.handle, d.start, d.orig)
        };
        let (x, y, w, h) = orig;
        let dx = (f64::from(px - start.0) * 100.0 / zoom).round() as i64;
        let dy = (f64::from(py - start.1) * 100.0 / zoom).round() as i64;
        if dx == 0 && dy == 0 && self.chart_drag.as_ref()?.now.is_none() {
            return None;
        }
        let next = match handle {
            Some(handle) => nitro_xml_xlsx::edit::chart::resized_box(
                orig,
                handle,
                (dx, dy),
                mods & MOD_SHIFT != 0,
            ),
            None => ((x + dx).max(0), (y + dy).max(0), w, h),
        };
        let part = self.edit.as_ref()?.host().chart_part(id)?;
        let active = self.active;
        let sheet = self.sheet_mut(active)?;
        let anchor =
            nitro_xml_xlsx::edit::chart::anchor_for_box(sheet, next.0, next.1, next.2, next.3);
        for d in &mut sheet.drawings {
            match d {
                nitro_xml_xlsx::model::DrawingObject::Chart {
                    part_name,
                    anchor: a,
                    ..
                } if *part_name == part => *a = anchor.clone(),
                nitro_xml_xlsx::model::DrawingObject::Slicer(s)
                    if nitro_xml_xlsx::render::slicer_key(&s.name) == part =>
                {
                    s.anchor = anchor.clone();
                }
                _ => {}
            }
        }
        self.chart_drag.as_mut()?.now = Some(next);
        self.selection_text()
    }

    /// Release: one `setChartBox` command (one undo step). A click without movement changes nothing.
    fn chart_finish(&mut self) -> Option<String> {
        let d = self.chart_drag.take()?;
        let (x, y, w, h) = d.now?;
        // The drag showed the chart of a file elsewhere in the model itself: the undo step starts from where it was.
        self.put_chart_back(&d);
        let args = serde_json::json!({
            "command": "setChartBox", "id": d.id, "x": x, "y": y, "w": w, "h": h,
        });
        if self.apply_raw_edit(&args.to_string()).is_err() {
            // The model refused: put the drawing back where the model has it.
            self.restore_chart_preview();
        }
        self.selection_text()
    }

    pub(crate) fn chart_cancel(&mut self) -> Option<String> {
        if let Some(d) = self.chart_drag.take() {
            self.put_chart_back(&d);
        }
        self.restore_chart_preview();
        self.selection_text()
    }

    fn put_chart_back(&mut self, d: &ChartDrag) {
        if let Some(edit) = self.edit.as_mut() {
            nitro_xml_xlsx::edit::file_charts::restore_anchor(edit.host_mut(), d.id, &d.was);
            edit.host_mut().refresh_slicers();
        }
    }

    fn restore_chart_preview(&mut self) {
        if let Some(edit) = self.edit.as_mut() {
            edit.host_mut().refresh_charts();
        }
        self.sync_drawings_from_edit();
    }

    /// The grid cell under `(px, py)`, or `None` over headers and blank chrome.
    fn cell_at(&self, px: i32, py: i32) -> Option<CellAddress> {
        let sheet = self.active_sheet()?;
        let metrics = grid_metrics(sheet, self.zoom_pct, self.headings);
        let input = grid_hit_input(
            &metrics,
            sheet,
            self.scroll_x,
            self.scroll_y,
            self.viewport_w,
            self.viewport_h,
        );
        let h = hit(&input, px, py);
        (h.area == HitArea::Cell && h.row >= 0 && h.col >= 0).then_some(CellAddress {
            row: h.row as u32,
            col: h.col as u32,
        })
    }

    /// Like [`Self::cell_at`] but clamps to the nearest cell while a drag leaves the grid.
    fn clamped_cell_at(&self, px: i32, py: i32) -> Option<CellAddress> {
        let sheet = self.active_sheet()?;
        let metrics = grid_metrics(sheet, self.zoom_pct, self.headings);
        let input = grid_hit_input(
            &metrics,
            sheet,
            self.scroll_x,
            self.scroll_y,
            self.viewport_w,
            self.viewport_h,
        );
        let (row, col) = clamped_hit(&input, px, py);
        Some(CellAddress { row, col })
    }

    /// The selection block when `(px, py)` lands on its fill handle (editable sheet, one range).
    fn fill_handle_at(&self, px: i32, py: i32) -> Option<CellRange> {
        self.edit.as_ref()?;
        let sheet = self.active_sheet()?;
        let sel = sheet.view.selection.as_ref()?;
        let [range] = sel.ranges.as_slice() else {
            return None;
        };
        let metrics = grid_metrics(sheet, self.zoom_pct, self.headings);
        let input = grid_hit_input(
            &metrics,
            sheet,
            self.scroll_x,
            self.scroll_y,
            self.viewport_w,
            self.viewport_h,
        );
        let x = metrics.col_left(range.end.col + 1);
        let y = metrics.row_top(range.end.row + 1);
        let vx = input.header_w + x
            - if range.end.col < input.frozen_cols {
                0
            } else {
                self.scroll_x.max(0)
            };
        let vy = input.header_h + y
            - if range.end.row < input.frozen_rows {
                0
            } else {
                self.scroll_y.max(0)
            };
        let r = nitro_xml_xlsx::render::FILL_HANDLE_PX / 2 + 2;
        ((px - vx).abs() <= r && (py - vy).abs() <= r).then(|| range.clone())
    }

    fn selection_text(&self) -> Option<String> {
        self.active_sheet()?
            .view
            .selection
            .as_ref()
            .map(selection_ref)
    }

    /// Dragging the handle: extend along the axis the pointer left the block on furthest.
    fn fill_move(&mut self, px: i32, py: i32) -> Option<String> {
        let src = self.fill.as_ref()?.src.clone();
        let (row, col) = {
            let sheet = self.active_sheet()?;
            let metrics = grid_metrics(sheet, self.zoom_pct, self.headings);
            let input = grid_hit_input(
                &metrics,
                sheet,
                self.scroll_x,
                self.scroll_y,
                self.viewport_w,
                self.viewport_h,
            );
            clamped_hit(&input, px, py)
        };
        let dr = if row > src.end.row {
            (row - src.end.row, "down")
        } else {
            (src.start.row.saturating_sub(row), "up")
        };
        let dc = if col > src.end.col {
            (col - src.end.col, "right")
        } else {
            (src.start.col.saturating_sub(col), "left")
        };
        let to = match (dr.0, dc.0) {
            (0, 0) => None,
            (r, c) if r >= c => Some((dr.1, r)),
            (_, c) => Some((dc.1, c)),
        };
        let fill = self.fill.as_mut()?;
        if fill.to == to {
            return None;
        }
        fill.to = to;
        // Repaint for the preview outline.
        self.selection_text()
    }

    /// Release: one `fillRange` command (one undo step), then select the filled block.
    fn fill_finish(&mut self) -> Option<String> {
        let fill = self.fill.take()?;
        let (dir, count) = fill.to?;
        self.run_fill(&fill.src, dir, count, "series").ok()
    }

    /// One `fillRange` (one undo step), then select the filled block and remember the fill for the Auto Fill
    /// Options button. Returns the new selection's text.
    pub(crate) fn run_fill(
        &mut self,
        src: &CellRange,
        dir: &'static str,
        count: u32,
        mode: &'static str,
    ) -> Result<String, String> {
        let sheet = self.active as u32;
        let args = serde_json::json!({
            "command": "fillRange", "sheet": sheet,
            "range": nitro_xml_xlsx::address::format_range(src),
            "direction": dir, "count": count, "mode": mode,
        });
        self.apply_raw_edit(&args.to_string())?;
        let area = FillDrag {
            src: src.clone(),
            to: Some((dir, count)),
        }
        .area();
        let active_sheet = self
            .sheet_mut(self.active)
            .ok_or_else(|| "no active sheet".to_string())?;
        let active = active_sheet
            .view
            .selection
            .as_ref()
            .map_or(area.start, |s| s.active);
        let next = SheetSelection {
            active,
            anchor: area.start,
            ranges: vec![area],
        };
        let text = selection_ref(&next);
        active_sheet.view.selection = Some(next);
        let shape = self
            .edit
            .as_ref()
            .ok_or_else(|| "no edit session".to_string())?
            .history_shape();
        self.last_fill = Some(LastFill {
            src: src.clone(),
            dir,
            count,
            mode,
            shape,
        });
        Ok(text)
    }

    /// Double-click on the fill handle: fill down to the end of the data next to the selection.
    pub(crate) fn fill_double_click(&mut self) -> Result<String, String> {
        let sel = self
            .active_sheet()
            .and_then(|s| s.view.selection.as_ref())
            .ok_or_else(|| "nothing is selected".to_string())?;
        let [range] = sel.ranges.as_slice() else {
            return Err("Fill needs a single selection".into());
        };
        let range = range.clone();
        let extent = {
            let edit = self
                .edit
                .as_ref()
                .ok_or_else(|| "no edit session".to_string())?;
            nitro_xml_xlsx::edit::double_click_extent(edit.host(), self.active as u32, &range)
                .map_err(|e| e.to_string())?
        };
        self.run_fill(&extent.range, "down", extent.count, "series")
    }

    /// Auto Fill Options: undo the fill just made and make it again in `mode`, so the drag and the re-do are
    /// one undo step in all. Refused when anything was edited, selected or typed since the fill.
    pub(crate) fn fill_option(&mut self, mode: &str) -> Result<String, String> {
        let mode: &'static str = match mode {
            "series" => "series",
            "copy" => "copy",
            "formats" => "formats",
            "noformats" => "noformats",
            other => return Err(format!("unknown fill option \"{other}\"")),
        };
        let last = self
            .last_fill
            .clone()
            .ok_or_else(|| "there is no fill to change".to_string())?;
        let shape = self
            .edit
            .as_ref()
            .ok_or_else(|| "no edit session".to_string())?
            .history_shape();
        if shape != last.shape {
            self.last_fill = None;
            return Err("the sheet changed after the fill".into());
        }
        self.dispatch_chrome("edit.undo")?;
        self.run_fill(&last.src, last.dir, last.count, mode)
    }

    /// Home > Fill > Series...: `fillSeries` over the one selected block, with the dialog's answers in `spec`
    /// (`axis`, `type`, `dateUnit` for dates, `step`, `stop`). The filled block becomes the selection.
    pub(crate) fn fill_series(&mut self, spec: &str) -> Result<String, String> {
        let mut args: serde_json::Value = serde_json::from_str(spec)
            .map_err(|e| format!("fill_bad_argument: not valid JSON: {e}"))?;
        let obj = args
            .as_object_mut()
            .ok_or_else(|| "fill_bad_argument: expected a JSON object".to_string())?;
        let sel = self
            .active_sheet()
            .and_then(|s| s.view.selection.as_ref())
            .ok_or_else(|| "nothing is selected".to_string())?;
        let [range] = sel.ranges.as_slice() else {
            return Err("fill_bad_argument: Series needs a single selection".into());
        };
        let active = sel.active;
        obj.insert(
            "range".into(),
            nitro_xml_xlsx::address::format_range(range).into(),
        );
        obj.insert("sheet".into(), (self.active as u64).into());
        obj.insert("command".into(), "fillSeries".into());
        let area = {
            let edit = self
                .edit
                .as_ref()
                .ok_or_else(|| "no edit session".to_string())?;
            nitro_xml_xlsx::edit::series_area(edit.host(), &args).map_err(|e| e.to_string())?
        };
        self.apply_raw_edit(&args.to_string())?;
        let sheet = self
            .sheet_mut(self.active)
            .ok_or_else(|| "no active sheet".to_string())?;
        let next = SheetSelection {
            active,
            anchor: area.start,
            ranges: vec![area],
        };
        let text = selection_ref(&next);
        sheet.view.selection = Some(next);
        Ok(text)
    }

    /// The fill the options button belongs to, as JSON, while it can still be changed.
    pub(crate) fn last_fill_json(&self) -> serde_json::Value {
        let Some(last) = self.last_fill.as_ref() else {
            return serde_json::Value::Null;
        };
        let fresh = self
            .edit
            .as_ref()
            .is_some_and(|e| e.history_shape() == last.shape);
        if !fresh {
            return serde_json::Value::Null;
        }
        let area = last.area();
        serde_json::json!({
            "area": nitro_xml_xlsx::address::format_range(&area),
            "direction": last.dir,
            "mode": last.mode,
        })
    }

    pub(crate) fn on_key(&mut self, key: &str, mods: u8) -> Option<String> {
        self.last_fill = None;
        if let Some(edit) = self.edit.as_mut().filter(|edit| edit.cell().is_editing()) {
            // Arrows typed in the grid reach the host as key events, not through `editor_key`. They
            // move the function list's highlight; with no list showing, at an operand position (Enter
            // mode) they point at a cell, otherwise Left and Right move the caret (Edit mode).
            let listed = match key {
                "ArrowDown" => edit.cell_mut().move_suggestion(1),
                "ArrowUp" => edit.cell_mut().move_suggestion(-1),
                _ => false,
            };
            let plain = mods & (MOD_CTRL | MOD_META | MOD_ALT) == 0;
            let shift = mods & MOD_SHIFT != 0;
            if let (false, true, Some((d_row, d_col))) = (listed, plain, arrow_delta(key)) {
                if edit.cell_mut().point_arrow(d_row, d_col, shift) {
                    self.edit_text_moved = true;
                    if let Some((row, col)) = edit.cell().pointed_cell() {
                        self.scroll_to_cell(row, col);
                    }
                } else if d_row == 0 {
                    apply_surface_key(edit, key, shift, false, false, false, false);
                    self.edit_text_moved = true;
                }
            }
            return None;
        }
        if mods & MOD_ALT != 0 {
            return None;
        }
        // Moving the cell cursor leaves the chart: Delete is the cell's again.
        if Arrow::from_key(key).is_some() || key == "Home" || key == "End" {
            self.selected_chart = None;
        }
        let ctrl = mods & (MOD_CTRL | MOD_META) != 0;
        let shift = mods & MOD_SHIFT != 0;
        if ctrl && !shift && (key == "a" || key == "A") {
            return self.select_region_or_all();
        }
        if ctrl && (key == "Home" || key == "End") {
            return self.jump_to_corner(key == "End", shift);
        }
        let arrow = Arrow::from_key(key)?;
        let _ = self.ensure_merges_ready();
        let active = self.active;
        let zoom = self.zoom_pct;
        let (current, to) = {
            let sheet = self.sheet_ref(active)?;
            let metrics = grid_metrics(sheet, zoom, self.headings);
            let current = sheet
                .view
                .selection
                .clone()
                .unwrap_or_else(|| select_cell(sheet, CellAddress { row: 0, col: 0 }));
            let from = if shift {
                moving_end(&current)
            } else {
                arrow_origin(sheet, &current, arrow)
            };
            let to = if ctrl {
                let to = ctrl_arrow_target(&self.workbook, sheet, from, arrow);
                // Rows and columns scrolled out of view behind a frozen band are not reachable.
                let (band_row, band_col) = sheet
                    .view
                    .freeze
                    .as_ref()
                    .map_or((0, 0), |f| (f.origin_row, f.origin_col));
                CellAddress {
                    row: to.row.max(band_row),
                    col: to.col.max(band_col),
                }
            } else {
                navigate_arrow(&metrics, from, arrow)
            };
            (current, to)
        };
        let sheet = self.sheet_mut(active)?;
        let next = if shift {
            extend_selection(&current, sheet, to)
        } else {
            select_cell(sheet, to)
        };
        let text = selection_ref(&next);
        sheet.view.selection = Some(next);
        if ctrl {
            self.scroll_to_cell(to.row, to.col);
        }
        Some(text)
    }

    /// Ctrl+Home (A1) / Ctrl+End (last used cell); Shift extends from the anchor.
    fn jump_to_corner(&mut self, end: bool, shift: bool) -> Option<String> {
        // Incomplete sheet data cannot provide a reliable corner or merged selection.
        // Leave selection and scroll unchanged when loading fails.
        if self.ensure_merges_ready().is_err() {
            return None;
        }
        let active = self.active;
        let sheet = self.sheet_mut(active)?;
        // Home is the first cell of the scrolling pane: below and right of the frozen band, as in Excel.
        let to = if end {
            last_used_cell(sheet)
        } else {
            let (row, col) = sheet
                .view
                .freeze
                .as_ref()
                .map_or((0, 0), |f| (f.rows, f.cols));
            CellAddress { row, col }
        };
        let next = if shift {
            let current = sheet
                .view
                .selection
                .clone()
                .unwrap_or_else(|| select_cell(sheet, CellAddress { row: 0, col: 0 }));
            extend_selection(&current, sheet, to)
        } else {
            select_cell(sheet, to)
        };
        let text = selection_ref(&next);
        sheet.view.selection = Some(next);
        if !end {
            self.scroll_x = 0;
            self.scroll_y = 0;
        }
        self.scroll_to_cell(to.row, to.col);
        Some(text)
    }

    fn select_region_or_all(&mut self) -> Option<String> {
        let _ = self.ensure_merges_ready();
        let active = self.active;
        let lazy = self.lazy.is_some();
        let (current, region) = {
            let sheet = self.sheet_ref(active)?;
            let current = sheet
                .view
                .selection
                .clone()
                .unwrap_or_else(|| select_cell(sheet, CellAddress { row: 0, col: 0 }));
            let mut region = current_region_or_all(&self.workbook, sheet, &current);
            // Viewport cells alone under-grow current_region; prefer the streamed used extent.
            if lazy {
                if let Some(dim) = sheet.dimension.clone() {
                    let single = dim.start.row == dim.end.row && dim.start.col == dim.end.col;
                    let same = current.ranges.last().is_some_and(|last| {
                        last.start.row == dim.start.row
                            && last.start.col == dim.start.col
                            && last.end.row == dim.end.row
                            && last.end.col == dim.end.col
                    });
                    if same {
                        region = None;
                    } else if !single {
                        region = Some(dim);
                    }
                }
            }
            (current, region)
        };
        let sheet = self.sheet_mut(active)?;
        let next = match region {
            Some(range) => SheetSelection {
                active: current.active,
                anchor: current.active,
                ranges: vec![range],
            },
            None => SheetSelection {
                active: current.active,
                anchor: CellAddress { row: 0, col: 0 },
                ranges: vec![all_range()],
            },
        };
        let text = selection_ref(&next);
        sheet.view.selection = Some(next);
        Some(text)
    }

    /// `extend` grows from the anchor (shift-click / drag); otherwise `select_cell`.
    fn commit_selection(&mut self, at: CellAddress, extend: bool) -> Option<String> {
        let _ = self.ensure_merges_ready();
        let active = self.active;
        let sheet = self.sheet_mut(active)?;
        let next = if extend {
            let current = sheet
                .view
                .selection
                .clone()
                .unwrap_or_else(|| select_cell(sheet, at));
            extend_selection(&current, sheet, at)
        } else {
            select_cell(sheet, at)
        };
        let text = selection_ref(&next);
        sheet.view.selection = Some(next);
        Some(text)
    }

    /// Whether the active sheet currently shows `(gridlines, headings)`; the host `gridlines`
    /// option wins over the sheet's own flag, as it does at paint time.
    pub fn active_view_flags(&self) -> (bool, bool) {
        let view = self.active_sheet().map(|s| &s.view);
        (
            self.gridlines
                .unwrap_or_else(|| view.is_none_or(|v| v.show_grid_lines)),
            self.headings
                .unwrap_or_else(|| view.is_none_or(|v| v.show_headers)),
        )
    }

    /// `(Show Formulas on, custom gridline colorId)` of the active sheet.
    pub fn active_view_extra(&self) -> (bool, Option<u32>) {
        self.active_sheet().map_or((false, None), |s| {
            (s.view.show_formulas == Some(true), s.view.grid_color_id)
        })
    }

    /// Frozen `(rows, cols)` of the active sheet; `(0, 0)` when nothing is frozen.
    pub fn frozen_counts(&self) -> (u32, u32) {
        self.active_sheet()
            .and_then(|s| s.view.freeze.as_ref())
            .map_or((0, 0), |f| (f.rows, f.cols))
    }

    /// `(rows, cols, origin_row, origin_col)` of the active sheet's frozen pane, all 0 when none.
    pub fn frozen_state(&self) -> (u32, u32, u32, u32) {
        self.active_sheet()
            .and_then(|s| s.view.freeze.as_ref())
            .map_or((0, 0, 0, 0), |f| {
                (f.rows, f.cols, f.origin_row, f.origin_col)
            })
    }

    /// First visible `(row, col)` of the active sheet at the live scroll offsets. A frozen axis
    /// starts at the top of its band; an unfrozen one at the row / column under the scroll offset.
    pub fn visible_top_left(&self) -> (u32, u32) {
        let Some(sheet) = self.active_sheet() else {
            return (0, 0);
        };
        let metrics = grid_metrics(sheet, self.zoom_pct, self.headings);
        let (rows, cols, origin_row, origin_col) = self.frozen_state();
        let row = if rows > 0 {
            origin_row
        } else {
            metrics.row_at(self.scroll_y.max(0))
        };
        let col = if cols > 0 {
            origin_col
        } else {
            metrics.col_at(self.scroll_x.max(0))
        };
        (row, col)
    }

    /// The active sheet's print setup for the Page Layout tab (JSON); empty while no edit session holds the workbook.
    pub fn active_page_layout(&self) -> String {
        let Some(edit) = self.edit.as_ref() else {
            return String::new();
        };
        let host = edit.host();
        host.sheets
            .get(self.active)
            .map_or_else(String::new, |sheet| {
                nitro_xml_xlsx::page_layout::chrome_state(
                    sheet,
                    &host.workbook.defined_names,
                    self.active as u32,
                )
            })
    }

    /// The active sheet has frozen rows or columns.
    pub fn active_view_frozen(&self) -> bool {
        self.active_sheet()
            .and_then(|s| s.view.freeze.as_ref())
            .is_some_and(|f| f.rows > 0 || f.cols > 0)
    }

    /// The sheet on screen as the edit session has it: settings nothing paints (its protection) change only there.
    pub(crate) fn edited_sheet(&self) -> Option<&ActiveWorksheet> {
        match &self.edit {
            Some(edit) => edit.host().sheet(self.selection_target().sheet).ok(),
            None => self.active_sheet(),
        }
    }

    pub(crate) fn active_sheet(&self) -> Option<&ActiveWorksheet> {
        self.sheet_ref(self.active)
    }

    /// Tab colours keyed by sheet index (the shell's tab key).
    pub fn tab_colors_by_index(&self) -> HashMap<u32, String> {
        self.workbook
            .sheets
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((i as u32, self.tab_color_of(s.sheet_id)?)))
            .collect()
    }

    pub(crate) fn tab_colors_snapshot(&self) -> HashMap<u32, String> {
        self.tab_colors.clone()
    }

    /// Tab colour of a sheet: this session's edit wins over the colour read at open.
    fn tab_color_of(&self, sheet_id: u32) -> Option<String> {
        match self
            .edit
            .as_ref()
            .and_then(|e| e.host().tab_color_edits.get(&sheet_id))
        {
            Some(edited) => edited.as_ref().map(|c| format!("#{c}")),
            None => self.tab_colors.get(&sheet_id).cloned(),
        }
    }

    /// Hidden sheets `(workbook index, name)` for the tab bar's Unhide list.
    pub fn hidden_sheets(&self) -> Vec<(u32, String)> {
        self.workbook
            .sheets
            .iter()
            .enumerate()
            .filter(|(_, s)| s.state != nitro_xml_xlsx::model::SheetState::Visible)
            .map(|(i, s)| (i as u32, s.name.clone()))
            .collect()
    }

    pub fn sheets_json(&self) -> Value {
        let mut sheets = visible_sheets_json(&self.workbook);
        if let Some(list) = sheets.as_array_mut() {
            for sheet in list {
                let color = sheet
                    .get("sheetId")
                    .and_then(Value::as_u64)
                    .and_then(|id| self.tab_color_of(id as u32));
                if let Some(color) = color {
                    sheet["tabColor"] = Value::String(color);
                }
            }
        }
        sheets
    }

    /// The edit host's grid once editing started: it holds the edits, while a lazy reload of a
    /// window outside the painted one would bring back the file's original cells.
    fn edit_host_grid(&self) -> Option<&XlsxHost> {
        self.edit.as_ref().map(|e| e.host())
    }

    /// Parse (or sync, when lazy) the sheet cells `range` covers: copy must see every selected cell.
    fn ensure_range_cells(
        &mut self,
        bytes: &[u8],
        sheet_index: usize,
        range: &str,
    ) -> Result<(), String> {
        if self.lazy.is_some() {
            if let Some(r) = parse_range(range) {
                // Copy / TSV must see every cell in the selection, not only the paint window.
                let rect = ViewportRect {
                    r0: r.start.row,
                    c0: r.start.col,
                    r1: r.end.row,
                    c1: r.end.col,
                };
                return self.sync_lazy_sheet(sheet_index, rect);
            }
        }
        self.ensure_sheet_parsed(bytes, sheet_index)
    }

    /// Displayed text of the non-empty cells of column `col` for header AutoFit (#629). Reads the
    /// edit host grid, so unsaved edits count; AutoFit only runs on an editable document.
    pub fn column_texts(&self, sheet_index: usize, col: u32) -> Result<Vec<String>, String> {
        let host = self
            .edit_host_grid()
            .ok_or_else(|| "column AutoFit needs an editable document".to_string())?;
        let sheet = host
            .sheets
            .get(sheet_index)
            .ok_or_else(|| format!("sheet index {} out of range", sheet_index))?;
        Ok(column_display_texts(
            &self.workbook,
            sheet,
            sheet_index,
            AllSheetsRef::Dense(&host.sheets),
            col,
        ))
    }

    pub fn cell_text(
        &mut self,
        bytes: &[u8],
        sheet_index: usize,
        range: &str,
    ) -> Result<String, String> {
        if let Some(host) = self.edit_host_grid() {
            let sheet = host
                .sheets
                .get(sheet_index)
                .ok_or_else(|| format!("sheet index {} out of range", sheet_index))?;
            return visible_cell_text_tsv_dense(
                &self.workbook,
                sheet,
                sheet_index,
                &host.sheets,
                range,
            );
        }
        self.ensure_range_cells(bytes, sheet_index, range)?;
        let workbook = &self.workbook;
        let sheets = &self.sheets;
        let sheet = sheets[sheet_index].as_ref().expect("parsed");
        visible_cell_text_tsv(workbook, sheet, sheet_index, sheets, range)
    }

    /// The status bar's numbers for the selection `refs` of a sheet, `null` when it shows none.
    pub fn selection_stats(
        &mut self,
        bytes: &[u8],
        sheet_index: usize,
        refs: &str,
    ) -> Result<Value, String> {
        use nitro_xml_xlsx::selection_stats::selection_stats;
        let stats = if let Some(host) = self.edit_host_grid() {
            let sheet = host
                .sheets
                .get(sheet_index)
                .ok_or_else(|| format!("sheet index {sheet_index} out of range"))?;
            selection_stats(&host.workbook, sheet, refs)?
        } else {
            for range in refs.split(',') {
                self.ensure_range_cells(bytes, sheet_index, range)?;
            }
            let sheet = self
                .sheets
                .get(sheet_index)
                .and_then(Option::as_ref)
                .ok_or_else(|| format!("sheet index {sheet_index} out of range"))?;
            selection_stats(&self.workbook, sheet, refs)?
        };
        Ok(stats.unwrap_or(Value::Null))
    }

    /// AutoFilter dropdown menu payload (distinct sorted values + Blanks + check states).
    /// `col_id` is `None` for the active cell's column (Alt+Down on a header cell); the payload is
    /// then `{}` when the active cell is not on a filter header.
    pub fn autofilter_menu(
        &mut self,
        bytes: &[u8],
        sheet_index: usize,
        col_id: Option<u32>,
        any_row: bool,
    ) -> Result<Value, String> {
        // Without an edit session the file as opened is the model; with one, the host answers below.
        if self.edit.is_none() {
            self.materialise_full(bytes)?;
            self.ensure_sheet_parsed(bytes, sheet_index)?;
        }
        let active = self
            .sheet_ref(sheet_index)
            .and_then(|s| s.view.selection.as_ref())
            .map(|sel| sel.active);
        // Alt+Down on a table's header cell opens that table's menu, not a sheet filter's.
        let table_hit = if col_id.is_none() && !any_row {
            active.and_then(|at| {
                let sheet = match self.edit.as_ref() {
                    Some(e) => e.host().sheets.get(sheet_index),
                    None => self.sheets.get(sheet_index).and_then(|s| s.as_ref()),
                }?;
                nitro_xml_xlsx::edit::table_filter::header_button_at(sheet, at.row, at.col)
            })
        } else {
            None
        };
        if let Some((table_id, table_col)) = table_hit {
            return self.table_menu(bytes, sheet_index, table_id, table_col);
        }
        let host = self.edit.as_ref().map(|e| e.host());
        let sheet = match host {
            Some(h) => h.sheets.get(sheet_index),
            None => self.sheets.get(sheet_index).and_then(|s| s.as_ref()),
        }
        .ok_or_else(|| format!("sheet index {} out of range", sheet_index))?;
        let col_id = match col_id {
            Some(c) => c,
            None => {
                let Some(at) = active else {
                    return Ok(serde_json::json!({}));
                };
                let found = if any_row {
                    nitro_xml_xlsx::edit::filter::column_id_at(sheet, at.col)
                } else {
                    nitro_xml_xlsx::edit::filter::header_col_id(sheet, at.row, at.col)
                };
                match found {
                    Some(c) => c,
                    None => return Ok(serde_json::json!({})),
                }
            }
        };
        match host {
            Some(h) => nitro_xml_xlsx::edit::autofilter_menu_json(
                &h.workbook,
                sheet,
                sheet_index,
                Some(AllSheetsRef::Dense(&h.sheets)),
                col_id,
            ),
            None => nitro_xml_xlsx::edit::autofilter_menu_json(
                &self.workbook,
                sheet,
                sheet_index,
                Some(AllSheetsRef::Sparse(&self.sheets)),
                col_id,
            ),
        }
    }

    /// The filter menu payload of one column of table `table_id` (its header button): the sheet filter menu's, plus
    /// `table` and `tableName`.
    pub fn table_menu(
        &mut self,
        bytes: &[u8],
        sheet_index: usize,
        table_id: u32,
        col_id: u32,
    ) -> Result<Value, String> {
        // Without an edit session the file as opened is the model; with one, the host answers below.
        if self.edit.is_none() {
            self.materialise_full(bytes)?;
            self.ensure_sheet_parsed(bytes, sheet_index)?;
        }
        let out_of_range = || format!("sheet index {} out of range", sheet_index);
        match self.edit.as_ref().map(|e| e.host()) {
            Some(h) => nitro_xml_xlsx::edit::table_filter::table_menu_json(
                &h.workbook,
                h.sheets.get(sheet_index).ok_or_else(out_of_range)?,
                sheet_index,
                Some(AllSheetsRef::Dense(&h.sheets)),
                table_id,
                col_id,
            ),
            None => nitro_xml_xlsx::edit::table_filter::table_menu_json(
                &self.workbook,
                self.sheets
                    .get(sheet_index)
                    .and_then(|s| s.as_ref())
                    .ok_or_else(out_of_range)?,
                sheet_index,
                Some(AllSheetsRef::Sparse(&self.sheets)),
                table_id,
                col_id,
            ),
        }
    }

    /// Custom Sort dialog start state for the current selection.
    pub fn sort_dialog(&mut self) -> Result<Value, String> {
        let target = self.selection_target();
        let host = self
            .edit
            .as_ref()
            .map(|e| e.host())
            .ok_or_else(|| "sorting needs an editable document".to_string())?;
        let sheet = host
            .sheets
            .get(target.sheet as usize)
            .ok_or_else(|| "no sheet to sort".to_string())?;
        let mut json = nitro_xml_xlsx::edit::sort::sort_dialog_json(
            &host.workbook,
            sheet,
            target.row,
            target.col,
            Some(&target.range),
        )?;
        json["sheet"] = target.sheet.into();
        Ok(json)
    }

    /// Filter in a read-only viewer: sets one column's criteria on the viewer's own sheet and
    /// hides or shows the rows. Nothing is written to an edit session, so the document stays
    /// clean (Excel's read-only view lets you filter the same way). `spec` carries `colId` and
    /// `values`+`blank`, `custom`, or `clear`.
    pub fn view_filter(&mut self, bytes: &[u8], spec: &Value) -> Result<(), String> {
        use nitro_xml_xlsx::edit::filter::{commit_plan, plan_column_filter};
        // As-opened on purpose: a read-only viewer that was never editable has no edit session, so the file
        // as opened is its model. A viewer that was edited and then set read-only keeps its session (the host
        // owns the grid and paints from it), so refuse rather than filter a copy that is not what is shown.
        if self.edit.is_some() {
            return Err(
                "this document was edited in this session: filtering a read-only view is not available for it"
                    .into(),
            );
        }
        self.materialise_full(bytes)?;
        let idx = self.active;
        self.ensure_sheet_parsed(bytes, idx)?;
        let col_id =
            nitro_xml_xlsx::edit::filter::req_u32(spec, "colId").map_err(|e| e.to_string())?;
        let criteria =
            nitro_xml_xlsx::edit::filter::criteria_from_args(spec).map_err(|e| e.to_string())?;
        // A slicer of a table: the table can be on another sheet than the one shown.
        if spec.get("table").is_some_and(Value::is_u64) {
            let num =
                |k: &str| nitro_xml_xlsx::edit::filter::req_u32(spec, k).map_err(|e| e.to_string());
            let (home, table) = (num("sheet")? as usize, num("table")?);
            self.ensure_sheet_parsed(bytes, home)?;
            self.slicers_for = None;
            return nitro_xml_xlsx::edit::table_filter::filter_view(
                &self.workbook,
                &mut self.sheets,
                home,
                table,
                col_id,
                criteria,
            );
        }
        let plan = {
            let sheet = self
                .sheets
                .get(idx)
                .and_then(|s| s.as_ref())
                .ok_or_else(|| "no sheet to filter".to_string())?;
            plan_column_filter(
                &self.workbook,
                sheet,
                idx,
                Some(AllSheetsRef::Sparse(&self.sheets)),
                col_id,
                criteria,
            )?
        };
        let sheet = self
            .sheets
            .get_mut(idx)
            .and_then(|s| s.as_mut())
            .ok_or_else(|| "no sheet to filter".to_string())?;
        commit_plan(sheet, plan);
        Ok(())
    }

    /// Input texts (formulas keep their `=`) of `range` plus its top-left cell, for the internal
    /// clipboard: a paste translates relative references by the move from that origin. `None` past
    /// `cap` cells, where paste falls back to the plain-text grid.
    pub fn cell_inputs(
        &mut self,
        bytes: &[u8],
        sheet_index: usize,
        range: &str,
        cap: u64,
    ) -> Result<Option<Value>, String> {
        let r = parse_range(range).ok_or_else(|| format!("invalid range {}", range))?;
        let sheet = if let Some(host) = self.edit_host_grid() {
            // Once editing, the copy also snapshots the block's formats, merges and validations, so a paste
            // inside the workbook brings them (the text clipboard carries none).
            let clip =
                nitro_xml_xlsx::edit::paste_cells::capture_clip(host, sheet_index as u32, &r, cap)
                    .map_err(|e| e.to_string())?;
            if clip.is_some() {
                return Ok(clip);
            }
            host.sheets
                .get(sheet_index)
                .ok_or_else(|| format!("sheet index {} out of range", sheet_index))?
        } else {
            self.ensure_range_cells(bytes, sheet_index, range)?;
            self.sheets[sheet_index].as_ref().expect("parsed")
        };
        Ok(
            nitro_xml_xlsx::editor::cell_inputs_block(&self.workbook, sheet, &r, cap).map(
                |rows| serde_json::json!({ "sheet": sheet_index, "row": r.start.row, "col": r.start.col, "rows": rows }),
            ),
        )
    }

    /// Typed values of at most `cap` cells of `range` for `getSelection()` (#561); same cell
    /// source as copy. Returns `{ "values": [[...]], "truncated": bool }`.
    pub fn cell_values(
        &mut self,
        bytes: &[u8],
        sheet_index: usize,
        range: &str,
        cap: usize,
    ) -> Result<Value, String> {
        if let Some(edit) = self.edit.as_ref() {
            let host = edit.host();
            let sheet = host
                .sheets
                .get(sheet_index)
                .ok_or_else(|| format!("sheet index {} out of range", sheet_index))?;
            let (values, truncated) = cell_values_json(sheet, range, cap)?;
            return Ok(serde_json::json!({ "values": values, "truncated": truncated }));
        }
        if sheet_index >= self.sheets.len() {
            return Err(format!("sheet index {} out of range", sheet_index));
        }
        let r = parse_range(range).ok_or_else(|| format!("invalid range {}", range))?;
        let (rows, cols) = clipped_dims(&r, cap);
        if self.lazy.is_some() {
            let rect = ViewportRect {
                r0: r.start.row,
                c0: r.start.col,
                r1: r.start.row + rows as u32 - 1,
                c1: r.start.col + cols as u32 - 1,
            };
            self.sync_lazy_sheet(sheet_index, rect)?;
        } else {
            self.ensure_sheet_parsed(bytes, sheet_index)?;
        }
        let sheet = self.sheets[sheet_index]
            .as_ref()
            .ok_or("sheet not parsed")?;
        let (values, truncated) = cell_values_json(sheet, range, cap)?;
        Ok(serde_json::json!({ "values": values, "truncated": truncated }))
    }

    /// Sheet index for a host `getRange()` address prefix (`Sheet1`, `'My Sheet'`), matched
    /// case-insensitively; `None` means the active sheet.
    fn host_sheet_index(&self, name: Option<&str>) -> Result<usize, String> {
        let Some(name) = name else {
            return Ok(self.active);
        };
        self.workbook
            .sheets
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("sheet {name:?} not found"))
    }

    /// `getRange()` (#630): `address` is `Sheet!A1:F200`, `'My Sheet'!A1` or a bare range on the
    /// active sheet. Reads at most `cap` cells; the rest is reported via `truncated`/`nextRange`.
    /// Read-only: never moves the selection, the viewport or the dirty state.
    pub fn host_range(
        &mut self,
        bytes: &[u8],
        address: &str,
        reads: RangeReads,
        cap: usize,
    ) -> Result<Value, String> {
        let (name, range) = split_sheet_address(address);
        let sheet_index = self.host_sheet_index(name.as_deref())?;
        let r = parse_range(range).ok_or_else(|| format!("invalid range {}", range))?;
        if let Some(host) = self.edit_host_grid() {
            let sheet = host
                .sheets
                .get(sheet_index)
                .ok_or_else(|| format!("sheet index {} out of range", sheet_index))?;
            return Self::finish_range(&self.workbook, sheet, sheet_index, range, cap, reads);
        }
        let (rows, cols) = clipped_dims(&r, cap);
        if self.lazy.is_some() {
            let rect = ViewportRect {
                r0: r.start.row,
                c0: r.start.col,
                r1: r.start.row + rows as u32 - 1,
                c1: r.start.col + cols as u32 - 1,
            };
            self.sync_lazy_sheet(sheet_index, rect)?;
        } else {
            self.ensure_sheet_parsed(bytes, sheet_index)?;
        }
        let sheet = self.sheets[sheet_index]
            .as_ref()
            .ok_or("sheet not parsed")?;
        Self::finish_range(&self.workbook, sheet, sheet_index, range, cap, reads)
    }

    fn finish_range(
        workbook: &WorkbookSlice,
        sheet: &ActiveWorksheet,
        sheet_index: usize,
        range: &str,
        cap: usize,
        reads: RangeReads,
    ) -> Result<Value, String> {
        let RangeReads {
            formulas,
            formats,
            styles,
        } = reads;
        let mut v = cell_range_json(workbook, sheet, range, cap, formulas, formats, styles)?;
        v["sheet"] = serde_json::json!(workbook.sheets[sheet_index].name);
        v["sheetIndex"] = serde_json::json!(sheet_index);
        Ok(v)
    }

    /// `getContent()` for xlsx (#630): every sheet with its used range (`null` when empty).
    pub fn host_content(&mut self, bytes: &[u8]) -> Result<Value, String> {
        let mut sheets = Vec::new();
        for index in 0..self.workbook.sheets.len() {
            let used = if let Some(host) = self.edit_host_grid() {
                host.sheets
                    .get(index)
                    .and_then(nitro_xml_xlsx::sheet_access::used_range)
            } else {
                self.ensure_sheet_parsed(bytes, index)?;
                self.sheets[index]
                    .as_ref()
                    .and_then(nitro_xml_xlsx::sheet_access::used_range)
            };
            let stub = &self.workbook.sheets[index];
            let mut sheet = serde_json::json!({
                "name": stub.name,
                "index": index,
                "hidden": stub.state != nitro_xml_xlsx::model::SheetState::Visible,
                "usedRange": used.map(|r| nitro_xml_xlsx::format_range(&r)),
            });
            // What an edit names by id or by name, for a host or an agent that wants to change it.
            if let Some(host) = self.edit.as_ref().map(|e| e.host()) {
                let ids = host.chart_ids(index).into_iter();
                sheet["charts"] = ids.filter_map(|id| host.describe_chart(id)).collect();
                let pivots = host.sheets.get(index).map_or(&[][..], |s| &s.pivot_tables);
                sheet["pivotTables"] = pivots
                    .iter()
                    .map(|p| {
                        let range = nitro_xml_xlsx::format_range(&p.extent());
                        serde_json::json!({ "name": p.name, "range": range })
                    })
                    .collect();
            }
            sheets.push(sheet);
        }
        Ok(serde_json::json!({
            "schema": 1,
            "format": "xlsx",
            "activeSheet": self.workbook.sheets.get(self.active).map(|s| s.name.clone()),
            "sheets": sheets,
        }))
    }

    pub fn hyperlink_at(
        &mut self,
        bytes: &[u8],
        sheet_index: usize,
        row: u32,
        col: u32,
    ) -> Result<Option<Value>, String> {
        // With an edit session the host holds the current workbook, hyperlinks included: it
        // answers, and a sheet it lacks is an error (never the file as opened).
        if let Some(edit) = self.edit.as_ref() {
            let host = edit.host();
            let sheet = host
                .sheets
                .get(sheet_index)
                .ok_or_else(|| format!("sheet index {sheet_index} out of range"))?;
            return Ok(hyperlink_at(&host.workbook, sheet, sheet_index, row, col));
        }
        self.materialise_full(bytes)?;
        let workbook = &self.workbook;
        let sheet = self
            .sheets
            .get(sheet_index)
            .and_then(|s| s.as_ref())
            .ok_or_else(|| format!("sheet index {sheet_index} out of range"))?;
        Ok(hyperlink_at(workbook, sheet, sheet_index, row, col))
    }

    pub fn search(
        &mut self,
        bytes: &[u8],
        query: &str,
        opts: SearchOptions,
    ) -> Result<Value, String> {
        // With an edit session the host holds the current cells: `materialise_full` re-parses the
        // file as opened, so Find would miss typed or filled text and still find deleted text.
        if let Some(edit) = self.edit.as_ref() {
            let host = edit.host();
            return Ok(search_sheets(
                &host.workbook,
                AllSheetsRef::Dense(&host.sheets),
                query,
                opts,
            ));
        }
        self.materialise_full(bytes)?;
        Ok(search_workbook(&self.workbook, &self.sheets, query, opts))
    }
}

fn grid_metrics(sheet: &ActiveWorksheet, zoom: Option<f64>, headers: Option<bool>) -> GridMetrics {
    create_grid_metrics(
        sheet,
        GridMetricsOptions {
            zoom,
            headers,
            ..GridMetricsOptions::default()
        },
    )
}

fn grid_hit_input<'a>(
    metrics: &'a GridMetrics,
    sheet: &ActiveWorksheet,
    scroll_x: i32,
    scroll_y: i32,
    width: i32,
    height: i32,
) -> HitInput<'a> {
    let header = header_sizes(sheet, metrics, metrics.last_row);
    let (frozen_rows, frozen_cols) = sheet
        .view
        .freeze
        .as_ref()
        .map(|f| (f.rows, f.cols))
        .unwrap_or((0, 0));
    HitInput {
        metrics,
        header_w: header.w,
        header_h: header.h,
        width,
        height,
        scroll_x,
        scroll_y,
        frozen_rows,
        frozen_cols,
    }
}

fn default_cell_rect() -> ViewportRect {
    // 800×600 host, default column ~64px and row ~20px, minus headers.
    ViewportRect {
        r0: 0,
        c0: 0,
        r1: 36,
        c1: 14,
    }
}

pub fn is_xlsx_extension(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "xlsx" | "xlsm" | "xltx" | "xltm")
}

/// `{"caseSensitive": bool, "matchEntireCell": bool}`; an empty string means no options. Anything
/// else (bad JSON, a non-boolean, an unknown key) is refused instead of quietly searching with defaults.
pub fn search_options_from_json(raw: &str) -> Result<SearchOptions, String> {
    let mut opts = SearchOptions::default();
    if raw.is_empty() {
        return Ok(opts);
    }
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("search options: {e}"))?;
    let obj = v
        .as_object()
        .ok_or_else(|| "search options must be a JSON object".to_owned())?;
    for (k, val) in obj {
        let on = val
            .as_bool()
            .ok_or_else(|| format!("search option `{k}` must be true or false"))?;
        match k.as_str() {
            "caseSensitive" => opts.case_sensitive = on,
            "matchEntireCell" => opts.match_entire = on,
            _ => return Err(format!("unknown search option `{k}`")),
        }
    }
    Ok(opts)
}

pub fn process_frame(handle: &mut crate::handle::Handle) {
    let events: Vec<Event> = handle.events.pending_snapshot();
    let selection = if let Some(ref mut xlsx) = handle.xlsx {
        xlsx.process_events(&events, &handle.strings)
    } else {
        None
    };
    if let Some(r) = selection {
        if handle.shell.selection_ref != r {
            handle.shell.selection_ref = r;
            handle.shell.dirty_ui = true;
        }
    }
    handle.events.drain();
    if handle
        .xlsx
        .as_mut()
        .is_some_and(|xlsx| std::mem::take(&mut xlsx.edit_text_moved))
    {
        handle.shell.dirty_ui = true;
    }
    if let Some(ref mut xlsx) = handle.xlsx {
        // Second+ frames: finish deferred SeekTail/SkipRows shell, then paint.
        // First openDocument frame paints without this (pending set during that paint).
        let _ = xlsx.flush_pending_tail();
        // Drop unacked measure reqs from a prior paint (e.g. openDocument) so this
        // frame's batch matches the commands about to be taken.
        handle.measures.clear_pending();
        let bytes = &handle.bytes;
        xlsx.paint(
            bytes,
            &mut handle.strings,
            &mut handle.commands,
            &mut handle.measures,
        );
    }
}

/// Split `Sheet!A1:B2` / `'It''s'!A1` into the (unquoted) sheet name and the range part.
fn split_sheet_address(address: &str) -> (Option<String>, &str) {
    let a = address.trim();
    if let Some(rest) = a.strip_prefix('\'') {
        // Quoted names double any embedded quote.
        let mut name = String::new();
        let mut chars = rest.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            if c == '\'' {
                if matches!(chars.peek(), Some((_, '\''))) {
                    name.push('\'');
                    chars.next();
                    continue;
                }
                let tail = rest[i + 1..].strip_prefix('!').unwrap_or(&rest[i + 1..]);
                return (Some(name), tail);
            }
            name.push(c);
        }
        return (None, a);
    }
    match a.rsplit_once('!') {
        Some((name, range)) => (Some(name.to_owned()), range),
        None => (None, a),
    }
}

impl XlsxState {
    /// Select several ranges at once on the active sheet, the first range's top-left cell active.
    pub(crate) fn apply_multi_selection(
        &mut self,
        ranges: Vec<nitro_xml_xlsx::model::CellRange>,
    ) -> Result<String, String> {
        self.selected_chart = None;
        let active = ranges
            .first()
            .ok_or_else(|| "a selection needs at least one range".to_string())?
            .start;
        let sheet = self
            .sheet_mut(self.active)
            .ok_or_else(|| "no active sheet".to_string())?;
        let selection = SheetSelection {
            active,
            anchor: active,
            ranges,
        };
        let normalized = selection_ref(&selection);
        sheet.view.selection = Some(selection);
        Ok(normalized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_scroll_refuses_when_active_sheet_unreachable() {
        // Catches: setPosition scroll silently dropped when the sheet slot is empty (editable xlsx, #606).
        let bytes: Arc<[u8]> =
            Arc::from(&include_bytes!("../../../../demo/samples/sample.xlsx")[..]);
        let (mut x, _) = XlsxState::open(bytes).unwrap();
        assert!(x.set_host_scroll(None, Some(0.0)).is_ok());
        let active = x.active;
        x.sheets[active] = None;
        x.lazy = None;
        assert!(x.set_host_scroll(None, Some(80.0)).is_err());
    }

    #[test]
    fn visible_plane_box_is_in_sheet_pixels_at_any_zoom() {
        // Catches: the visible area for a new chart's placement left in screen pixels at a zoom other than 100%, so a chart
        // inserted at 150% or 50% lands partly or wholly off screen.
        let bytes: Arc<[u8]> =
            Arc::from(&include_bytes!("../../../../demo/samples/sample.xlsx")[..]);
        let (mut x, _) = XlsxState::open(bytes).unwrap();
        x.viewport_w = 1200;
        x.viewport_h = 800;
        let (_, _, w100, h100) = x.visible_plane_box().unwrap();
        x.set_zoom_pct(200.0);
        let (left0, top0, w200, h200) = x.visible_plane_box().unwrap();
        assert!(
            w200 * 10 < w100 * 6 && h200 * 10 < h100 * 6,
            "{w100}x{h100} at 100%, {w200}x{h200} at 200%"
        );
        x.scroll_x = 400;
        x.scroll_y = 300;
        let (left1, top1, _, _) = x.visible_plane_box().unwrap();
        assert_eq!((left1 - left0, top1 - top0), (200, 150));
    }
}
