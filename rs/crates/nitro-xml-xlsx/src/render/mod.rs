// SPDX-License-Identifier: MIT
//! Xlsx painters: grid (X1–X6, #18) and chart adapter (#28).

mod autofilter;
mod cells;
pub(crate) mod chart_refs;
mod chart_sheet;
mod cond_format;
mod drawings;
mod edit_look;
mod edit_refs;
mod geometry;
mod grid;
mod gridlines;
mod headers;
mod navigate;
mod paint_encode;
mod pivot;
mod print_page;
mod scroll_state;
mod selection;
mod selection_ops;
mod slicers;
mod sparkline;
mod table_buttons;
mod trace;
mod viewport;

pub use chart_refs::chart_ref_sheets;
pub(crate) use drawings::is_pivot_chart;
pub use geometry::{
    clamped_hit, col_at_x, header_sizes, hit, row_at_y, scroll_to_reveal, Hit, HitArea, HitInput,
};
pub use navigate::{arrow_origin, navigate_arrow, Arrow};
pub use print_page::paint_print_page;
pub use selection::FILL_HANDLE_PX;
pub use selection_ops::{
    all_range, ctrl_arrow_target, current_region, current_region_or_all, extend_selection,
    last_used_cell, moving_end, select_cell, selection_ref,
};
pub use slicers::{slicer_key, SlicerPaint};

pub(crate) use selection_ops::grow_region;

pub mod chart;

use nitro_xml_render::command_buffer::CommandBuffer;
use nitro_xml_render::measure::MeasureBatch;

use crate::intern::StringIntern;
use crate::model::{ActiveWorksheet, WorkbookSlice};
use crate::view::metrics::{create_grid_metrics, GridMetricsOptions};
use crate::view::sheets_ref::AllSheetsRef;

pub struct GridPaintViewport {
    pub scroll_x: i32,
    pub scroll_y: i32,
    pub width: i32,
    pub height: i32,
    pub frozen_rows: u32,
    pub frozen_cols: u32,
    /// Zoom percent \[10, 400\]; `None` uses the sheet's stored zoom (#29 shell).
    pub zoom_pct: Option<f64>,
    /// Host `gridlines` option: `Some(v)` paints (or hides) gridlines whatever the sheet's own
    /// `showGridLines` says; `None` follows the sheet. Never saved.
    pub gridlines: Option<bool>,
    /// Host `headings` option, as `gridlines` is for the gridlines.
    pub headings: Option<bool>,
    /// Paint PivotTables as plain cached cells: no pivot style, indent, buttons or status hint. A
    /// per-document, paint-only switch for the visual parity harness (the upstream oracle never
    /// paints pivots); never saved and never set by the viewer itself.
    pub hide_pivots: bool,
}

/// In-cell editor overlay drawn on top of the active cell (#69).
#[derive(Debug, Clone)]
pub struct EditOverlay {
    pub row: u32,
    pub col: u32,
    pub text: String,
    pub caret: usize,
    /// The other end of the selected text; the caret's place when nothing is selected.
    pub anchor: usize,
    /// Function names listed under the cell while a name is being typed, and the highlighted row.
    pub suggestions: Vec<String>,
    pub suggestion: usize,
    /// Signature hint for the call the caret is in: `(name, argument labels, highlighted index)`.
    pub tooltip: Option<(String, Vec<String>, Option<usize>)>,
    /// References in the formula being edited, painted in their colours and outlined on the grid.
    pub tokens: Vec<crate::editor::formula_refs::RefToken>,
}

