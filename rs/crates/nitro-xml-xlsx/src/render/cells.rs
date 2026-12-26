// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/xlsx/grid/cell-layer.ts; changes listed in PROVENANCE.md.

use super::edit_look::{edit_look, EditLook, Edited};
use std::collections::HashSet;
use std::fmt::Write as _;

use nitro_xml_render::command_buffer::CommandBuffer;
use nitro_xml_render::measure::MeasureBatch;

use crate::cf::icon_body;
use crate::intern::StringIntern;
use crate::model::{ActiveWorksheet, WorkbookSlice};
use crate::render::geometry::{header_sizes, HeaderSizes};
use crate::render::grid::{cell_layer, OVERLAY_ID, ROOT_ID};
use crate::render::paint_encode::intern_px;
use crate::render::viewport::{paint_indices, visible_cells_for_host};
use crate::render::{EditorPaintHints, GridPaintViewport};
use crate::sheet_access::CellIndex;
use crate::view::cell_items::{build_items, BuildInput};
use crate::view::cell_paint::{
    align_items, diagonal_svg, edge_css, fill_paint, has_borders, justify, text_align,
    text_decoration, FontCssMemo,
};
use crate::view::text_measure::CanvasTextMeasure;
use crate::view::types::CellItem;

const CELL_BASE: u32 = 100;
const TEXT_BASE: u32 = 10_000;
const BORDER_BASE: u32 = 20_000;
const COMMENT_BASE: u32 = 30_000;
const ERROR_BASE: u32 = 40_000;
const ICON_BASE: u32 = 50_000;
const DATA_BAR_BASE: u32 = 55_000;
const DATA_BAR_AXIS_BASE: u32 = 56_000;
const SPARKLINE_BASE: u32 = 950_000;
const STALE_BASE: u32 = 60_000;
/// `role=row` wrappers (one per painted row per pane); `display: contents` keeps cell geometry plane-relative.
const ROW_BASE: u32 = 700_000;
const EDITOR_BOX: u32 = 70_000;
const EDITOR_BEFORE: u32 = 70_001;
const EDITOR_CARET: u32 = 70_002;
const EDITOR_AFTER: u32 = 70_003;
const EDITOR_LIST: u32 = 70_010;
const EDITOR_ITEM_BASE: u32 = 70_011;
const EDITOR_TIP: u32 = 70_100;
const EDITOR_TIP_PART_BASE: u32 = 70_101;

/// CSS / attr keys interned once per `paint()` frame (#30 encode cut).
struct PaintKeys {
    class: u32,
    style: u32,
    background_color: u32,
    background_image: u32,
    width: u32,
    height: u32,
    left: u32,
    right: u32,
    top: u32,
    bottom: u32,
    background: u32,
    border: u32,
    position: u32,
    border_left: u32,
    border_right: u32,
    border_top: u32,
    border_bottom: u32,
    color: u32,
    font: u32,
    text_decoration: u32,
    white_space: u32,
    transform: u32,
    vertical_align: u32,
    z_index: u32,
    data_stale: u32,
    title: u32,
    view_box: u32,
    aria_hidden: u32,
    svg: u32,
    box_sizing: u32,
    overflow: u32,
    padding: u32,
    display: u32,
    role: u32,
    aria_rowindex: u32,
    aria_colindex: u32,
}

impl PaintKeys {
    fn new<I: StringIntern>(intern: &mut I) -> Self {
        Self {
            class: intern.intern("class"),
            style: intern.intern("style"),
            background_color: intern.intern("backgroundColor"),
            background_image: intern.intern("backgroundImage"),
            width: intern.intern("width"),
            height: intern.intern("height"),
            left: intern.intern("left"),
            right: intern.intern("right"),
            top: intern.intern("top"),
            bottom: intern.intern("bottom"),
            background: intern.intern("background"),
            border: intern.intern("border"),
            position: intern.intern("position"),
            border_left: intern.intern("borderLeft"),
            border_right: intern.intern("borderRight"),
            border_top: intern.intern("borderTop"),
            border_bottom: intern.intern("borderBottom"),
            color: intern.intern("color"),
            font: intern.intern("font"),
            text_decoration: intern.intern("textDecoration"),
            white_space: intern.intern("whiteSpace"),
            transform: intern.intern("transform"),
            vertical_align: intern.intern("verticalAlign"),
            z_index: intern.intern("zIndex"),
            data_stale: intern.intern("data-stale"),
            title: intern.intern("title"),
            view_box: intern.intern("viewBox"),
            aria_hidden: intern.intern("aria-hidden"),
            svg: intern.intern("svg"),
            box_sizing: intern.intern("boxSizing"),
            overflow: intern.intern("overflow"),
            padding: intern.intern("padding"),
            display: intern.intern("display"),
            role: intern.intern("role"),
            aria_rowindex: intern.intern("aria-rowindex"),
            aria_colindex: intern.intern("aria-colindex"),
        }
    }
}

