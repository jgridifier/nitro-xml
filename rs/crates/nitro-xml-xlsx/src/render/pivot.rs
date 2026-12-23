// SPDX-License-Identifier: MIT
//! PivotTable decorations drawn over the cells: field dropdown buttons on header cells and the
//! expand/collapse boxes beside row items. Drawn only: they take no pointer events and cannot be
//! focused. Also marks the grid root while the active cell is inside a PivotTable, which the
//! status bar shows. The look of the cells themselves is in [`crate::pivot_view`].

use nitro_xml_render::command_buffer::CommandBuffer;

use crate::intern::StringIntern;
use crate::model::{ActiveWorksheet, WorkbookSlice};
use crate::pivot::{pivot_covering, PivotTable};
use crate::pivot_view::{DRILL_BOX_PX, DRILL_MARGIN_PX};
use crate::render::geometry::header_sizes;
use crate::render::grid::{
    OVERLAY_CORNER_ID, OVERLAY_ID, OVERLAY_LEFT_ID, OVERLAY_TOP_ID, ROOT_ID,
};
use crate::render::paint_encode::{place_style_attr, set_attr_v, ChromeKeys};
use crate::render::selection_ops::paint_selection;
use crate::render::viewport::visible_cells_for_host;
use crate::render::GridPaintViewport;
use crate::sheet_access::CellIndex;
use crate::view::cell_view::effective_style_id;
use crate::view::metrics::GridMetrics;
use crate::view::units::INDENT_PX_PER_LEVEL;

const FIELD_BUTTON_BASE: u32 = 600_000;
/// Clear of the row elements (`cells::ROW_BASE`): the same id twice drew the box in place of a row.
const DRILL_BASE: u32 = 800_000;
const EMPTY_BASE: u32 = 860_000;
/// Per-frame cap on drawn decorations (a pivot is far smaller than this).
const MAX_DECORATIONS: u32 = 50_000;

