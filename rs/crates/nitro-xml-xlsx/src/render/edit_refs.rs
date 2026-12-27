// SPDX-License-Identifier: MIT
//! Range colours while a formula is edited: the references in the in-cell text take their colour,
//! and the cells they name get an outline in the same colour on the grid (Excel's colour-coded
//! ranges).

use nitro_xml_render::command_buffer::CommandBuffer;

use crate::editor::formula_refs::{paren_pair, runs, Band, RefToken, PALETTE};
use crate::intern::StringIntern;
use crate::render::grid::{OVERLAY_CORNER_ID, OVERLAY_ID, OVERLAY_LEFT_ID, OVERLAY_TOP_ID};
use crate::render::paint_encode::{intern_px, set_attr_v, set_style_v};
use crate::render::{EditOverlay, GridPaintViewport};

/// Ids of the coloured text runs: the text left of the caret, then the text right of it.
pub(super) const RUN_BASE: u32 = 71_000;
/// Offset of the second group of runs.
pub(super) const RUN_AFTER: u32 = 200;
const BOX_BASE: u32 = 72_000;

/// Put `edit.text[lo..hi]` into `parent`: one coloured span per piece when the formula has
/// references, otherwise the plain text, exactly as before references were coloured.
pub(super) fn paint_text<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    edit: &EditOverlay,
    parent: u32,
    (lo, hi): (usize, usize),
    first_id: u32,
) {
    let pair = paren_pair(&edit.text, edit.caret);
    let len = edit.text.len();
    let mut selected = (edit.anchor.min(edit.caret), edit.anchor.max(edit.caret));
    if selected.1 > len || !edit.text.is_char_boundary(selected.0) {
        selected = (len, len);
    }
    let cut = |at: usize| at > lo && at < hi;
    let touched = selected.0 < hi && selected.1 > lo;
    if edit.tokens.is_empty() && pair.is_none() && !touched {
        buf.set_text(parent, intern.intern(&edit.text[lo..hi]));
        return;
    }
    let (span, color, background, class, font_weight) = (
        intern.intern("span"),
        intern.intern("color"),
        intern.intern("background"),
        intern.intern("class"),
        intern.intern("fontWeight"),
    );
    let mut id = first_id;
    for run in runs(&edit.text, &edit.tokens, pair, lo, hi) {
        // The ends of the selection cut a run in two.
        let mut ends: Vec<usize> = [selected.0, selected.1]
            .into_iter()
            .filter(|at| cut(*at) && *at > run.start && *at < run.end)
            .collect();
        ends.push(run.end);
        let mut start = run.start;
        for end in ends {
            buf.create_element(id, span, parent);
            buf.set_text(id, intern.intern(&edit.text[start..end]));
            if let Some(c) = run.colour {
                set_attr_v(buf, intern, id, class, "xg-edit-ref");
                set_style_v(buf, intern, id, color, PALETTE[usize::from(c)]);
            }
            if run.bold {
                set_style_v(buf, intern, id, font_weight, "700");
            }
            if start >= selected.0 && end <= selected.1 {
                set_attr_v(buf, intern, id, class, "xg-edit-marked");
                set_style_v(buf, intern, id, background, "Highlight");
                set_style_v(buf, intern, id, color, "HighlightText");
            }
            id += 1;
            start = end;
        }
    }
}

/// How far past the visible edge a whole-column or whole-row outline runs, so its far border
/// falls outside the pane and only the long sides show.
const BAND_OVERSHOOT: i32 = 8;

/// `(x, y, width, height)` of a reference's outline in grid pixels. A whole column or row
/// stops just past the visible edge instead of running a million rows (or 16k columns) out.
pub(super) fn ref_rect(
    metrics: &crate::view::metrics::GridMetrics,
    viewport: &GridPaintViewport,
    token: &RefToken,
) -> (i32, i32, i32, i32) {
    let x = metrics.col_left(token.range.start.col);
    let y = metrics.row_top(token.range.start.row);
    let mut right = metrics.col_left(token.range.end.col + 1);
    let mut bottom = metrics.row_top(token.range.end.row + 1);
    match token.band {
        Band::Cells => {}
        Band::Columns => {
            bottom = bottom.min(viewport.scroll_y.max(0) + viewport.height + BAND_OVERSHOOT);
        }
        Band::Rows => {
            right = right.min(viewport.scroll_x.max(0) + viewport.width + BAND_OVERSHOOT);
        }
    }
    (x, y, right - x, bottom - y)
}