/// Static class string for overflow×link×merged×stale×fill (#30).
/// `xg-c-fill` keeps overflow CSS working when fill is SetStyle (not a style attr).
fn cell_class_static(
    overflowing: bool,
    link: bool,
    merged: bool,
    stale: bool,
    fill: bool,
) -> &'static str {
    match (overflowing, link, merged, stale, fill) {
        (false, false, false, false, false) => "xg-c",
        (true, false, false, false, false) => "xg-c xg-c-over",
        (false, true, false, false, false) => "xg-c xg-link",
        (true, true, false, false, false) => "xg-c xg-c-over xg-link",
        (false, false, true, false, false) => "xg-c xg-merged",
        (true, false, true, false, false) => "xg-c xg-c-over xg-merged",
        (false, true, true, false, false) => "xg-c xg-link xg-merged",
        (true, true, true, false, false) => "xg-c xg-c-over xg-link xg-merged",
        (false, false, false, true, false) => "xg-c xg-stale",
        (true, false, false, true, false) => "xg-c xg-c-over xg-stale",
        (false, true, false, true, false) => "xg-c xg-link xg-stale",
        (true, true, false, true, false) => "xg-c xg-c-over xg-link xg-stale",
        (false, false, true, true, false) => "xg-c xg-merged xg-stale",
        (true, false, true, true, false) => "xg-c xg-c-over xg-merged xg-stale",
        (false, true, true, true, false) => "xg-c xg-link xg-merged xg-stale",
        (true, true, true, true, false) => "xg-c xg-c-over xg-link xg-merged xg-stale",
        (false, false, false, false, true) => "xg-c xg-c-fill",
        (true, false, false, false, true) => "xg-c xg-c-over xg-c-fill",
        (false, true, false, false, true) => "xg-c xg-link xg-c-fill",
        (true, true, false, false, true) => "xg-c xg-c-over xg-link xg-c-fill",
        (false, false, true, false, true) => "xg-c xg-merged xg-c-fill",
        (true, false, true, false, true) => "xg-c xg-c-over xg-merged xg-c-fill",
        (false, true, true, false, true) => "xg-c xg-link xg-merged xg-c-fill",
        (true, true, true, false, true) => "xg-c xg-c-over xg-link xg-merged xg-c-fill",
        (false, false, false, true, true) => "xg-c xg-stale xg-c-fill",
        (true, false, false, true, true) => "xg-c xg-c-over xg-stale xg-c-fill",
        (false, true, false, true, true) => "xg-c xg-link xg-stale xg-c-fill",
        (true, true, false, true, true) => "xg-c xg-c-over xg-link xg-stale xg-c-fill",
        (false, false, true, true, true) => "xg-c xg-merged xg-stale xg-c-fill",
        (true, false, true, true, true) => "xg-c xg-c-over xg-merged xg-stale xg-c-fill",
        (false, true, true, true, true) => "xg-c xg-link xg-merged xg-stale xg-c-fill",
        (true, true, true, true, true) => "xg-c xg-c-over xg-link xg-merged xg-stale xg-c-fill",
    }
}

/// Static class string for wrap×vert×overflow text classes (#30).
fn text_class_static(wrap: bool, vert: bool, overflowing: bool) -> &'static str {
    match (wrap, vert, overflowing) {
        (false, false, false) => "xg-t",
        (true, false, false) => "xg-t xg-wrap",
        (false, true, false) => "xg-t xg-vert",
        (true, true, false) => "xg-t xg-wrap xg-vert",
        (false, false, true) => "xg-t xg-over",
        (true, false, true) => "xg-t xg-wrap xg-over",
        (false, true, true) => "xg-t xg-vert xg-over",
        (true, true, true) => "xg-t xg-wrap xg-vert xg-over",
    }
}

#[inline]
fn set_style_v<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    id: u32,
    prop: u32,
    val: &str,
) {
    buf.set_style(id, prop, intern.intern(val));
}

#[inline]
fn set_attr_v<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    id: u32,
    key: u32,
    val: &str,
) {
    buf.set_attr(id, key, intern.intern(val));
}

/// One-slot sticky cache for identical text-layer style attrs (#30).
struct StyleInternMemo {
    last: String,
    id: u32,
}

impl StyleInternMemo {
    fn new() -> Self {
        Self {
            last: String::new(),
            id: 0,
        }
    }

    fn intern<I: StringIntern>(&mut self, intern: &mut I, style: &str) -> u32 {
        if style == self.last {
            return self.id;
        }
        let id = intern.intern(style);
        self.last.clear();
        self.last.push_str(style);
        self.id = id;
        id
    }
}