/// Stale-formula marks and the in-cell editor for one paint (#69). Empty in the viewer.
#[derive(Debug, Clone, Default)]
pub struct EditorPaintHints {
    pub stale: Vec<(u32, u32)>,
    pub edit: Option<EditOverlay>,
    /// Paint the fill handle on the selection's corner (editable sheets only).
    pub fill_handle: bool,
    /// Dashed outline of the area an in-flight fill drag will cover.
    pub fill_preview: Option<crate::model::CellRange>,
    /// Part name of the chart drawn as selected (grips, selection outline) on this sheet.
    pub selected_chart: Option<String>,
    /// Editable grids say on their root (`data-chart`) whether a chart is selected, for the Chart Design tab.
    /// `None` (viewers) writes nothing.
    pub chart_state: Option<bool>,
    /// What the Table Design tab shows for the table under the active cell (`data-table`, JSON; empty outside a table).
    /// `None` (viewers) writes nothing.
    pub table_state: Option<String>,
    /// What the Sparkline tab shows for the sparkline in the active cell (`data-spark`, JSON; empty for none).
    /// `None` (viewers) writes nothing.
    pub spark_state: Option<String>,
    /// The PivotTable under the active cell (`data-pivot-state`, JSON; empty outside one), for the Fields pane and the
    /// PivotTable tabs. `None` (viewers) writes nothing.
    pub pivot_state: Option<String>,
    /// Whether the sheet is protected (`data-protect`: empty, `1`, or `2` when a password unprotects it), for the Review
    /// tab's Protect Sheet button. `None` (viewers) writes nothing.
    pub protect_state: Option<&'static str>,
    /// The buttons of the slicers on this sheet, and how far each is scrolled.
    pub slicers: SlicerPaint,
    /// What the Slicer tab shows for the selected slicer (`data-slicer-state`, JSON; empty for none).
    /// `None` (viewers) writes nothing.
    pub slicer_state: Option<String>,
    /// Which sheets have PivotTables changed here, each with a number that a further change moves (`data-pivots`).
    pub pivot_log: Option<String>,
    /// Trace Precedents / Dependents arrows on this sheet.
    pub trace: Vec<crate::trace::Arrow>,
}

/// Build one frame's command buffer for the cell grid (X1–X6). Returns the byte offset where the overlay
/// (selection, autofilter buttons, headers: the part a selection change alone redraws) starts.
#[allow(clippy::too_many_arguments)]
pub fn paint_grid_frame<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    measures: &mut MeasureBatch,
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: &[Option<ActiveWorksheet>],
    viewport: &GridPaintViewport,
    hints: &EditorPaintHints,
) -> usize {
    let metrics = create_grid_metrics(
        sheet,
        GridMetricsOptions {
            zoom: viewport.zoom_pct,
            headers: viewport.headings,
            ..GridMetricsOptions::default()
        },
    );
    if sheet.is_chart_sheet() {
        return chart_sheet::paint(
            buf,
            intern,
            measures,
            workbook,
            sheet,
            AllSheetsRef::Sparse(all_sheets),
            viewport,
        );
    }
    buf.begin();
    // First-frame cells_1k cmdbuf is ~100 KiB; reserve avoids repeated reallocs
    // during SetStyle/SetAttr encode (#30 WASM encode cut).
    buf.reserve(128 * 1024);
    // One ChromeKeys per frame — shared by grid/headers/gridlines/selection.
    let chrome = paint_encode::ChromeKeys::new(intern);
    grid::paint_frame(buf, intern, &chrome, sheet, viewport, &metrics);
    gridlines::paint(buf, intern, &chrome, sheet, &metrics, viewport);
    cells::paint(
        buf,
        intern,
        measures,
        workbook,
        sheet,
        sheet_index,
        AllSheetsRef::Sparse(all_sheets),
        &metrics,
        viewport,
        hints,
    );
    drawings::paint(
        buf,
        intern,
        measures,
        workbook,
        sheet,
        sheet_index,
        AllSheetsRef::Sparse(all_sheets),
        &metrics,
        viewport,
        hints.selected_chart.as_deref(),
        &hints.slicers,
    );
    let overlay = buf.as_slice().len();
    selection::paint(buf, intern, &chrome, sheet, &metrics, viewport, hints);
    trace::paint(buf, intern, &metrics, viewport, &hints.trace);
    autofilter::paint(buf, intern, &chrome, sheet, &metrics, viewport);
    pivot::paint(buf, intern, &chrome, workbook, sheet, &metrics, viewport);
    paint_context_state(buf, intern, hints);
    scroll_state::paint(buf, intern, sheet, &metrics, viewport);
    table_buttons::paint(buf, intern, &chrome, sheet, &metrics, viewport);
    headers::paint(buf, intern, &chrome, sheet, &metrics, viewport);
    cond_format::paint(buf);
    overlay
}

