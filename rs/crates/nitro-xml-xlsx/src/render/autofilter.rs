// SPDX-License-Identifier: MIT
//! Paint AutoFilter dropdown arrows on the header row of an active AutoFilter range (#577).

use nitro_xml_render::command_buffer::CommandBuffer;

use crate::address::column_label;
use crate::intern::StringIntern;
use crate::model::ActiveWorksheet;
use crate::render::geometry::header_sizes;
use crate::render::grid::{OVERLAY_ID, OVERLAY_TOP_ID};
use crate::render::paint_encode::{place_style_attr, set_attr_v, ChromeKeys};
use crate::render::viewport::visible_cells_for_host;
use crate::render::GridPaintViewport;
use crate::view::metrics::GridMetrics;

const AF_ARROW_BASE: u32 = 500_000;
const MAX_AF_ARROWS: u32 = 10_000;

pub fn paint<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &ChromeKeys,
    sheet: &ActiveWorksheet,
    metrics: &GridMetrics,
    viewport: &GridPaintViewport,
) {
    let Some(af) = &sheet.auto_filter else {
        return;
    };
    let header_row = af.range.start.row;
    let row_h = metrics.row_height(header_row);
    if row_h <= 0 {
        return;
    }
    let sizes = header_sizes(sheet, metrics, metrics.last_row);
    let vis = visible_cells_for_host(metrics, viewport, sizes.w, sizes.h);
    let in_top = header_row < viewport.frozen_rows;
    let row_visible = if in_top {
        vis.frozen_rows.contains(&header_row)
    } else {
        vis.rows.contains(&header_row)
    };
    if !row_visible {
        return;
    }

    let parent = if in_top { OVERLAY_TOP_ID } else { OVERLAY_ID };
    let button = intern.intern("button");
    let type_key = intern.intern("type");
    let type_val = intern.intern("button");
    let class_plain = intern.intern("xg-dd xg-af");
    let class_filtered = intern.intern("xg-dd xg-af xg-af-on");
    let tabindex_key = intern.intern("tabindex");
    let tabindex_val = intern.intern("-1");
    let haspopup_key = intern.intern("aria-haspopup");
    let haspopup_val = intern.intern("dialog");
    let expanded_key = intern.intern("aria-expanded");
    let expanded_val = intern.intern("false");
    let col_key = intern.intern("data-af-col");
    let testid_key = intern.intern("data-testid");

    let row_top = metrics.row_top(header_row);
    let btn_h = 17.min(row_h);
    let top = row_top + row_h - btn_h - 1;

    for col in vis.frozen_cols.iter().chain(vis.cols.iter()).copied() {
        if col < af.range.start.col || col > af.range.end.col {
            continue;
        }
        let col_id = col - af.range.start.col;
        if col_id >= MAX_AF_ARROWS {
            continue;
        }
        if af.filter_columns.iter().any(|fc| {
            fc.col_id == col_id && (fc.hidden_button == Some(true) || fc.show_button == Some(false))
        }) {
            continue;
        }
        let col_w = metrics.col_width(col);
        if col_w <= 0 {
            continue;
        }
        let btn_w = 17.min(col_w);
        let left = metrics.col_left(col) + col_w - btn_w - 1;
        let filtered = af.filter_columns.iter().any(|fc| {
            fc.col_id == col_id
                && (fc.filters.is_some() || fc.custom.is_some() || fc.raw_xml.is_some())
        });

        let id = AF_ARROW_BASE + col_id;
        buf.create_element(id, button, parent);
        buf.set_attr(id, type_key, type_val);
        buf.set_attr(
            id,
            keys.class,
            if filtered {
                class_filtered
            } else {
                class_plain
            },
        );
        buf.set_attr(id, tabindex_key, tabindex_val);
        buf.set_attr(id, haspopup_key, haspopup_val);
        buf.set_attr(id, expanded_key, expanded_val);
        set_attr_v(buf, intern, id, col_key, &col_id.to_string());
        set_attr_v(
            buf,
            intern,
            id,
            testid_key,
            &format!("autofilter-arrow-{col_id}"),
        );
        set_attr_v(
            buf,
            intern,
            id,
            keys.aria_label,
            &format!(
                "Filter column {}{}. Alt+Down opens the filter menu.",
                column_label(col),
                if filtered { ", filtered" } else { "" }
            ),
        );
        place_style_attr(buf, intern, keys, id, left, top, btn_w, btn_h);
    }
}