/// Per-cell paint. Outlined so V8 does not TurboFan this body into [`paint`]
/// (xlsx S peak_mem compile floor after #405).
#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn paint_one_cell<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &PaintKeys,
    div: u32,
    span: u32,
    n: usize,
    item: &CellItem,
    zoom: f64,
    stale: bool,
    parent: u32,
    style_buf: &mut String,
    style_memo: &mut StyleInternMemo,
    font_memo: &mut FontCssMemo,
) {
    let cell_id = CELL_BASE + n as u32;
    // Plane-relative coords; scroll is on `.xg-plane` translate3d (upstream cell-layer.ts).
    let left = item.x;
    let top = item.y;
    let fill = fill_paint(item.view.fill.as_ref());
    let has_fill = fill.is_some() || item.merged;
    buf.create_element(cell_id, div, parent);
    // Grid semantics for screen readers: the 1-based sheet position, not the painted window index.
    set_attr_v(buf, intern, cell_id, keys.role, "gridcell");
    set_attr_v(
        buf,
        intern,
        cell_id,
        keys.aria_rowindex,
        &(item.row + 1).to_string(),
    );
    set_attr_v(
        buf,
        intern,
        cell_id,
        keys.aria_colindex,
        &(item.col + 1).to_string(),
    );
    let test_id = intern.intern("data-testid");
    set_attr_v(
        buf,
        intern,
        cell_id,
        test_id,
        &format!(
            "cell-{}{}",
            crate::address::column_label(item.col),
            item.row + 1
        ),
    );
    set_attr_v(
        buf,
        intern,
        cell_id,
        keys.class,
        cell_class_static(
            item.overflowing,
            item.view.has_hyperlink,
            item.merged,
            stale,
            has_fill,
        ),
    );
    if stale {
        set_attr_v(buf, intern, cell_id, keys.data_stale, "1");
    }
    // Geometry via PlaceBox (no unique left/top/width/height strings; #30).
    // Do NOT setAttribute("style", …) on this node afterward — it wipes CSSOM geometry.
    buf.place_box(cell_id, left, top, item.w, item.h);
    if let Some(ref fp) = fill {
        if let Some(bg) = &fp.background {
            set_style_v(buf, intern, cell_id, keys.background_color, bg);
        }
        if let Some(img) = &fp.image {
            set_style_v(buf, intern, cell_id, keys.background_image, img);
        }
    } else if item.merged {
        set_style_v(
            buf,
            intern,
            cell_id,
            keys.background_color,
            "var(--xve-sheet-bg, #fff)",
        );
    }

    // Cold on cells_1k gate fixture — keep out of the hot TurboFan body.
    if item.view.sparkline.is_some() {
        paint_cell_sparkline(buf, intern, keys, n, item, zoom, cell_id);
    }
    if item.view.data_bar.is_some() {
        paint_cell_data_bar(buf, intern, keys, div, n, item, cell_id);
    }
    if item.view.icon.is_some() {
        paint_cell_icon(buf, intern, keys, n, item, zoom, cell_id);
    }

    if !item.text.is_empty() {
        let text_id = TEXT_BASE + n as u32;
        buf.create_element(text_id, div, cell_id);
        set_attr_v(
            buf,
            intern,
            text_id,
            keys.class,
            text_class_static(item.view.wrap, item.view.vertical_text, item.overflowing),
        );
        // One style attr (same encode pattern as cell geometry) — cuts ~10 SetStyle
        // opcodes per text cell on the WASM cmdbuf path (#30).
        // Upstream cell-layer.ts: pad rounded; indent keeps fractional CSS px.
        // Icon paddingLeft (upstream sets after indent) wins when icon + not right.
        let pad = ((2.0 * (zoom / 100.0)).round() as i32).max(1) as f64;
        let indent = pad + item.view.indent_px * (zoom / 100.0);
        let (mut pl, pr) = if item.view.h_align == "left" || item.view.h_align == "distributed" {
            (indent, pad)
        } else if item.view.h_align == "right" {
            (pad, indent)
        } else {
            (pad, pad)
        };
        if item.view.icon.is_some() && item.view.h_align != "right" {
            pl = 20.0 * (zoom / 100.0);
        }
        let font_css = font_memo.get_or_compute(&item.view.font, zoom * item.font_scale);
        // Keep left/width in the style attr + always emit `.xg-tx` (upstream layout).
        // PlaceBox h<0 / span collapse / omitting CSS defaults failed visual (#30).
        // Splitting left/width to SetStyle+intern_px raised cmd_bytes ~19% with no open win.
        style_buf.clear();
        let _ = write!(
            style_buf,
            "left:{}px;width:{}px;font:{font_css};color:{};text-decoration:{};justify-content:{};align-items:{};text-align:{};padding-left:{pl}px;padding-right:{pr}px",
            item.text_left,
            item.text_width,
            item.view.font.color,
            text_decoration(&item.view.font),
            justify(&item.view.h_align),
            align_items(&item.view.v_align),
            text_align(&item.view.h_align),
        );
        // Prior port only set whiteSpace when not wrapping (xg-wrap class handles wrap).
        if !item.view.wrap {
            style_buf.push_str(";white-space:pre");
        }
        buf.set_attr(text_id, keys.style, style_memo.intern(intern, style_buf));
        let span_id = TEXT_BASE + 50_000 + n as u32;
        // Upstream uses <span class="xg-tx"> (inline-block via CSS).
        buf.create_element(span_id, span, text_id);
        set_attr_v(buf, intern, span_id, keys.class, "xg-tx");
        if item.view.rotation != 0.0 {
            style_buf.clear();
            let _ = write!(style_buf, "rotate({}deg)", -item.view.rotation);
            set_style_v(buf, intern, span_id, keys.transform, style_buf);
        }
        // `view.text` may be moved into `item.text`; use text_custom for rich gate.
        let paint_rich =
            !item.text_custom && item.view.rich.as_ref().is_some_and(|r| !r.is_empty());
        if paint_rich {
            paint_cell_rich_runs(buf, intern, keys, span, n, item, zoom, span_id, font_memo);
        } else {
            if let Some(va) = item.view.font.vert_align.as_deref() {
                let css_va = if va == "super" || va == "superscript" {
                    "super"
                } else {
                    "sub"
                };
                set_style_v(buf, intern, span_id, keys.vertical_align, css_va);
            }
            let text = intern.intern(&item.text);
            buf.set_text(span_id, text);
        }
    }

    if has_borders(&item.view.borders) {
        let border_id = BORDER_BASE + n as u32;
        buf.create_element(border_id, div, cell_id);
        set_attr_v(buf, intern, border_id, keys.class, "xg-b");
        buf.set_style(border_id, keys.width, intern_px(intern, item.w + 1));
        buf.set_style(border_id, keys.height, intern_px(intern, item.h + 1));
        let b = &item.view.borders;
        if b.top.is_some() {
            set_style_v(
                buf,
                intern,
                border_id,
                keys.border_top,
                &edge_css(b.top.as_ref()),
            );
        }
        if b.right.is_some() {
            set_style_v(
                buf,
                intern,
                border_id,
                keys.border_right,
                &edge_css(b.right.as_ref()),
            );
        }
        if b.bottom.is_some() {
            set_style_v(
                buf,
                intern,
                border_id,
                keys.border_bottom,
                &edge_css(b.bottom.as_ref()),
            );
        }
        if b.left.is_some() {
            set_style_v(
                buf,
                intern,
                border_id,
                keys.border_left,
                &edge_css(b.left.as_ref()),
            );
        }
        if let Some(svg) = diagonal_svg(b, item.w, item.h) {
            paint_cell_diagonal(buf, intern, cell_id, &svg);
        }
    }

    if item.view.has_comment || item.error_mark || stale {
        paint_cell_marks(buf, intern, keys, div, n, item, stale, cell_id);
    }
}

