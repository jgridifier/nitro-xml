// SPDX-License-Identifier: MIT
//! Range colours while a formula is edited: the references in the in-cell text take their colour,
//! and the cells they name get an outline in the same colour on the grid (Excel's colour-coded
//! ranges).

use nitro_xml_render::command_buffer::CommandBuffer;

use crate::editor::formula_refs::{runs, PALETTE};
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
    if edit.tokens.is_empty() {
        buf.set_text(parent, intern.intern(&edit.text[lo..hi]));
        return;
    }
    let (span, color, class) = (
        intern.intern("span"),
        intern.intern("color"),
        intern.intern("class"),
    );
    for (n, (a, b, colour)) in runs(&edit.text, &edit.tokens, lo, hi)
        .into_iter()
        .enumerate()
    {
        let id = first_id + n as u32;
        buf.create_element(id, span, parent);
        buf.set_text(id, intern.intern(&edit.text[a..b]));
        if let Some(c) = colour {
            set_attr_v(buf, intern, id, class, "xg-edit-ref");
            set_style_v(buf, intern, id, color, PALETTE[usize::from(c)]);
        }
    }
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
            let x = metrics.col_left(token.range.start.col);
            let y = metrics.row_top(token.range.start.row);
            let w = metrics.col_left(token.range.end.col + 1) - x;
            let h = metrics.row_top(token.range.end.row + 1) - y;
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