/// Like [`paint_grid_frame`] but reads cross-sheet data from a dense edit-host grid (no viewer clone).
#[allow(clippy::too_many_arguments)]
pub fn paint_grid_frame_host<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    measures: &mut MeasureBatch,
    workbook: &WorkbookSlice,
    all_sheets: &[ActiveWorksheet],
    sheet_index: usize,
    viewport: &GridPaintViewport,
    hints: &EditorPaintHints,
) -> usize {
    let sheet = all_sheets
        .get(sheet_index)
        .expect("paint_grid_frame_host: sheet index");
    if sheet.is_chart_sheet() {
        return chart_sheet::paint(
            buf,
            intern,
            measures,
            workbook,
            sheet,
            AllSheetsRef::Dense(all_sheets),
            viewport,
        );
    }
    let metrics = create_grid_metrics(
        sheet,
        GridMetricsOptions {
            zoom: viewport.zoom_pct,
            headers: viewport.headings,
            ..GridMetricsOptions::default()
        },
    );
    buf.begin();
    buf.reserve(128 * 1024);
    let chrome = paint_encode::ChromeKeys::new(intern);
    grid::paint_frame(buf, intern, &chrome, sheet, viewport, &metrics);
    gridlines::paint(buf, intern, &chrome, sheet, &metrics, viewport);
    cells::paint(
        buf,
        intern,
        measures,
        workbook,
        sheet,
        sheet_index,
        AllSheetsRef::Dense(all_sheets),
        &metrics,
        viewport,
        hints,
    );
    drawings::paint(
        buf,
        intern,
        measures,
        workbook,
        sheet,
        sheet_index,
        AllSheetsRef::Dense(all_sheets),
        &metrics,
        viewport,
        hints.selected_chart.as_deref(),
        &hints.slicers,
    );
    let overlay = buf.as_slice().len();
    selection::paint(buf, intern, &chrome, sheet, &metrics, viewport, hints);
    trace::paint(buf, intern, &metrics, viewport, &hints.trace);
    autofilter::paint(buf, intern, &chrome, sheet, &metrics, viewport);
    pivot::paint(buf, intern, &chrome, workbook, sheet, &metrics, viewport);
    paint_context_state(buf, intern, hints);
    scroll_state::paint(buf, intern, sheet, &metrics, viewport);
    table_buttons::paint(buf, intern, &chrome, sheet, &metrics, viewport);
    headers::paint(buf, intern, &chrome, sheet, &metrics, viewport);
    cond_format::paint(buf);
    overlay
}

/// Written with the overlay and also when nothing is selected: a selection-only frame redraws just the overlay, so the
/// attribute has to be set to clear it.
fn paint_context_state<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    hints: &EditorPaintHints,
) {
    if let Some(on) = hints.chart_state {
        let key = intern.intern("data-chart");
        let value = intern.intern(if on { "1" } else { "" });
        buf.set_attr(grid::ROOT_ID, key, value);
    }
    if let Some(state) = &hints.spark_state {
        let key = intern.intern("data-spark");
        let value = intern.intern(state);
        buf.set_attr(grid::ROOT_ID, key, value);
    }
    if let Some(state) = &hints.pivot_state {
        let key = intern.intern("data-pivot-state");
        let value = intern.intern(state);
        buf.set_attr(grid::ROOT_ID, key, value);
    }
    if let Some(state) = &hints.slicer_state {
        let key = intern.intern("data-slicer-state");
        let value = intern.intern(state);
        buf.set_attr(grid::ROOT_ID, key, value);
    }
    if let Some(log) = &hints.pivot_log {
        let key = intern.intern("data-pivots");
        let value = intern.intern(log);
        buf.set_attr(grid::ROOT_ID, key, value);
    }
    if let Some(state) = hints.protect_state {
        let key = intern.intern("data-protect");
        let value = intern.intern(state);
        buf.set_attr(grid::ROOT_ID, key, value);
    }
    if let Some(state) = &hints.table_state {
        let key = intern.intern("data-table");
        let value = intern.intern(state);
        buf.set_attr(grid::ROOT_ID, key, value);
    }
}

/// Convenience: allocate a fresh buffer (tests / dumps).
pub fn paint_grid_frame_vec<I: StringIntern>(
    intern: &mut I,
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: &[Option<ActiveWorksheet>],
    viewport: &GridPaintViewport,
) -> Vec<u8> {
    let mut buf = CommandBuffer::new();
    let mut measures = MeasureBatch::new();
    paint_grid_frame(
        &mut buf,
        intern,
        &mut measures,
        workbook,
        sheet,
        sheet_index,
        all_sheets,
        viewport,
        &EditorPaintHints::default(),
    );
    buf.take()
}

/// Same as [`paint_grid_frame_vec`] with stale marks and the in-cell editor (#69).
pub fn paint_grid_frame_with_hints<I: StringIntern>(
    intern: &mut I,
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: &[Option<ActiveWorksheet>],
    viewport: &GridPaintViewport,
    hints: &EditorPaintHints,
) -> Vec<u8> {
    let mut buf = CommandBuffer::new();
    let mut measures = MeasureBatch::new();
    paint_grid_frame(
        &mut buf,
        intern,
        &mut measures,
        workbook,
        sheet,
        sheet_index,
        all_sheets,
        viewport,
        hints,
    );
    buf.take()
}