/// CF dataBar chrome — cold on cells_1k (no dataBar rules in the viewport).
#[inline(never)]
fn paint_cell_data_bar<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &PaintKeys,
    div: u32,
    n: usize,
    item: &CellItem,
    cell_id: u32,
) {
    let Some(bar) = &item.view.data_bar else {
        return;
    };
    let bar_id = DATA_BAR_BASE + n as u32;
    buf.create_element(bar_id, div, cell_id);
    set_attr_v(buf, intern, bar_id, keys.class, "xg-db");
    let width = (bar.fraction.clamp(0.0, 1.0) * (item.w as f64 - 4.0)).max(0.0);
    set_style_v(buf, intern, bar_id, keys.width, &format!("{}px", width));
    let rtl = bar.direction.as_deref() == Some("rightToLeft");
    if let Some(start) = bar.start {
        set_style_v(
            buf,
            intern,
            bar_id,
            keys.left,
            &format!("{}px", 2.0 + start * (item.w as f64 - 4.0)),
        );
        set_style_v(buf, intern, bar_id, keys.right, "auto");
    } else if rtl {
        set_style_v(buf, intern, bar_id, keys.left, "auto");
        set_style_v(buf, intern, bar_id, keys.right, "2px");
    } else {
        set_style_v(buf, intern, bar_id, keys.left, "2px");
        set_style_v(buf, intern, bar_id, keys.right, "auto");
    }
    let bg = if bar.gradient == Some(false) {
        bar.color.clone()
    } else {
        let deg = if rtl { 270 } else { 90 };
        format!(
            "linear-gradient({deg}deg, {}, color-mix(in srgb, {} 15%, #fff))",
            bar.color, bar.color
        )
    };
    set_style_v(buf, intern, bar_id, keys.background, &bg);
    if let Some(border) = &bar.border_color {
        set_style_v(
            buf,
            intern,
            bar_id,
            keys.border,
            &format!("1px solid {border}"),
        );
    } else {
        set_style_v(buf, intern, bar_id, keys.border, "none");
    }
    if let Some((frac, axis_color)) = &bar.axis {
        let axis_id = DATA_BAR_AXIS_BASE + n as u32;
        buf.create_element(axis_id, div, cell_id);
        set_attr_v(buf, intern, axis_id, keys.class, "xg-db-axis");
        set_style_v(buf, intern, axis_id, keys.position, "absolute");
        set_style_v(buf, intern, axis_id, keys.top, "1px");
        set_style_v(buf, intern, axis_id, keys.bottom, "1px");
        set_style_v(
            buf,
            intern,
            axis_id,
            keys.left,
            &format!("{}px", 2.0 + *frac * (item.w as f64 - 4.0)),
        );
        set_style_v(
            buf,
            intern,
            axis_id,
            keys.border_left,
            &format!("1px dashed {axis_color}"),
        );
    }
}

/// CF iconSet SVG chrome — cold on cells_1k.
#[inline(never)]
fn paint_cell_icon<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &PaintKeys,
    n: usize,
    item: &CellItem,
    zoom: f64,
    cell_id: u32,
) {
    let Some(icon) = &item.view.icon else {
        return;
    };
    let icon_id = ICON_BASE + n as u32;
    let size = (16.0 * (zoom / 100.0)).round().max(1.0) as u32;
    // SVG host (createElementNS via loader) + path body — keeps loader SetInnerMarkup
    // as fragment-only so the JS brotli budget stays ≤17 KB.
    let svg = keys.svg;
    buf.create_element(icon_id, svg, cell_id);
    set_attr_v(buf, intern, icon_id, keys.class, "xg-ic");
    set_attr_v(buf, intern, icon_id, keys.width, &size.to_string());
    set_attr_v(buf, intern, icon_id, keys.height, &size.to_string());
    set_attr_v(buf, intern, icon_id, keys.view_box, "0 0 16 16");
    set_attr_v(buf, intern, icon_id, keys.aria_hidden, "true");
    buf.set_inner_markup(icon_id, intern.intern(&icon_body(&icon.set, icon.index)));
}

/// The cell's sparkline, behind its text.
#[inline(never)]
fn paint_cell_sparkline<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &PaintKeys,
    n: usize,
    item: &CellItem,
    zoom: f64,
    cell_id: u32,
) {
    let Some(view) = &item.view.sparkline else {
        return;
    };
    let (w, h) = (item.w.max(1), item.h.max(1));
    let body = super::sparkline::body(view, f64::from(w), f64::from(h), zoom / 100.0);
    let id = SPARKLINE_BASE + n as u32;
    buf.create_element(id, keys.svg, cell_id);
    set_attr_v(buf, intern, id, keys.class, "xg-spk");
    set_attr_v(buf, intern, id, keys.width, &w.to_string());
    set_attr_v(buf, intern, id, keys.height, &h.to_string());
    set_attr_v(buf, intern, id, keys.view_box, &format!("0 0 {w} {h}"));
    set_attr_v(buf, intern, id, keys.aria_hidden, "true");
    buf.set_inner_markup(id, intern.intern(&body));
}

