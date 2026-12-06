// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/xlsx/grid/grid-view.ts (frame/quadrant shell)
// and grid-a11y.ts (role/aria counts + live region); changes listed in PROVENANCE.md.

use nitro_xml_render::command_buffer::CommandBuffer;

use crate::address::{MAX_COL, MAX_ROW};
use crate::intern::StringIntern;
use crate::model::ActiveWorksheet;
use crate::render::geometry::header_sizes;
use crate::render::paint_encode::{
    intern_translate3d, place_style_attr, set_attr_v, set_style_v, ChromeKeys,
};
use crate::render::GridPaintViewport;
use crate::view::metrics::GridMetrics;

/// Root node every painter attaches under.
pub const ROOT_ID: u32 = 1;
/// Polite live region for selection announcements (upstream `grid-a11y.ts`).
pub const LIVE_ID: u32 = 3;
/// Main (unfrozen) quadrant box — clipped at the header inset.
pub const Q_MAIN_ID: u32 = 10;
/// Scroll plane (`translate3d(-scroll)`) hosting lines/cells/overlay.
pub const PLANE_ID: u32 = 11;
pub const LINES_ID: u32 = 12;
pub const CELLS_ID: u32 = 13;
pub const OVERLAY_ID: u32 = 14;
/// Drawings layer on the main plane (upstream `xg-drawings`).
pub const DRAWINGS_ID: u32 = 17;
const FREEZE_H_ID: u32 = 15;
const FREEZE_V_ID: u32 = 16;
/// Frozen-rows quadrant (`xg-q-top`) and its plane/layers (upstream grid-view.ts).
pub const Q_TOP_ID: u32 = 20;
pub const LINES_TOP_ID: u32 = 22;
pub const CELLS_TOP_ID: u32 = 23;
pub const OVERLAY_TOP_ID: u32 = 24;

/// Frozen-columns quadrant (`xg-q-left`) and the frozen-corner quadrant (`xg-q-corner`).
pub const Q_LEFT_ID: u32 = 30;
pub const Q_CORNER_ID: u32 = 40;
pub const LINES_LEFT_ID: u32 = 32;
pub const CELLS_LEFT_ID: u32 = 33;
pub const OVERLAY_LEFT_ID: u32 = 34;
pub const LINES_CORNER_ID: u32 = 42;
pub const CELLS_CORNER_ID: u32 = 43;
pub const OVERLAY_CORNER_ID: u32 = 44;

/// Select the pane containing a cell (upstream grid-view.ts quadrant sets).
pub fn cell_layer(viewport: &GridPaintViewport, row: u32, col: u32) -> u32 {
    match (row < viewport.frozen_rows, col < viewport.frozen_cols) {
        (true, true) => CELLS_CORNER_ID,
        (true, false) => CELLS_TOP_ID,
        (false, true) => CELLS_LEFT_ID,
        (false, false) => CELLS_ID,
    }
}

