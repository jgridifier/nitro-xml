// SPDX-License-Identifier: MIT
//! A chart sheet's frame: the chart fills the window, with no grid, headers or cells (the way
//! Excel shows `xl/chartsheets/sheetN.xml`). A chart sheet without a readable chart paints an
//! explicit "not shown" frame, never an empty grid.

use nitro_xml_render::command_buffer::CommandBuffer;
use nitro_xml_render::measure::MeasureBatch;

use crate::intern::StringIntern;
use crate::model::{ActiveWorksheet, DrawingObject, WorkbookSlice};
use crate::render::drawings::chart_svg;
use crate::render::grid::{DRAWINGS_ID, ROOT_ID};
use crate::render::GridPaintViewport;
use crate::view::sheets_ref::AllSheetsRef;

fn attr<I: StringIntern>(buf: &mut CommandBuffer, intern: &mut I, id: u32, k: &str, v: &str) {
    let (k, v) = (intern.intern(k), intern.intern(v));
    buf.set_attr(id, k, v);
}

fn style<I: StringIntern>(buf: &mut CommandBuffer, intern: &mut I, id: u32, k: &str, v: &str) {
    let (k, v) = (intern.intern(k), intern.intern(v));
    buf.set_style(id, k, v);
}

/// Paint one chart-sheet frame; returns the overlay offset (the whole frame is base: there is no
/// selection to redraw).
pub fn paint<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    measures: &mut MeasureBatch,
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    all_sheets: AllSheetsRef<'_>,
    viewport: &GridPaintViewport,
) -> usize {
    buf.begin();
    let div = intern.intern("div");
    buf.create_element(ROOT_ID, div, 0);
    attr(buf, intern, ROOT_ID, "class", "xg-root xg-chartsheet");
    attr(buf, intern, ROOT_ID, "role", "group");
    attr(buf, intern, ROOT_ID, "data-part", "chartsheet");
    attr(
        buf,
        intern,
        ROOT_ID,
        "aria-label",
        &format!("Chart sheet {}", sheet.name),
    );
    for (k, v) in [
        ("position", "relative"),
        ("width", "100%"),
        ("height", "100%"),
        ("overflow", "hidden"),
        ("background", "#fff"),
        ("user-select", "none"),
    ] {
        style(buf, intern, ROOT_ID, k, v);
    }
    buf.create_element(DRAWINGS_ID, div, ROOT_ID);
    attr(buf, intern, DRAWINGS_ID, "class", "xg-drawings");
    style(buf, intern, DRAWINGS_ID, "position", "absolute");
    for k in ["left", "top"] {
        style(buf, intern, DRAWINGS_ID, k, "0px");
    }
    style(
        buf,
        intern,
        DRAWINGS_ID,
        "width",
        &format!("{}px", viewport.width.max(1)),
    );
    style(
        buf,
        intern,
        DRAWINGS_ID,
        "height",
        &format!("{}px", viewport.height.max(1)),
    );
    let obj = DRAWINGS_ID + 1;
    buf.create_element(obj, div, DRAWINGS_ID);
    for k in ["left", "top"] {
        style(buf, intern, obj, k, "0px");
    }
    style(buf, intern, obj, "width", "100%");
    style(buf, intern, obj, "height", "100%");
    match sheet.drawings.first() {
        Some(DrawingObject::Chart {
            part_name,
            chart_xml,
            name,
            axis_font_size_pt,
            legend_font_size_pt,
            title_font_size_pt,
            ..
        }) => {
            attr(buf, intern, obj, "class", "xg-obj xg-chart");
            attr(buf, intern, obj, "role", "img");
            attr(
                buf,
                intern,
                obj,
                "aria-label",
                name.as_deref().unwrap_or("Chart"),
            );
            let svg = chart_svg(
                intern,
                measures,
                workbook,
                (all_sheets, None),
                0,
                (part_name, chart_xml),
                (viewport.width, viewport.height),
                (
                    *axis_font_size_pt,
                    *legend_font_size_pt,
                    *title_font_size_pt,
                ),
            );
            buf.set_inner_markup(obj, intern.intern(&svg));
        }
        other => {
            let what = match other {
                Some(DrawingObject::Unsupported { description, .. }) => description.as_str(),
                Some(DrawingObject::Image { .. }) => "picture",
                _ => "chart",
            };
            attr(buf, intern, obj, "class", "xg-obj xg-obj-unsupported");
            let text = format!("Chart sheet {}: {what} (not shown)", sheet.name);
            buf.set_text(obj, intern.intern(&text));
        }
    }
    buf.as_slice().len()
}