/// Rich-run text — cold on cells_1k (plain shared strings).
#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn paint_cell_rich_runs<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &PaintKeys,
    span: u32,
    n: usize,
    item: &CellItem,
    zoom: f64,
    span_id: u32,
    font_memo: &mut FontCssMemo,
) {
    let Some(runs) = item.view.rich.as_ref() else {
        return;
    };
    for (ri, run) in runs.iter().enumerate() {
        let run_id = TEXT_BASE + 70_000 + (n as u32) * 64 + ri as u32;
        buf.create_element(run_id, span, span_id);
        let run_font = font_memo.get_or_compute(&run.font, zoom * item.font_scale);
        set_style_v(buf, intern, run_id, keys.font, run_font);
        set_style_v(buf, intern, run_id, keys.color, &run.font.color);
        set_style_v(
            buf,
            intern,
            run_id,
            keys.text_decoration,
            text_decoration(&run.font),
        );
        if let Some(va) = run.font.vert_align.as_deref() {
            let css_va = if va == "super" || va == "superscript" {
                "super"
            } else {
                "sub"
            };
            set_style_v(buf, intern, run_id, keys.vertical_align, css_va);
        }
        let t = intern.intern(&run.text);
        buf.set_text(run_id, t);
    }
}

#[inline(never)]
fn paint_cell_diagonal<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    cell_id: u32,
    svg: &str,
) {
    let markup = intern.intern(svg);
    buf.set_inner_markup(cell_id, markup);
}

/// Comment / error / stale corner marks — sparse on the gate S fixture.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn paint_cell_marks<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &PaintKeys,
    div: u32,
    n: usize,
    item: &CellItem,
    stale: bool,
    cell_id: u32,
) {
    if item.view.has_comment {
        let cm_id = COMMENT_BASE + n as u32;
        buf.create_element(cm_id, div, cell_id);
        set_attr_v(buf, intern, cm_id, keys.class, "xg-cm");
    }

    if item.error_mark {
        let er_id = ERROR_BASE + n as u32;
        buf.create_element(er_id, div, cell_id);
        set_attr_v(buf, intern, er_id, keys.class, "xg-er");
    }

    if stale {
        let mark = STALE_BASE + n as u32;
        buf.create_element(mark, div, cell_id);
        set_attr_v(buf, intern, mark, keys.class, "xg-stale-mark");
        set_attr_v(buf, intern, mark, keys.title, "Stale formula");
        set_style_v(buf, intern, mark, keys.position, "absolute");
        set_style_v(buf, intern, mark, keys.left, "0");
        set_style_v(buf, intern, mark, keys.bottom, "0");
        set_style_v(buf, intern, mark, keys.width, "0");
        set_style_v(buf, intern, mark, keys.height, "0");
        set_style_v(
            buf,
            intern,
            mark,
            keys.border_right,
            "8px solid transparent",
        );
        set_style_v(buf, intern, mark, keys.border_bottom, "8px solid #c45911");
        set_style_v(buf, intern, mark, keys.z_index, "3");
    }
}

#[allow(clippy::too_many_arguments)]
pub fn paint<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    measures: &mut MeasureBatch,
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: crate::view::sheets_ref::AllSheetsRef<'_>,
    metrics: &crate::view::metrics::GridMetrics,
    viewport: &GridPaintViewport,
    hints: &EditorPaintHints,
) {
    let keys = PaintKeys::new(intern);
    let sizes = header_sizes(sheet, metrics, metrics.last_row);
    let vis = visible_cells_for_host(metrics, viewport, sizes.w, sizes.h);
    let (rows, cols) = paint_indices(&vis);
    // Prefer the maintained sheet index. Rebuilding over cells_1m is ~150–250ms per
    // paint and was the xlsx/L edit-cell ~90ms session-p50 outlier (React embed) when
    // the mut-frame `_nxPainted` short-circuit missed and tick ran a full paint.
    let rebuilt;
    let index = if sheet.cell_pos.synced_len() == sheet.cells.len() {
        &sheet.cell_pos
    } else {
        rebuilt = CellIndex::build(sheet);
        &rebuilt
    };
    let edited = Edited {
        workbook,
        sheet,
        index,
        sheet_index,
        all_sheets,
        hide_pivots: viewport.hide_pivots,
    };
    if rows.is_empty() || cols.is_empty() {
        paint_edit_overlay(buf, intern, &keys, metrics, viewport, sizes, hints, &edited);
        return;
    }
    // Live grid matches upstream grid-view.ts: metrics.zoom is percent (e.g. 100).
    // View-IR dumps still pass zoom/100 for FakeTextMeasure — do not change that path here.
    let zoom = metrics.zoom;
    let has_formula = |row: u32, col: u32| {
        index
            .get(sheet, row, col)
            .and_then(|c| c.formula.as_ref())
            .is_some()
    };
    // Error checking: a number stored as text, an inconsistent formula and an error value get the green triangle,
    // less the cells told to be ignored. The visual-parity harness switches this off with the pivots (the oracle
    // marks an error value in a formula and nothing else).
    let get_cell = |row: u32, col: u32| index.get(sheet, row, col);
    let flagged =
        |row: u32, col: u32| crate::error_check::check_sheet(sheet, &get_cell, row, col).is_some();
    let items = {
        let mut canvas_measure = CanvasTextMeasure::new(intern, measures);
        let input = BuildInput {
            workbook,
            sheet,
            sheet_index,
            all_sheets,
            index,
            metrics,
            zoom,
            rows: &rows,
            cols: &cols,
            has_formula: &has_formula,
            error_check: if viewport.hide_pivots {
                None
            } else {
                Some(&flagged)
            },
            // Match upstream grid-view.ts `fitNumber` injection for live paint only.
            enable_number_fit: true,
            skip_blank_items: true,
            include_item_keys: false,
            hide_pivots: viewport.hide_pivots,
        };
        build_items(&input, &mut canvas_measure)
    };
    let div = intern.intern("div");
    let span = intern.intern("span");
    // Upstream CellViewCache returns null for isBlankView — no DOM node.
    // View-IR keeps blanks (oracle view() never null); only the painter skips.
    let stale: HashSet<(u32, u32)> = hints.stale.iter().copied().collect();
    let mut n = 0usize;
    let mut style_buf = String::with_capacity(256);
    let mut style_memo = StyleInternMemo::new();
    let mut font_memo = FontCssMemo::new();
    // Open `role=row` wrapper: (pane layer, sheet row, element id). Items arrive row-major, so a row
    // splits in two only where a frozen-column pane meets the main pane.
    let mut open_row: Option<(u32, u32, u32)> = None;
    let mut rows_made = 0u32;
    for item in &items {
        let is_stale = stale.contains(&(item.row, item.col));
        // Use item.text (live paint takes view.text into item.text); is_blank_view alone drops text-only cells.
        if !item.merged && item.is_blank() && !is_stale {
            continue;
        }
        let layer = cell_layer(viewport, item.row, item.col);
        let parent = match open_row {
            Some((l, r, el)) if l == layer && r == item.row => el,
            _ => {
                let el = ROW_BASE + rows_made;
                rows_made += 1;
                buf.create_element(el, div, layer);
                set_attr_v(buf, intern, el, keys.role, "row");
                set_attr_v(
                    buf,
                    intern,
                    el,
                    keys.aria_rowindex,
                    &(item.row + 1).to_string(),
                );
                set_style_v(buf, intern, el, keys.display, "contents");
                open_row = Some((layer, item.row, el));
                el
            }
        };
        paint_one_cell(
            buf,
            intern,
            &keys,
            div,
            span,
            n,
            item,
            metrics.zoom,
            is_stale,
            parent,
            &mut style_buf,
            &mut style_memo,
            &mut font_memo,
        );
        n += 1;
    }
    // The oracle cuts spilled text at the freeze line, so the parity harness (`hide_pivots`) keeps the cut.
    if viewport.frozen_cols > 0 && !viewport.hide_pivots {
        for item in items.iter().filter(|i| i.overflowing) {
            let Some(layer) = spill_layer(viewport, metrics, item) else {
                continue;
            };
            paint_spill(
                buf,
                intern,
                &keys,
                (div, span),
                n,
                item,
                metrics.zoom,
                layer,
                &mut font_memo,
            );
            n += 1;
        }
    }
    paint_edit_overlay(buf, intern, &keys, metrics, viewport, sizes, hints, &edited);
}

