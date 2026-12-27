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
const SHADE_BASE: u32 = 6_100;
/// Fill handle square, centred on the selection's bottom-right corner.
pub const FILL_HANDLE_PX: i32 = 7;

type Rect = (i32, i32, i32, i32);
type ShadeBox = (Rect, Option<String>);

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

/// Plane-relative box without outline padding (`rectOf` in upstream `selection-layer.ts`).
fn raw_range_box(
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
    (x, y, w, h)
}

/// Plane-relative box clipped to the painted extent (upstream `rectOf` / maxRow / maxCol).
fn range_box(
    metrics: &GridMetrics,
    range: &CellRange,
    max_row: u32,
    max_col: u32,
) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = raw_range_box(metrics, range, max_row, max_col);
    (x - 1, y - 1, w + 1, h + 1)
}

/// `clip-path` polygon cutting the active cell out of a shaded selection range.
fn cutout_clip_path(outer: (i32, i32, i32, i32), inner: (i32, i32, i32, i32)) -> Option<String> {
    let (ox, oy, ow, oh) = outer;
    let (ix, iy, iw, ih) = inner;
    if ow <= 0 || oh <= 0 {
        return None;
    }
    let x1 = ix - ox;
    let y1 = iy - oy;
    let x2 = x1 + iw;
    let y2 = y1 + ih;
    if x2 <= 0 || y2 <= 0 || x1 >= ow || y1 >= oh {
        return None;
    }
    Some(format!(
        "polygon(evenodd, 0 0, {ow}px 0, {ow}px {oh}px, 0 {oh}px, 0 0, {x1}px {y1}px, {x2}px {y1}px, {x2}px {y2}px, {x1}px {y2}px, {x1}px {y1}px)"
    ))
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

    let shade_class = intern.intern("xg-shade");
    let outline_class = intern.intern("xg-outline");
    let active_class = intern.intern("xg-active");
    let handle_class = intern.intern("xg-handle");
    let preview_class = intern.intern("xg-fill-preview");
    let multi_cell =
        selection.ranges.len() > 1 || selection.ranges.first().is_none_or(|r| !is_single_cell(r));
    let active_raw = raw_range_box(metrics, &active_range, max_row, max_col);
    let shade_boxes: Vec<ShadeBox> = if multi_cell {
        selection
            .ranges
            .iter()
            .take(500)
            .filter_map(|range| {
                let outer = raw_range_box(metrics, range, max_row, max_col);
                if outer.2 <= 0 || outer.3 <= 0 {
                    return None;
                }
                let covers_all = active_raw.0 <= outer.0
                    && active_raw.1 <= outer.1
                    && active_raw.0 + active_raw.2 >= outer.0 + outer.2
                    && active_raw.1 + active_raw.3 >= outer.1 + outer.3;
                if covers_all {
                    return None;
                }
                Some((outer, cutout_clip_path(outer, active_raw)))
            })
            .collect()
    } else {
        Vec::new()
    };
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
        let shade_off = (qi as u32) * 500;
        for (si, ((left, top, w, h), clip)) in shade_boxes.iter().enumerate() {
            let sid = SHADE_BASE + shade_off + si as u32;
            place_box(
                buf,
                intern,
                keys,
                sid,
                parent,
                shade_class,
                *left,
                *top,
                *w,
                *h,
            );
            if let Some(clip) = clip {
                buf.set_style(sid, keys.clip_path, intern.intern(clip));
            }
        }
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CellAddress, SheetSelection, SheetState};
    use crate::sheet_props::default_sheet_view;
    use crate::view::metrics::{create_grid_metrics, GridMetricsOptions};
    use std::collections::BTreeMap;

    fn sheet_with_selection(sel: Option<SheetSelection>) -> ActiveWorksheet {
        let mut view = default_sheet_view();
        view.selection = sel;
        ActiveWorksheet {
            name: "t".into(),
            sheet_id: 1,
            state: SheetState::Visible,
            part_name: None,
            default_row_height: 15.0,
            default_col_width: None,
            format: None,
            view,
            columns: vec![],
            merges: vec![],
            row_info: BTreeMap::new(),
            cell_store: None,
            cells: vec![],
            cell_pos: Default::default(),
            data_validations: vec![],
            notes: vec![],
            hyperlinks: vec![],
            ext_lst: vec![],
            sparkline_groups: vec![],
            drawings: Vec::new(),
            conditional_formats: Vec::new(),
            auto_filter: None,
            pivot_tables: Vec::new(),
            tables: Vec::new(),
            data_tables: Vec::new(),
            dimension: None,
            fitted: Default::default(),
            ignored_errors: Vec::new(),
            page_layout: Default::default(),
        }
    }

    #[test]
    fn catches_multi_cell_selection_missing_shade_cutout() {
        // Catches: multi-cell selection painting only outline/active without `.xg-shade` + active-cell clip-path cutout.
        let sheet = sheet_with_selection(Some(SheetSelection {
            active: CellAddress { row: 1, col: 1 },
            anchor: CellAddress { row: 1, col: 1 },
            ranges: vec![CellRange {
                start: CellAddress { row: 1, col: 1 },
                end: CellAddress { row: 3, col: 3 },
            }],
        }));
        let metrics = create_grid_metrics(&sheet, GridMetricsOptions::default());
        let vp = GridPaintViewport {
            scroll_x: 0,
            scroll_y: 0,
            width: 800,
            height: 600,
            frozen_rows: 0,
            frozen_cols: 0,
            zoom_pct: None,
            gridlines: None,
            headings: None,
            hide_pivots: false,
        };
        let mut buf = CommandBuffer::new();
        let mut strings: Vec<String> = Vec::new();
        let mut intern = |s: &str| {
            if let Some(pos) = strings.iter().position(|x| x == s) {
                return pos as u32;
            }
            strings.push(s.to_owned());
            (strings.len() - 1) as u32
        };
        let keys = ChromeKeys::new(&mut intern);
        paint(
            &mut buf,
            &mut intern,
            &keys,
            &sheet,
            &metrics,
            &vp,
            &EditorPaintHints::default(),
        );
        assert!(strings.iter().any(|s| s == "xg-shade"));
        assert!(strings.iter().any(|s| s.starts_with("polygon(evenodd,")));
    }
}