/// Outline every cell reference of the formula in its colour, in each visible pane.
pub(super) fn paint_boxes<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    metrics: &crate::view::metrics::GridMetrics,
    viewport: &GridPaintViewport,
    edit: &EditOverlay,
) {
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
    let div = intern.intern("div");
    let key = |intern: &mut I, name: &str| intern.intern(name);
    let (class, position, left, top, width, height) = (
        key(intern, "class"),
        key(intern, "position"),
        key(intern, "left"),
        key(intern, "top"),
        key(intern, "width"),
        key(intern, "height"),
    );
    let (border, box_sizing, pointer_events, z_index) = (
        key(intern, "border"),
        key(intern, "boxSizing"),
        key(intern, "pointerEvents"),
        key(intern, "zIndex"),
    );
    for (qi, parent) in parents.into_iter().enumerate() {
        // References on another sheet are coloured in the text but have nothing to outline here.
        for (n, token) in edit.tokens.iter().filter(|t| !t.qualified).enumerate() {
            let id = BOX_BASE + (qi as u32) * 100 + n as u32;
            let (x, y, w, h) = ref_rect(metrics, viewport, token);
            buf.create_element(id, div, parent);
            set_attr_v(buf, intern, id, class, "xg-ref");
            set_style_v(buf, intern, id, position, "absolute");
            buf.set_style(id, left, intern_px(intern, x));
            buf.set_style(id, top, intern_px(intern, y));
            buf.set_style(id, width, intern_px(intern, w));
            buf.set_style(id, height, intern_px(intern, h));
            let outline = format!("2px solid {}", PALETTE[usize::from(token.colour)]);
            set_style_v(buf, intern, id, border, &outline);
            set_style_v(buf, intern, id, box_sizing, "border-box");
            set_style_v(buf, intern, id, pointer_events, "none");
            set_style_v(buf, intern, id, z_index, "5");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::formula_refs::ref_tokens;
    use crate::model::{ActiveWorksheet, SheetState};
    use crate::sheet_props::default_sheet_view;
    use crate::view::metrics::{create_grid_metrics, GridMetricsOptions};

    fn sheet() -> ActiveWorksheet {
        ActiveWorksheet {
            name: "t".into(),
            sheet_id: 1,
            state: SheetState::Visible,
            part_name: None,
            default_row_height: 15.0,
            default_col_width: None,
            format: None,
            view: default_sheet_view(),
            columns: vec![],
            merges: vec![],
            row_info: Default::default(),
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
    fn catches_whole_column_outline_running_a_million_rows_or_missing_its_band() {
        // Catches: a whole-column or whole-row outline sized to the full sheet (a million rows tall) instead of the visible area.
        let metrics = create_grid_metrics(&sheet(), GridMetricsOptions::default());
        let viewport = GridPaintViewport {
            scroll_x: 100,
            scroll_y: 3000,
            width: 800,
            height: 600,
            frozen_rows: 0,
            frozen_cols: 0,
            zoom_pct: None,
            gridlines: None,
            headings: None,
            hide_pivots: false,
        };
        let text = "=SUM(B:C,3:4,D5)";
        let t = ref_tokens(text);
        let (x, y, w, h) = ref_rect(&metrics, &viewport, &t[0]);
        assert_eq!((x, y), (metrics.col_left(1), 0), "starts at the sheet top");
        assert_eq!(
            w,
            metrics.col_left(3) - metrics.col_left(1),
            "two columns wide"
        );
        assert_eq!(
            h,
            3000 + 600 + BAND_OVERSHOOT,
            "clipped past the visible bottom"
        );
        let (x, y, w, h) = ref_rect(&metrics, &viewport, &t[1]);
        assert_eq!((x, y), (0, metrics.row_top(2)), "starts at the sheet left");
        assert_eq!(w, 100 + 800 + BAND_OVERSHOOT);
        assert_eq!(h, metrics.row_top(4) - metrics.row_top(2), "two rows tall");
        let (_, _, w, h) = ref_rect(&metrics, &viewport, &t[2]);
        assert_eq!(
            (w, h),
            (metrics.col_width(3), metrics.row_height(4)),
            "a cell keeps its own size"
        );
    }
}