/// The pane across the freeze line that a cell's spilled text runs into, if it does (a title in a frozen A1 over
/// the columns to its right, #1476).
fn spill_layer(
    viewport: &GridPaintViewport,
    metrics: &crate::view::metrics::GridMetrics,
    item: &CellItem,
) -> Option<u32> {
    let line = metrics.col_left(viewport.frozen_cols);
    let left = item.x + item.text_left;
    let crosses = left < line && left + item.text_width > line;
    let other = if item.col < viewport.frozen_cols {
        viewport.frozen_cols
    } else {
        0
    };
    crosses.then(|| cell_layer(viewport, item.row, other))
}

/// The same text once more in the neighbouring pane: every pane clips its own cells, and they share coordinates, so
/// the two halves meet at the freeze line as in Excel. Only the text, and nothing for a screen reader.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn paint_spill<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &PaintKeys,
    (div, span): (u32, u32),
    n: usize,
    item: &CellItem,
    zoom: f64,
    layer: u32,
    font_memo: &mut FontCssMemo,
) {
    let mut text = item.clone();
    text.view.fill = None;
    text.view.borders = Default::default();
    text.view.data_bar = None;
    text.view.icon = None;
    text.view.sparkline = None;
    text.view.has_comment = false;
    text.error_mark = false;
    paint_one_cell(
        buf,
        intern,
        keys,
        div,
        span,
        n,
        &text,
        zoom,
        false,
        layer,
        &mut String::new(),
        &mut StyleInternMemo::new(),
        font_memo,
    );
    let id = CELL_BASE + n as u32;
    set_attr_v(buf, intern, id, keys.role, "presentation");
    set_attr_v(buf, intern, id, keys.aria_hidden, "true");
    let test_id = intern.intern("data-testid");
    set_attr_v(
        buf,
        intern,
        id,
        test_id,
        &format!(
            "spill-{}{}",
            crate::address::column_label(item.col),
            item.row + 1
        ),
    );
}

/// Viewer first-paint has no edit hints; keep the overlay body out of line so cold open
/// does not TurboFan-compile the caret DOM path (#30 xlsx S peak_mem).
#[allow(clippy::too_many_arguments)]
fn paint_edit_overlay<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &PaintKeys,
    metrics: &crate::view::metrics::GridMetrics,
    viewport: &GridPaintViewport,
    sizes: HeaderSizes,
    hints: &EditorPaintHints,
    edited: &Edited<'_>,
) {
    let Some(edit) = &hints.edit else {
        return;
    };
    super::edit_refs::paint_boxes(buf, intern, metrics, viewport, edit);
    let parent = cell_layer(viewport, edit.row, edit.col) + 1;
    let list_parent = if parent == OVERLAY_ID {
        OVERLAY_ID
    } else {
        ROOT_ID
    };
    let (list_off_x, list_off_y) = if parent == OVERLAY_ID {
        (0, 0)
    } else {
        let sx = if edit.col < viewport.frozen_cols {
            0
        } else {
            viewport.scroll_x.max(0)
        };
        let sy = if edit.row < viewport.frozen_rows {
            0
        } else {
            viewport.scroll_y.max(0)
        };
        (sizes.w - sx, sizes.h - sy)
    };
    // The grid's visible right edge in the plane the editor sits in: the box may widen over the cells to its right
    // until it gets there, then it wraps and grows downward.
    let scroll_x = if edit.col < viewport.frozen_cols {
        0
    } else {
        viewport.scroll_x.max(0)
    };
    let scroll_y = if edit.row < viewport.frozen_rows {
        0
    } else {
        viewport.scroll_y.max(0)
    };
    let visible = Visible {
        right: scroll_x + (viewport.width - sizes.w).max(0),
        top: scroll_y,
        bottom: scroll_y + (viewport.height - sizes.h).max(0),
    };
    let look = edit_look(edited, metrics, edit.row, edit.col);
    paint_edit_overlay_body(
        buf,
        intern,
        keys,
        metrics,
        edit,
        (parent, list_parent),
        (list_off_x, list_off_y),
        &visible,
        &look,
    );
}

