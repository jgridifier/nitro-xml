// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/xlsx/grid/headers.ts and pane-chrome.ts;
// changes listed in PROVENANCE.md.

use nitro_xml_render::command_buffer::CommandBuffer;

use crate::address::column_label;
use crate::intern::StringIntern;
use crate::model::ActiveWorksheet;
use crate::render::geometry::header_sizes;
use crate::render::grid::ROOT_ID;
use crate::render::paint_encode::{
    intern_px, intern_translate3d, place_style_attr, set_attr_v, ChromeKeys,
};
use crate::render::selection_ops::{col_selected, paint_selection, row_selected};
use crate::render::viewport::{paint_indices, visible_cells_for_host};
use crate::render::GridPaintViewport;
use crate::view::metrics::GridMetrics;

const CORNER_ID: u32 = 2;
const HBOX_COL_ID: u32 = 2_100;
const HDR_COL_ID: u32 = 2_101;
const HBOX_ROW_ID: u32 = 2_102;
const HDR_ROW_ID: u32 = 2_103;
const COL_HDR_BASE: u32 = 3_000;
const ROW_HDR_BASE: u32 = 4_000;

fn header_font_px(zoom: f64) -> i32 {
    (11.0 * (zoom / 100.0)).round().max(6.0) as i32
}

fn apply_header_sel(state: &str, class: &mut String) {
    if state == "full" {
        class.push_str(" xg-hd-full");
    } else if state == "part" {
        class.push_str(" xg-hd-sel");
    }
}

/// `left:Xpx;width:Wpx;font-size:Fpx;line-height:1.35` for column headers.
/// (CSS `style` attr needs kebab-case; SetStyle uses camelCase JS props.)
fn intern_col_hdr_style(intern: &mut impl StringIntern, left: i32, w: i32, font_px: i32) -> u32 {
    fn push_bytes(buf: &mut [u8], o: &mut usize, s: &[u8]) {
        buf[*o..*o + s.len()].copy_from_slice(s);
        *o += s.len();
    }
    fn push_i32(buf: &mut [u8], o: &mut usize, n: i32) {
        let mut tmp = [0u8; 16];
        let mut x = n.unsigned_abs();
        let neg = n < 0;
        let mut i = tmp.len();
        if x == 0 {
            i -= 1;
            tmp[i] = b'0';
        } else {
            while x > 0 {
                i -= 1;
                tmp[i] = b'0' + (x % 10) as u8;
                x /= 10;
            }
        }
        if neg {
            i -= 1;
            tmp[i] = b'-';
        }
        push_bytes(buf, o, &tmp[i..]);
    }
    let mut buf = [0u8; 96];
    let mut o = 0usize;
    push_bytes(&mut buf, &mut o, b"left:");
    push_i32(&mut buf, &mut o, left);
    push_bytes(&mut buf, &mut o, b"px;width:");
    push_i32(&mut buf, &mut o, w);
    push_bytes(&mut buf, &mut o, b"px;font-size:");
    push_i32(&mut buf, &mut o, font_px);
    push_bytes(&mut buf, &mut o, b"px;line-height:1.35");
    intern.intern(unsafe { std::str::from_utf8_unchecked(&buf[..o]) })
}

/// `top:Ypx;height:Hpx;font-size:Fpx;line-height:1.35` for row headers.
fn intern_row_hdr_style(intern: &mut impl StringIntern, top: i32, h: i32, font_px: i32) -> u32 {
    fn push_bytes(buf: &mut [u8], o: &mut usize, s: &[u8]) {
        buf[*o..*o + s.len()].copy_from_slice(s);
        *o += s.len();
    }
    fn push_i32(buf: &mut [u8], o: &mut usize, n: i32) {
        let mut tmp = [0u8; 16];
        let mut x = n.unsigned_abs();
        let neg = n < 0;
        let mut i = tmp.len();
        if x == 0 {
            i -= 1;
            tmp[i] = b'0';
        } else {
            while x > 0 {
                i -= 1;
                tmp[i] = b'0' + (x % 10) as u8;
                x /= 10;
            }
        }
        if neg {
            i -= 1;
            tmp[i] = b'-';
        }
        push_bytes(buf, o, &tmp[i..]);
    }
    let mut buf = [0u8; 96];
    let mut o = 0usize;
    push_bytes(&mut buf, &mut o, b"top:");
    push_i32(&mut buf, &mut o, top);
    push_bytes(&mut buf, &mut o, b"px;height:");
    push_i32(&mut buf, &mut o, h);
    push_bytes(&mut buf, &mut o, b"px;font-size:");
    push_i32(&mut buf, &mut o, font_px);
    push_bytes(&mut buf, &mut o, b"px;line-height:1.35");
    intern.intern(unsafe { std::str::from_utf8_unchecked(&buf[..o]) })
}

