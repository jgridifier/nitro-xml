// SPDX-License-Identifier: MIT
//! What a host's scrollbars need to know about a frame (`data-scroll` on the grid root): where it is scrolled to, how
//! far the sheet goes and what one row or column of scrolling is.

use nitro_xml_render::command_buffer::CommandBuffer;

use super::{geometry::header_sizes, grid, GridPaintViewport};
use crate::intern::StringIntern;
use crate::model::ActiveWorksheet;
use crate::view::metrics::GridMetrics;

/// `x y width height left top col row right left down up`, whole pixels at the frame's zoom. `width` and `height` are the
/// scrolling part of the used area (without frozen panes), `left` and `top` where that part starts on screen, `col` and
/// `row` its first ones on show (0-based), and the last four how far one column or row further that way is.
pub(super) fn scroll_state(
    sheet: &ActiveWorksheet,
    metrics: &GridMetrics,
    viewport: &GridPaintViewport,
) -> String {
    let (mut end_row, mut end_col) = (metrics.used_row, metrics.used_col);
    // A chart below the data is part of the sheet too.
    for d in &sheet.drawings {
        let a = d.anchor();
        let to = a.to.as_ref().unwrap_or(&a.from);
        end_row = end_row.max(to.row);
        end_col = end_col.max(to.col);
    }
    let frozen_w = metrics.col_left(viewport.frozen_cols);
    let frozen_h = metrics.row_top(viewport.frozen_rows);
    let (x, y) = (viewport.scroll_x.max(0), viewport.scroll_y.max(0));
    let col = metrics.col_at(frozen_w + x);
    let row = metrics.row_at(frozen_h + y);
    let sizes = header_sizes(sheet, metrics, metrics.last_row);
    // Back to the start of a row that is cut off, else a whole one; never past the first.
    let back = |at: i32, start: i32, before: i32| if at > start { at - start } else { at - before };
    let (col_left, row_top) = (metrics.col_left(col), metrics.row_top(row));
    let left = back(
        frozen_w + x,
        col_left,
        metrics.col_left(metrics.col_at((col_left - 1).max(0))),
    );
    let up = back(
        frozen_h + y,
        row_top,
        metrics.row_top(metrics.row_at((row_top - 1).max(0))),
    );
    [
        x,
        y,
        (metrics.col_left(end_col + 1) - frozen_w).max(0),
        (metrics.row_top(end_row + 1) - frozen_h).max(0),
        sizes.w + frozen_w,
        sizes.h + frozen_h,
        col as i32,
        row as i32,
        col_left + metrics.col_width(col) - frozen_w - x,
        left.clamp(0, x),
        row_top + metrics.row_height(row) - frozen_h - y,
        up.clamp(0, y),
    ]
    .map(|n| n.to_string())
    .join(" ")
}

pub(super) fn paint<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    sheet: &ActiveWorksheet,
    metrics: &GridMetrics,
    viewport: &GridPaintViewport,
) {
    let key = intern.intern("data-scroll");
    let value = intern.intern(&scroll_state(sheet, metrics, viewport));
    buf.set_attr(grid::ROOT_ID, key, value);
}