/// The visible edges of the grid in the plane the editor sits in.
struct Visible {
    right: i32,
    top: i32,
    bottom: i32,
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn paint_edit_overlay_body<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &PaintKeys,
    metrics: &crate::view::metrics::GridMetrics,
    edit: &super::EditOverlay,
    (parent, list_parent): (u32, u32),
    (list_off_x, list_off_y): (i32, i32),
    visible: &Visible,
    look: &EditLook,
) {
    let div = intern.intern("div");
    let span = intern.intern("span");
    let left = metrics.col_left(edit.col);
    let top = metrics.row_top(edit.row);
    let (w, h) = (look.width, look.height);
    let pad = ((2.0 * look.scale).round() as i32).max(1);
    // A wrapped cell keeps its width while it is edited; any other text may run over the cells to its right.
    let max_w = if look.wrap {
        w
    } else {
        (visible.right - left).max(w)
    };
    let box_h = look.text_height(&edit.text, max_w - 2 * pad).max(h);
    buf.create_element(EDITOR_BOX, div, parent);
    set_attr_v(buf, intern, EDITOR_BOX, keys.class, "xg-edit");
    set_style_v(buf, intern, EDITOR_BOX, keys.position, "absolute");
    buf.set_style(EDITOR_BOX, keys.left, intern_px(intern, left));
    buf.set_style(EDITOR_BOX, keys.top, intern_px(intern, top));
    // The box is as wide as its text needs, never narrower than the cell and never past the grid's right edge; text
    // that no longer fits there wraps (at any character, as one long word does) and the box grows downward.
    set_style_v(buf, intern, EDITOR_BOX, keys.width, "max-content");
    let (min_width, max_width, min_height, overflow_wrap) = (
        intern.intern("minWidth"),
        intern.intern("maxWidth"),
        intern.intern("minHeight"),
        intern.intern("overflowWrap"),
    );
    buf.set_style(EDITOR_BOX, min_width, intern_px(intern, w));
    buf.set_style(EDITOR_BOX, max_width, intern_px(intern, max_w));
    set_style_v(buf, intern, EDITOR_BOX, keys.height, "auto");
    buf.set_style(EDITOR_BOX, min_height, intern_px(intern, h));
    set_style_v(buf, intern, EDITOR_BOX, overflow_wrap, "anywhere");
    set_style_v(buf, intern, EDITOR_BOX, keys.background, &look.background);
    set_style_v(buf, intern, EDITOR_BOX, keys.color, &look.color);
    // An outline, not a border: the text then sits exactly where the cell's own text does.
    let (outline, text_align, align_content, line_height) = (
        intern.intern("outline"),
        intern.intern("textAlign"),
        intern.intern("alignContent"),
        intern.intern("lineHeight"),
    );
    set_style_v(
        buf,
        intern,
        EDITOR_BOX,
        outline,
        "2px solid var(--nx-accent, #217346)",
    );
    set_style_v(buf, intern, EDITOR_BOX, text_align, look.text_align);
    set_style_v(buf, intern, EDITOR_BOX, align_content, look.align_content);
    set_style_v(buf, intern, EDITOR_BOX, keys.box_sizing, "border-box");
    set_style_v(buf, intern, EDITOR_BOX, keys.z_index, "6");
    set_style_v(buf, intern, EDITOR_BOX, keys.overflow, "hidden");
    set_style_v(buf, intern, EDITOR_BOX, keys.white_space, "pre-wrap");
    set_style_v(buf, intern, EDITOR_BOX, keys.font, &look.font);
    // After `font`, which resets it. The same line height as the cell's own text (`.xg-t`).
    set_style_v(buf, intern, EDITOR_BOX, line_height, "1.15");
    set_style_v(buf, intern, EDITOR_BOX, keys.padding, &format!("0 {pad}px"));
    let (before, _) = split_caret(&edit.text, edit.caret);
    let caret = before.len();
    buf.create_element(EDITOR_BEFORE, span, EDITOR_BOX);
    super::edit_refs::paint_text(
        buf,
        intern,
        edit,
        EDITOR_BEFORE,
        (0, caret),
        super::edit_refs::RUN_BASE,
    );
    buf.create_element(EDITOR_CARET, span, EDITOR_BOX);
    set_attr_v(buf, intern, EDITOR_CARET, keys.class, "xg-edit-caret");
    set_style_v(buf, intern, EDITOR_CARET, keys.display, "inline-block");
    set_style_v(buf, intern, EDITOR_CARET, keys.width, "1px");
    set_style_v(buf, intern, EDITOR_CARET, keys.height, "1em");
    set_style_v(buf, intern, EDITOR_CARET, keys.background, "currentColor");
    set_style_v(
        buf,
        intern,
        EDITOR_CARET,
        keys.vertical_align,
        "text-bottom",
    );
    buf.create_element(EDITOR_AFTER, span, EDITOR_BOX);
    super::edit_refs::paint_text(
        buf,
        intern,
        edit,
        EDITOR_AFTER,
        (caret, edit.text.len()),
        super::edit_refs::RUN_BASE + super::edit_refs::RUN_AFTER,
    );
    if edit.suggestions.is_empty() {
        // Under the cell, as in Excel, so it does not cover the rows above that a formula often points at.
        let fits_below = top + box_h + 2 + TIP_H <= visible.bottom;
        let tip_top = if fits_below || top - TIP_H - 2 < visible.top {
            top + box_h + 2
        } else {
            top - TIP_H - 2
        };
        paint_arg_tip(buf, intern, keys, edit, (left, tip_top));
        return;
    }
    // Function-name list (Tab accepts), hung under the cell like Excel's.
    buf.create_element(EDITOR_LIST, div, list_parent);
    set_attr_v(buf, intern, EDITOR_LIST, keys.class, "xg-edit-list");
    set_style_v(buf, intern, EDITOR_LIST, keys.position, "absolute");
    buf.set_style(EDITOR_LIST, keys.left, intern_px(intern, left + list_off_x));
    buf.set_style(
        EDITOR_LIST,
        keys.top,
        intern_px(intern, top + box_h + list_off_y),
    );
    set_style_v(
        buf,
        intern,
        EDITOR_LIST,
        keys.background,
        "var(--nx-bg, #fff)",
    );
    set_style_v(buf, intern, EDITOR_LIST, keys.color, "var(--nx-ink, #111)");
    set_style_v(
        buf,
        intern,
        EDITOR_LIST,
        keys.border,
        "1px solid var(--nx-border, #8a8a8a)",
    );
    set_style_v(buf, intern, EDITOR_LIST, keys.box_sizing, "border-box");
    set_style_v(buf, intern, EDITOR_LIST, keys.z_index, "7");
    set_style_v(
        buf,
        intern,
        EDITOR_LIST,
        keys.font,
        "13px Calibri,Carlito,sans-serif",
    );
    set_style_v(buf, intern, EDITOR_LIST, keys.padding, "1px 0");
    for (i, name) in edit.suggestions.iter().enumerate() {
        let id = EDITOR_ITEM_BASE + i as u32;
        buf.create_element(id, div, EDITOR_LIST);
        set_attr_v(buf, intern, id, keys.class, "xg-edit-item");
        set_style_v(buf, intern, id, keys.padding, "0 8px");
        set_style_v(buf, intern, id, keys.white_space, "pre");
        if i == edit.suggestion {
            set_attr_v(buf, intern, id, keys.class, "xg-edit-item xg-edit-sel");
            set_style_v(
                buf,
                intern,
                id,
                keys.background,
                "var(--nx-accent, #217346)",
            );
            set_style_v(
                buf,
                intern,
                id,
                keys.color,
                "var(--nx-accent-contrast, #fff)",
            );
        }
        buf.set_text(id, intern.intern(name));
    }
    let tip_top = if top >= TIP_H + 2 {
        top - TIP_H - 2
    } else {
        top + box_h + 2
    };
    paint_arg_tip(buf, intern, keys, edit, (left, tip_top));
}