pub fn paint<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    keys: &ChromeKeys,
    sheet: &ActiveWorksheet,
    metrics: &GridMetrics,
    viewport: &GridPaintViewport,
) {
    let extent_row = metrics.last_row;
    let sizes = header_sizes(sheet, metrics, extent_row);
    if sizes.w <= 0 || sizes.h <= 0 {
        return;
    }
    let vis = visible_cells_for_host(metrics, viewport, sizes.w, sizes.h);
    let (rows, cols) = paint_indices(&vis);
    let div = intern.intern("div");
    let font_px = header_font_px(metrics.zoom);
    let scroll_x = viewport.scroll_x;
    let scroll_y = viewport.scroll_y;
    let selection = paint_selection(sheet);
    let cells_w = (viewport.width - sizes.w).max(0);
    let cells_h = (viewport.height - sizes.h).max(0);

    let class_corner = intern.intern("xg-corner");
    let class_hbox_col = intern.intern("xg-hbox xg-hbox-col");
    let class_hdr_col = intern.intern("xg-hdr-plane xg-hdr-col");
    let class_hbox_row = intern.intern("xg-hbox xg-hbox-row");
    let class_hdr_row = intern.intern("xg-hdr-plane xg-hdr-row");
    let role_col = intern.intern("columnheader");
    let role_row = intern.intern("rowheader");

    // pane-chrome.ts: corner + xg-hbox / xg-hdr-plane wrappers (frozen headers stay put).
    buf.create_element(CORNER_ID, div, ROOT_ID);
    buf.set_attr(CORNER_ID, keys.class, class_corner);
    place_style_attr(buf, intern, keys, CORNER_ID, 0, 0, sizes.w, sizes.h);

    buf.create_element(HBOX_COL_ID, div, ROOT_ID);
    buf.set_attr(HBOX_COL_ID, keys.class, class_hbox_col);
    place_style_attr(buf, intern, keys, HBOX_COL_ID, sizes.w, 0, cells_w, sizes.h);
    buf.create_element(HDR_COL_ID, div, HBOX_COL_ID);
    buf.set_attr(HDR_COL_ID, keys.class, class_hdr_col);
    buf.set_attr(HDR_COL_ID, keys.role, intern.intern("row"));
    buf.set_style(HDR_COL_ID, keys.height, intern_px(intern, sizes.h));
    buf.set_style(
        HDR_COL_ID,
        keys.transform,
        intern_translate3d(intern, -scroll_x, 0),
    );

    buf.create_element(HBOX_ROW_ID, div, ROOT_ID);
    buf.set_attr(HBOX_ROW_ID, keys.class, class_hbox_row);
    place_style_attr(buf, intern, keys, HBOX_ROW_ID, 0, sizes.h, sizes.w, cells_h);
    buf.create_element(HDR_ROW_ID, div, HBOX_ROW_ID);
    buf.set_attr(HDR_ROW_ID, keys.class, class_hdr_row);
    buf.set_style(HDR_ROW_ID, keys.width, intern_px(intern, sizes.w));
    buf.set_style(
        HDR_ROW_ID,
        keys.transform,
        intern_translate3d(intern, 0, -scroll_y),
    );

    let frozen_w = metrics.col_left(viewport.frozen_cols);
    let frozen_h = metrics.row_top(viewport.frozen_rows);
    // Scrolling headers first, frozen ones last so they sit on top and stay put. A frozen header keeps its
    // true sheet `left` / `top` (the loader's hit-testing and resize read them) and cancels the plane's
    // scroll with a transform; `xg-hd-fz` gives it an opaque fill over the headers sliding under it.
    let cols_ordered = cols
        .iter()
        .filter(|c| **c >= viewport.frozen_cols)
        .chain(cols.iter().filter(|c| **c < viewport.frozen_cols));
    for (n, col) in cols_ordered.enumerate() {
        let id = COL_HDR_BASE + n as u32;
        let frozen = *col < viewport.frozen_cols;
        let w = metrics.col_width(*col);
        let left = metrics.col_left(*col);
        let screen_left = sizes.w + left - scroll_x;
        if !frozen && (screen_left + w < sizes.w + frozen_w || screen_left > viewport.width) {
            continue;
        }
        buf.create_element(id, div, HDR_COL_ID);
        let mut hdr_class = String::from(if frozen { "xg-hd xg-hd-fz" } else { "xg-hd" });
        apply_header_sel(col_selected(&selection, *col), &mut hdr_class);
        set_attr_v(buf, intern, id, keys.class, &hdr_class);
        buf.set_attr(id, keys.role, role_col);
        set_attr_v(buf, intern, id, keys.aria_colindex, &(col + 1).to_string());
        set_attr_v(buf, intern, id, keys.data_index, &col.to_string());
        // Keep unitless 1.35 when font-size is set (matches upstream inherited shell LH).
        buf.set_attr(
            id,
            keys.style,
            intern_col_hdr_style(intern, left, w, font_px),
        );
        if frozen && scroll_x != 0 {
            buf.set_style(id, keys.transform, intern_translate3d(intern, scroll_x, 0));
        }
        let label = intern.intern(&column_label(*col));
        buf.set_text(id, label);
    }

    // A filtered range's visible row numbers (its header row and the records that match) are blue, as Excel shows them.
    // The class is in the shared painter (viewer and editor); the colour is the grid stylesheet's.
    let mut filtered_rows: Vec<std::ops::RangeInclusive<u32>> =
        crate::edit::filter::record_counts(sheet)
            .and(sheet.auto_filter.as_ref())
            .map(|af| af.range.start.row..=af.range.end.row)
            .into_iter()
            .collect();
    // A table's own filter is shown the same way.
    filtered_rows.extend(
        crate::table::live_tables(sheet)
            .filter(|t| {
                t.auto_filter
                    && t.header_row
                    && t.filter_columns.iter().any(|fc| {
                        fc.filters.is_some() || fc.custom.is_some() || fc.raw_xml.is_some()
                    })
            })
            .map(|t| t.range.start.row..=t.range.end.row),
    );
    let rows_ordered = rows
        .iter()
        .filter(|r| **r >= viewport.frozen_rows)
        .chain(rows.iter().filter(|r| **r < viewport.frozen_rows));
    for (n, row) in rows_ordered.enumerate() {
        let id = ROW_HDR_BASE + n as u32;
        let frozen = *row < viewport.frozen_rows;
        let h = metrics.row_height(*row);
        let top = metrics.row_top(*row);
        let screen_top = sizes.h + top - scroll_y;
        if !frozen && (screen_top + h < sizes.h + frozen_h || screen_top > viewport.height) {
            continue;
        }
        buf.create_element(id, div, HDR_ROW_ID);
        let mut hdr_class = String::from(if frozen { "xg-hd xg-hd-fz" } else { "xg-hd" });
        apply_header_sel(row_selected(&selection, *row), &mut hdr_class);
        if filtered_rows.iter().any(|r| r.contains(row)) {
            hdr_class.push_str(" xg-hd-flt");
        }
        set_attr_v(buf, intern, id, keys.class, &hdr_class);
        buf.set_attr(id, keys.role, role_row);
        set_attr_v(buf, intern, id, keys.aria_rowindex, &(row + 1).to_string());
        set_attr_v(buf, intern, id, keys.data_index, &row.to_string());
        buf.set_attr(
            id,
            keys.style,
            intern_row_hdr_style(intern, top, h, font_px),
        );
        if frozen && scroll_y != 0 {
            buf.set_style(id, keys.transform, intern_translate3d(intern, 0, scroll_y));
        }
        let label = intern.intern(&((*row + 1).to_string()));
        buf.set_text(id, label);
    }
}
