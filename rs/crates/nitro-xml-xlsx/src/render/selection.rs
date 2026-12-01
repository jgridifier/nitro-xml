// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/xlsx/grid/selection-layer.ts; changes listed in PROVENANCE.md.

use nitro_xml_render::command_buffer::CommandBuffer;

use crate::intern::StringIntern;
use crate::model::{ActiveWorksheet, CellRange};
use crate::render::geometry::header_sizes;
use crate::render::grid::{OVERLAY_CORNER_ID, OVERLAY_ID, OVERLAY_LEFT_ID, OVERLAY_TOP_ID};
use crate::render::paint_encode::{place_style_attr, ChromeKeys};
use crate::render::selection_ops::paint_selection;
use crate::render::viewport::visible_cells_for_host;
use crate::render::{EditorPaintHints, GridPaintViewport};
use crate::sheet_access::merge_at;
use crate::view::metrics::GridMetrics;

const OUTLINE_ID: u32 = 6_000;
const ACTIVE_ID: u32 = 6_001;
const HANDLE_ID: u32 = 6_002;
const PREVIEW_ID: u32 = 6_003;
/// Fill handle square, centred on the selection's bottom-right corner.
pub const FILL_HANDLE_PX: i32 = 7;

#[allow(clippy::too_many_arguments)] // mirrors upstream place(node, x, y, w, h) plus buf/intern/id/class
fn place_box<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &ChromeKeys,
    id: u32,
    parent: u32,
    class: u32,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
) {
    let div = intern.intern("div");
    // Plane-relative (upstream selection-layer.ts); `.xg-overlay` is under `.xg-plane`.
    buf.create_element(id, div, parent);
    buf.set_attr(id, keys.class, class);
    place_style_attr(buf, intern, keys, id, left, top, width, height);
}

/// Plane-relative box clipped to the painted extent (upstream `rectOf` / maxRow / maxCol).
fn range_box(
    metrics: &GridMetrics,
    range: &CellRange,
    max_row: u32,
    max_col: u32,
) -> (i32, i32, i32, i32) {
    let end_row = range.end.row.min(max_row);
    let end_col = range.end.col.min(max_col);
    let x = metrics.col_left(range.start.col);
    let y = metrics.row_top(range.start.row);
    let w = metrics.col_left(end_col + 1) - x;
    let h = metrics.row_top(end_row + 1) - y;
    (x - 1, y - 1, w + 1, h + 1)
}

fn is_single_cell(range: &CellRange) -> bool {
    range.start.row == range.end.row && range.start.col == range.end.col
}

pub fn paint<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &ChromeKeys,
    sheet: &ActiveWorksheet,
    metrics: &GridMetrics,
    viewport: &GridPaintViewport,
    hints: &EditorPaintHints,
) {
    let sizes = header_sizes(sheet, metrics, metrics.last_row);
    let vis = visible_cells_for_host(metrics, viewport, sizes.w, sizes.h);
    let max_row = vis
        .rows
        .last()
        .copied()
        .max(vis.frozen_rows.last().copied())
        .unwrap_or(0)
        .saturating_add(1);
    let max_col = vis
        .cols
        .last()
        .copied()
        .max(vis.frozen_cols.last().copied())
        .unwrap_or(0)
        .saturating_add(1);

    let selection = paint_selection(sheet);

    let active = selection.active;
    let active_range = merge_at(sheet, active.row, active.col)
        .cloned()
        .unwrap_or(CellRange {
            start: active,
            end: active,
        });

    // Upstream selection-layer.ts: outline wraps the sole selected range; when that range is a
    // single cell, the outline is the merge-sized active range. `.xg-active` is hidden for a
    // one-cell selection (even when the active cell is merged).
    let last = selection
        .ranges
        .last()
        .cloned()
        .unwrap_or(active_range.clone());
    let single = selection.ranges.len() == 1;
    let (outline_box, active_box) = if single {
        let outline = if is_single_cell(&last) {
            range_box(metrics, &active_range, max_row, max_col)
        } else {
            range_box(metrics, &last, max_row, max_col)
        };
        let active = if !is_single_cell(&last) {
            Some(range_box(metrics, &active_range, max_row, max_col))
        } else {
            None
        };
        (Some(outline), active)
    } else {
        (
            None,
            Some(range_box(metrics, &active_range, max_row, max_col)),
        )
    };

    let outline_class = intern.intern("xg-outline");
    let active_class = intern.intern("xg-active");
    let handle_class = intern.intern("xg-handle");
    let preview_class = intern.intern("xg-fill-preview");
    let preview_box = hints
        .fill_preview
        .as_ref()
        .map(|r| range_box(metrics, r, u32::MAX - 1, u32::MAX - 1));
    let handle_at = outline_box
        .filter(|_| hints.fill_handle && hints.fill_preview.is_none())
        .map(|(l, t, w, h)| {
            (
                l + w - FILL_HANDLE_PX / 2 - 1,
                t + h - FILL_HANDLE_PX / 2 - 1,
            )
        });

    // Upstream paints the overlay in every visible quadrant; each clips its part.
    let mut parents = vec![OVERLAY_ID];
    if viewport.frozen_rows > 0 {
        parents.push(OVERLAY_TOP_ID);
    }
    if viewport.frozen_cols > 0 {
        parents.push(OVERLAY_LEFT_ID);
        if viewport.frozen_rows > 0 {
            parents.push(OVERLAY_CORNER_ID);
        }
    }
    for (qi, parent) in parents.into_iter().enumerate() {
        let id_off = (qi as u32) * 10;
        if let Some((left, top, w, h)) = outline_box {
            place_box(
                buf,
                intern,
                keys,
                OUTLINE_ID + id_off,
                parent,
                outline_class,
                left,
                top,
                w,
                h,
            );
        }
        if let Some((left, top, w, h)) = preview_box {
            place_box(
                buf,
                intern,
                keys,
                PREVIEW_ID + id_off,
                parent,
                preview_class,
                left,
                top,
                w,
                h,
            );
        }
        if let Some((left, top)) = handle_at {
            place_box(
                buf,
                intern,
                keys,
                HANDLE_ID + id_off,
                parent,
                handle_class,
                left,
                top,
                FILL_HANDLE_PX,
                FILL_HANDLE_PX,
            );
        }
        if let Some((left, top, w, h)) = active_box {
            place_box(
                buf,
                intern,
                keys,
                ACTIVE_ID + id_off,
                parent,
                active_class,
                left,
                top,
                w,
                h,
            );
        }
    }
}