/// Height of the signature hint.
const TIP_H: i32 = 20;

/// Signature hint (`SUM(number1, [number2], ...)`) with the current argument bold.
fn paint_arg_tip<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &PaintKeys,
    edit: &super::EditOverlay,
    (left, tip_top): (i32, i32),
) {
    let Some((name, params, current)) = &edit.tooltip else {
        return;
    };
    let (div, span) = (intern.intern("div"), intern.intern("span"));
    buf.create_element(EDITOR_TIP, div, OVERLAY_ID);
    set_attr_v(buf, intern, EDITOR_TIP, keys.class, "xg-edit-tip");
    set_style_v(buf, intern, EDITOR_TIP, keys.position, "absolute");
    buf.set_style(EDITOR_TIP, keys.left, intern_px(intern, left));
    buf.set_style(EDITOR_TIP, keys.top, intern_px(intern, tip_top));
    buf.set_style(EDITOR_TIP, keys.height, intern_px(intern, TIP_H));
    set_style_v(
        buf,
        intern,
        EDITOR_TIP,
        keys.background,
        "var(--xve-sheet-bg, #fff)",
    );
    set_style_v(buf, intern, EDITOR_TIP, keys.color, "var(--xve-text, #111)");
    set_style_v(
        buf,
        intern,
        EDITOR_TIP,
        keys.border,
        "1px solid var(--xve-border, #8a8a8a)",
    );
    set_style_v(buf, intern, EDITOR_TIP, keys.box_sizing, "border-box");
    set_style_v(buf, intern, EDITOR_TIP, keys.z_index, "7");
    set_style_v(buf, intern, EDITOR_TIP, keys.white_space, "pre");
    set_style_v(
        buf,
        intern,
        EDITOR_TIP,
        keys.font,
        "12px Calibri,Carlito,sans-serif",
    );
    set_style_v(buf, intern, EDITOR_TIP, keys.padding, "1px 6px");
    let weight = intern.intern("font-weight");
    let bold = intern.intern("bold");
    let mut parts: Vec<(String, &str, bool)> = vec![(format!("{name}("), "xg-edit-fn", false)];
    for (i, p) in params.iter().enumerate() {
        if i > 0 {
            parts.push((", ".to_owned(), "xg-edit-sep", false));
        }
        let cur = *current == Some(i);
        let class = if cur {
            "xg-edit-arg xg-edit-arg-cur"
        } else {
            "xg-edit-arg"
        };
        parts.push((p.clone(), class, cur));
    }
    parts.push((")".to_owned(), "xg-edit-fn", false));
    for (i, (text, class, is_cur)) in parts.iter().enumerate() {
        let id = EDITOR_TIP_PART_BASE + i as u32;
        buf.create_element(id, span, EDITOR_TIP);
        set_attr_v(buf, intern, id, keys.class, class);
        if *is_cur {
            buf.set_style(id, weight, bold);
        }
        buf.set_text(id, intern.intern(text));
    }
}

fn split_caret(text: &str, caret: usize) -> (&str, &str) {
    let mut c = caret.min(text.len());
    while c > 0 && !text.is_char_boundary(c) {
        c -= 1;
    }
    text.split_at(c)
}