fn overlay_layer(viewport: &GridPaintViewport, row: u32, col: u32) -> u32 {
    match (row < viewport.frozen_rows, col < viewport.frozen_cols) {
        (true, true) => OVERLAY_CORNER_ID,
        (true, false) => OVERLAY_TOP_ID,
        (false, true) => OVERLAY_LEFT_ID,
        (false, false) => OVERLAY_ID,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn paint<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &ChromeKeys,
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    metrics: &GridMetrics,
    viewport: &GridPaintViewport,
) {
    // Status bar: the active cell is inside a PivotTable (read-only). Always written, empty outside a
    // pivot: a selection-only frame redraws just the overlay, so the attribute must be set to clear it.
    let hidden = sheet.pivot_tables.is_empty() || viewport.hide_pivots;
    let active = paint_selection(sheet).active;
    let name = if hidden {
        ""
    } else {
        pivot_covering(sheet, active.row, active.col).map_or("", |p| p.name.as_str())
    };
    let key = intern.intern("data-pivot");
    set_attr_v(buf, intern, ROOT_ID, key, name);
    if hidden {
        return;
    }

    let sizes = header_sizes(sheet, metrics, metrics.last_row);
    let vis = visible_cells_for_host(metrics, viewport, sizes.w, sizes.h);
    let rebuilt;
    let index = if sheet.cell_pos.synced_len() == sheet.cells.len() {
        &sheet.cell_pos
    } else {
        rebuilt = CellIndex::build(sheet);
        &rebuilt
    };
    let span = intern.intern("span");
    let class_key = keys.class;
    let class_btn = intern.intern("xg-dd xg-pv xg-pv-field");
    let class_on = intern.intern("xg-dd xg-pv xg-pv-field xg-af-on");
    let class_empty = intern.intern("xg-pv xg-pv-empty");
    let class_drill = intern.intern("xg-pv xg-pv-drill");
    let hidden_key = intern.intern("aria-hidden");
    let hidden_val = intern.intern("true");
    let testid_key = intern.intern("data-testid");
    let drill_key = intern.intern("data-pivot-drill");
    let zoom = metrics.zoom / 100.0;

    let mut drawn = 0u32;
    for pivot in &sheet.pivot_tables {
        let (first_row, last_row, first_col, last_col) = bounds(pivot);
        let captions = pivot.captions();
        if pivot.is_empty_report() {
            // Excel's box where a report without fields will stand.
            let id = EMPTY_BASE + drawn;
            drawn += 1;
            let (from, to) = (&pivot.location.start, &pivot.location.end);
            let (left, top) = (metrics.col_left(from.col), metrics.row_top(from.row));
            buf.create_element(id, span, overlay_layer(viewport, from.row, from.col));
            buf.set_attr(id, class_key, class_empty);
            set_attr_v(buf, intern, id, testid_key, "pivot-empty");
            let text = format!(
                "{}\nTo build a report, choose fields from the PivotTable Fields list.",
                pivot.name
            );
            buf.set_text(id, intern.intern(&text));
            place_style_attr(
                buf,
                intern,
                keys,
                id,
                left,
                top,
                metrics.col_left(to.col + 1) - left,
                metrics.row_top(to.row + 1) - top,
            );
        }
        for row in vis.frozen_rows.iter().chain(vis.rows.iter()).copied() {
            if row < first_row || row > last_row || metrics.row_height(row) <= 0 {
                continue;
            }
            for col in vis.frozen_cols.iter().chain(vis.cols.iter()).copied() {
                if col < first_col || col > last_col || metrics.col_width(col) <= 0 {
                    continue;
                }
                if drawn >= MAX_DECORATIONS {
                    return;
                }
                let style_id = effective_style_id(sheet, index, row, col);
                let style = workbook.styles.get(style_id as usize);
                // The value cell of a filter made here; a file marks its own with a style.
                let filter_value = pivot.authored
                    && col == pivot.location.start.col + 1
                    && pivot.contains_page_area(row, col);
                let is_field_button = filter_value
                    || style.is_some_and(|s| s.pivot_button == Some(true))
                    || captions.iter().any(|c| c.row == row && c.col == col);
                let parent = overlay_layer(viewport, row, col);
                if is_field_button {
                    let id = FIELD_BUTTON_BASE + drawn;
                    drawn += 1;
                    let (w, h) = (metrics.col_width(col), metrics.row_height(row));
                    let (btn_w, btn_h) = (17.min(w), 17.min(h));
                    buf.create_element(id, span, parent);
                    let on = is_filtered(pivot, row, col);
                    buf.set_attr(id, class_key, if on { class_on } else { class_btn });
                    buf.set_attr(id, hidden_key, hidden_val);
                    set_attr_v(
                        buf,
                        intern,
                        id,
                        testid_key,
                        &format!("pivot-field-button-{row}-{col}"),
                    );
                    place_style_attr(
                        buf,
                        intern,
                        keys,
                        id,
                        metrics.col_left(col) + w - btn_w - 1,
                        metrics.row_top(row) + h - btn_h - 1,
                        btn_w,
                        btn_h,
                    );
                }
                let Some(item_index) = pivot
                    .role(row, col)
                    .and_then(|r| r.row_item)
                    .filter(|_| pivot.contains(row, col))
                else {
                    continue;
                };
                let item = &pivot.row_items[item_index];
                if pivot.label_column(item.depth) != col {
                    continue;
                }
                let Some(expanded) = pivot.drill_state(item_index) else {
                    continue;
                };
                let own_indent = style
                    .and_then(|s| s.alignment.as_ref())
                    .and_then(|a| a.indent)
                    .unwrap_or(0.0);
                let levels = if own_indent == 0.0 {
                    f64::from(pivot.indent_levels(item))
                } else {
                    own_indent
                };
                let box_px = (DRILL_BOX_PX * zoom).round() as i32;
                let id = DRILL_BASE + drawn;
                drawn += 1;
                let h = metrics.row_height(row);
                buf.create_element(id, span, parent);
                buf.set_attr(id, class_key, class_drill);
                buf.set_attr(id, hidden_key, hidden_val);
                set_attr_v(
                    buf,
                    intern,
                    id,
                    drill_key,
                    if expanded { "expanded" } else { "collapsed" },
                );
                set_attr_v(
                    buf,
                    intern,
                    id,
                    testid_key,
                    &format!("pivot-drill-{row}-{col}"),
                );
                place_style_attr(
                    buf,
                    intern,
                    keys,
                    id,
                    metrics.col_left(col)
                        + ((DRILL_MARGIN_PX + levels * INDENT_PX_PER_LEVEL) * zoom).round() as i32,
                    metrics.row_top(row) + (h - box_px).max(0) / 2,
                    box_px,
                    box_px,
                );
            }
        }
    }
}

/// Whether the field whose button stands on a cell hides some of its items.
fn is_filtered(pivot: &PivotTable, row: u32, col: u32) -> bool {
    let Ok(def) = &pivot.def else {
        return false;
    };
    let r = &def.report;
    let hides = |f: &usize| r.hidden.get(f).is_some_and(|h| !h.is_empty());
    if let Some(page) = pivot.page_area().filter(|a| row <= a.end.row) {
        return r
            .filters
            .get((row - page.start.row) as usize)
            .is_some_and(hides);
    }
    let at = (col.saturating_sub(pivot.location.start.col)) as usize;
    if col >= pivot.location.start.col + pivot.first_data_col {
        r.cols.iter().any(hides)
    } else if pivot.layout == crate::pivot::PivotLayout::Compact {
        r.rows.iter().any(hides)
    } else {
        r.rows.get(at).is_some_and(hides)
    }
}

/// Rows and columns a pivot's decorations can fall in: the body plus the report-filter block.
fn bounds(pivot: &PivotTable) -> (u32, u32, u32, u32) {
    let body = &pivot.location;
    let (mut r0, mut r1) = (body.start.row, body.end.row);
    let (mut c0, mut c1) = (body.start.col, body.end.col);
    if let Some(page) = pivot.page_area() {
        r0 = r0.min(page.start.row);
        r1 = r1.max(page.end.row);
        c0 = c0.min(page.start.col);
        c1 = c1.max(page.end.col);
    }
    (r0, r1, c0, c1)
}
