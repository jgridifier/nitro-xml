// SPDX-License-Identifier: MIT
//! One printed page of a sheet: the ordinary grid painters over exactly the page's cells, with no
//! panes, selection, filter buttons or heading highlight (paper has none of those).

use nitro_xml_render::command_buffer::CommandBuffer;
use nitro_xml_render::measure::MeasureBatch;

use super::{
    cells, drawings, grid, gridlines, headers, paint_encode, EditorPaintHints, GridPaintViewport,
};
use crate::intern::StringIntern;
use crate::model::{ActiveWorksheet, WorkbookSlice};
use crate::print::{PrintPage, PrintSetup};
use crate::view::metrics::{create_grid_metrics, GridMetricsOptions};
use crate::view::sheets_ref::AllSheetsRef;

#[allow(clippy::too_many_arguments)]
pub fn paint_print_page<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    measures: &mut MeasureBatch,
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: AllSheetsRef<'_>,
    setup: &PrintSetup,
    page: &PrintPage,
) {
    let mut metrics = create_grid_metrics(
        sheet,
        GridMetricsOptions {
            zoom: Some(setup.scale),
            headers: Some(setup.headings),
            ignore_freeze: true,
            ..GridMetricsOptions::default()
        },
    );
    // A page that opens with the repeated titles shows them, then its own rows: the rows before the titles and the ones
    // between the titles and the page are taken out, so the page starts at the top with nothing in between.
    let (mut scroll_x, mut scroll_y) = (metrics.col_left(page.col0), metrics.row_top(page.row0));
    if let Some((first, last)) = page.title_rows {
        metrics.rows = metrics
            .rows
            .clone()
            .with_hidden_prefix(first)
            .with_skipped_span(last + 1, page.row0);
        scroll_y = 0;
    }
    if let Some((first, last)) = page.title_cols {
        metrics.cols = metrics
            .cols
            .clone()
            .with_hidden_prefix(first)
            .with_skipped_span(last + 1, page.col0);
        scroll_x = 0;
    }
    let viewport = GridPaintViewport {
        scroll_x,
        scroll_y,
        width: page.width,
        height: page.height,
        frozen_rows: 0,
        frozen_cols: 0,
        zoom_pct: Some(setup.scale),
        gridlines: Some(setup.grid_lines),
        headings: Some(setup.headings),
        hide_pivots: false,
    };
    buf.begin();
    buf.reserve(64 * 1024);
    let chrome = paint_encode::ChromeKeys::new(intern);
    grid::paint_frame(buf, intern, &chrome, sheet, &viewport, &metrics);
    gridlines::paint(buf, intern, &chrome, sheet, &metrics, &viewport);
    cells::paint(
        buf,
        intern,
        measures,
        workbook,
        sheet,
        sheet_index,
        all_sheets,
        &metrics,
        &viewport,
        &EditorPaintHints::default(),
    );
    drawings::paint(
        buf,
        intern,
        measures,
        workbook,
        sheet,
        sheet_index,
        all_sheets,
        &metrics,
        &viewport,
        None,
        &super::SlicerPaint::of(workbook, sheet, all_sheets),
    );
    headers::paint(buf, intern, &chrome, sheet, &metrics, &viewport);
}