/// `xg-root` and the four clipped quadrant planes (upstream grid-view.ts).
pub fn paint_frame<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &ChromeKeys,
    sheet: &ActiveWorksheet,
    viewport: &GridPaintViewport,
    metrics: &GridMetrics,
) {
    let div = intern.intern("div");
    buf.create_element(ROOT_ID, div, 0);
    buf.set_attr(ROOT_ID, keys.class, intern.intern("xg-root"));
    // Upstream grid-view.ts + grid-a11y.ts (#42).
    buf.set_attr(ROOT_ID, keys.role, intern.intern("grid"));
    buf.set_attr(ROOT_ID, keys.part, intern.intern("grid"));
    set_attr_v(
        buf,
        intern,
        ROOT_ID,
        keys.aria_rowcount,
        &(MAX_ROW + 1).to_string(),
    );
    set_attr_v(
        buf,
        intern,
        ROOT_ID,
        keys.aria_colcount,
        &(MAX_COL + 1).to_string(),
    );
    buf.set_attr(ROOT_ID, keys.aria_multiselectable, intern.intern("true"));
    buf.set_attr(ROOT_ID, keys.aria_label, intern.intern("Spreadsheet grid"));
    if sheet.auto_filter.is_some() {
        let af_key = intern.intern("data-af");
        let one = intern.intern("1");
        buf.set_attr(ROOT_ID, af_key, one);
        // "N of M records found" for the status bar, present only while a column filter is on.
        if let Some((found, total)) = crate::edit::filter::record_counts(sheet) {
            let filtered_key = intern.intern("data-af-filtered");
            buf.set_attr(ROOT_ID, filtered_key, one);
            let found_key = intern.intern("data-af-found");
            let text = intern.intern(&format!("{found} of {total} records found"));
            buf.set_attr(ROOT_ID, found_key, text);
        }
    }
    for (prop, val) in [
        (keys.position, "relative"),
        (keys.width, "100%"),
        (keys.height, "100%"),
        (keys.overflow, "hidden"),
        (keys.outline, "none"),
        (keys.contain, "strict"),
        (keys.user_select, "none"),
        (keys.webkit_user_select, "none"),
        // Upstream shell.css :host `font: 13px/1.35` — unitless LH inherits into .xg-hd.
        (keys.font_size, "13px"),
        (keys.line_height, "1.35"),
        (keys.font_family, r#""Segoe UI", Arial, sans-serif"#),
    ] {
        set_style_v(buf, intern, ROOT_ID, prop, val);
    }

    // Polite status region; selection text is filled by the editor surface (E-text).
    buf.create_element(LIVE_ID, div, ROOT_ID);
    buf.set_attr(LIVE_ID, keys.class, intern.intern("xg-live"));
    buf.set_attr(LIVE_ID, keys.role, intern.intern("status"));
    buf.set_attr(LIVE_ID, keys.aria_live, intern.intern("polite"));

    let sizes = header_sizes(sheet, metrics, metrics.last_row);
    let cells_w = (viewport.width - sizes.w).max(0);
    let cells_h = (viewport.height - sizes.h).max(0);
    let frozen_h = metrics.row_top(viewport.frozen_rows).min(cells_h);
    let frozen_w = metrics.col_left(viewport.frozen_cols).min(cells_w);
    let origin_x = metrics.col_left(viewport.frozen_cols) + viewport.scroll_x;
    let origin_y = metrics.row_top(viewport.frozen_rows) + viewport.scroll_y;
    // Same boxes and plane origins as GridGeometry.box/origin in upstream.
    for (base, class, x, y, w, h, ox, oy) in [
        (
            Q_MAIN_ID,
            "xg-q xg-q-main",
            sizes.w + frozen_w,
            sizes.h + frozen_h,
            cells_w - frozen_w,
            cells_h - frozen_h,
            origin_x,
            origin_y,
        ),
        (
            Q_TOP_ID,
            "xg-q xg-q-top",
            sizes.w + frozen_w,
            sizes.h,
            cells_w - frozen_w,
            frozen_h,
            origin_x,
            0,
        ),
        (
            Q_LEFT_ID,
            "xg-q xg-q-left",
            sizes.w,
            sizes.h + frozen_h,
            frozen_w,
            cells_h - frozen_h,
            0,
            origin_y,
        ),
        (
            Q_CORNER_ID,
            "xg-q xg-q-corner",
            sizes.w,
            sizes.h,
            frozen_w,
            frozen_h,
            0,
            0,
        ),
    ] {
        // A quadrant exists whenever its band is frozen, even squeezed to nothing by a tiny window:
        // the painters parent cells and selection to it by index.
        let present = match base {
            Q_TOP_ID => viewport.frozen_rows > 0,
            Q_LEFT_ID => viewport.frozen_cols > 0,
            Q_CORNER_ID => viewport.frozen_rows > 0 && viewport.frozen_cols > 0,
            _ => true,
        };
        if !present {
            continue;
        }
        buf.create_element(base, div, ROOT_ID);
        buf.set_attr(base, keys.class, intern.intern(class));
        place_style_attr(buf, intern, keys, base, x, y, w.max(0), h.max(0));
        buf.create_element(base + 1, div, base);
        buf.set_attr(base + 1, keys.class, intern.intern("xg-plane"));
        buf.set_style(
            base + 1,
            keys.transform,
            intern_translate3d(intern, -ox, -oy),
        );
        for (offset, class) in [(2, "xg-lines"), (3, "xg-cells"), (4, "xg-overlay")] {
            buf.create_element(base + offset, div, base + 1);
            buf.set_attr(base + offset, keys.class, intern.intern(class));
        }
    }
    let class_freeze_h = intern.intern("xg-freeze-h");
    let class_freeze_v = intern.intern("xg-freeze-v");

    // pane-chrome.ts freeze dividers (view space, not plane).
    if viewport.frozen_rows > 0 {
        let frozen_h_full = metrics.row_top(viewport.frozen_rows);
        buf.create_element(FREEZE_H_ID, div, ROOT_ID);
        buf.set_attr(FREEZE_H_ID, keys.class, class_freeze_h);
        place_style_attr(
            buf,
            intern,
            keys,
            FREEZE_H_ID,
            0,
            sizes.h + frozen_h_full - 1,
            viewport.width,
            1,
        );
    }
    if viewport.frozen_cols > 0 {
        let frozen_w = metrics.col_left(viewport.frozen_cols);
        buf.create_element(FREEZE_V_ID, div, ROOT_ID);
        buf.set_attr(FREEZE_V_ID, keys.class, class_freeze_v);
        place_style_attr(
            buf,
            intern,
            keys,
            FREEZE_V_ID,
            sizes.w + frozen_w - 1,
            0,
            1,
            viewport.height,
        );
    }
}
