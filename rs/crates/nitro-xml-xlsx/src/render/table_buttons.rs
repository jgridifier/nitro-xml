// SPDX-License-Identifier: MIT
//! The filter buttons of a table's header row (a table with an `<autoFilter>` and a header row).
//! Drawn only, like the PivotTable buttons: the table's filter menu is a later slice, so the
//! buttons take no pointer events and cannot be focused.

use nitro_xml_render::command_buffer::CommandBuffer;

use crate::address::column_label;
use crate::intern::StringIntern;
use crate::model::ActiveWorksheet;
use crate::render::geometry::header_sizes;
use crate::render::grid::{OVERLAY_CORNER_ID, OVERLAY_ID, OVERLAY_LEFT_ID, OVERLAY_TOP_ID};
use crate::render::paint_encode::{place_style_attr, set_attr_v, ChromeKeys};
use crate::render::viewport::visible_cells_for_host;
use crate::render::GridPaintViewport;
use crate::table::live_tables;
use crate::view::metrics::GridMetrics;

const TABLE_BUTTON_BASE: u32 = 900_000;
/// Per-frame cap on drawn buttons.
const MAX_BUTTONS: u32 = 10_000;

fn overlay_layer(viewport: &GridPaintViewport, row: u32, col: u32) -> u32 {
    match (row < viewport.frozen_rows, col < viewport.frozen_cols) {
        (true, true) => OVERLAY_CORNER_ID,
        (true, false) => OVERLAY_TOP_ID,
        (false, true) => OVERLAY_LEFT_ID,
        (false, false) => OVERLAY_ID,
    }
}

pub fn paint<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &ChromeKeys,
    sheet: &ActiveWorksheet,
    metrics: &GridMetrics,
    viewport: &GridPaintViewport,
) {
    if sheet.tables.is_empty() || viewport.hide_pivots {
        return;
    }
    let sizes = header_sizes(sheet, metrics, metrics.last_row);
    let vis = visible_cells_for_host(metrics, viewport, sizes.w, sizes.h);
    let span = intern.intern("span");
    let class_btn = intern.intern("xg-dd xg-tb");
    let hidden_key = intern.intern("aria-hidden");
    let hidden_val = intern.intern("true");
    let testid_key = intern.intern("data-testid");
    let table_key = intern.intern("data-table");
    let mut drawn = 0u32;
    for table in live_tables(sheet).filter(|t| t.auto_filter && t.header_row) {
        let row = table.range.start.row;
        let row_h = metrics.row_height(row);
        if row_h <= 0 {
            continue;
        }
        if !vis.frozen_rows.contains(&row) && !vis.rows.contains(&row) {
            continue;
        }
        for col in vis.frozen_cols.iter().chain(vis.cols.iter()).copied() {
            if col < table.range.start.col || col > table.range.end.col {
                continue;
            }
            let col_w = metrics.col_width(col);
            if col_w <= 0 {
                continue;
            }
            if drawn >= MAX_BUTTONS {
                return;
            }
            let id = TABLE_BUTTON_BASE + drawn;
            drawn += 1;
            let (btn_w, btn_h) = (17.min(col_w), 17.min(row_h));
            buf.create_element(id, span, overlay_layer(viewport, row, col));
            buf.set_attr(id, keys.class, class_btn);
            buf.set_attr(id, hidden_key, hidden_val);
            set_attr_v(buf, intern, id, table_key, &table.display_name);
            set_attr_v(
                buf,
                intern,
                id,
                testid_key,
                &format!("table-filter-button-{}{}", column_label(col), row + 1),
            );
            place_style_attr(
                buf,
                intern,
                keys,
                id,
                metrics.col_left(col) + col_w - btn_w - 1,
                metrics.row_top(row) + row_h - btn_h - 1,
                btn_w,
                btn_h,
            );
        }
    }
}
