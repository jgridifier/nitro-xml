// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/xlsx/grid/drawings.ts (unsupported + chart
// placement); changes listed in PROVENANCE.md.
//! Sheet drawings layer (`.xg-drawings` / `.xg-obj`) on the main scroll plane.

use nitro_xml_opc::chart::parse_chart_space_xml;
use nitro_xml_render::chart::{
    render_chart_space_svg_probing, ChartSvgOptions, ChartThemeFonts, RenderChartSpaceOptions,
    THEME_SLOTS,
};
use nitro_xml_render::command_buffer::CommandBuffer;
use nitro_xml_render::measure::MeasureBatch;

use crate::intern::StringIntern;
use crate::model::{ActiveWorksheet, DrawingObject, WorkbookSlice};
use crate::render::chart_refs::{apply_blanks, fill_from_cells};
use crate::render::grid::{DRAWINGS_ID, PLANE_ID};
use crate::view::anchors::anchor_to_pixel_box;
use crate::view::metrics::GridMetrics;
use crate::view::sheets_ref::AllSheetsRef;

const OBJ_BASE: u32 = 80_000;

fn set_style<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    id: u32,
    prop: &str,
    val: &str,
) {
    let p = intern.intern(prop);
    let v = intern.intern(val);
    buf.set_style(id, p, v);
}

fn set_attr<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    id: u32,
    key: &str,
    val: &str,
) {
    let k = intern.intern(key);
    let v = intern.intern(val);
    buf.set_attr(id, k, v);
}

fn place<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    id: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) {
    set_style(buf, intern, id, "left", &format!("{x}px"));
    set_style(buf, intern, id, "top", &format!("{y}px"));
    set_style(buf, intern, id, "width", &format!("{w}px"));
    set_style(buf, intern, id, "height", &format!("{h}px"));
}

fn theme_colors(workbook: &WorkbookSlice) -> Option<Vec<String>> {
    let colors = &workbook.theme.colors;
    if colors.is_empty() {
        return None;
    }
    Some(
        THEME_SLOTS
            .iter()
            .enumerate()
            .map(|(i, _)| {
                colors
                    .get(i)
                    .map(|s| s.trim_start_matches('#').to_ascii_uppercase())
                    .unwrap_or_else(|| "000000".into())
            })
            .collect(),
    )
}

/// Paint `.xg-drawings` children for the active sheet (main plane only for now).
///
/// Empty sheets return before calling the body so V8 never TurboFan-compiles chart/image
/// paint on first open of drawing-free fixtures (xlsx S peak_mem / #30).
#[allow(clippy::too_many_arguments)]
pub fn paint<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    measures: &mut MeasureBatch,
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: AllSheetsRef<'_>,
    metrics: &GridMetrics,
    selected_chart: Option<&str>,
) {
    if sheet.drawings.is_empty() {
        return;
    }
    paint_drawings_body(
        buf,
        intern,
        measures,
        workbook,
        sheet,
        sheet_index,
        all_sheets,
        metrics,
        selected_chart,
    );
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn paint_drawings_body<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    measures: &mut MeasureBatch,
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: AllSheetsRef<'_>,
    metrics: &GridMetrics,
    selected_chart: Option<&str>,
) {
    let div = intern.intern("div");
    let img_tag = intern.intern("img");
    buf.create_element(DRAWINGS_ID, div, PLANE_ID);
    set_attr(buf, intern, DRAWINGS_ID, "class", "xg-drawings");

    for (index, drawing) in sheet.drawings.iter().enumerate() {
        let box_ = anchor_to_pixel_box(drawing.anchor(), metrics);
        if box_.w <= 0 || box_.h <= 0 {
            continue;
        }
        let id = OBJ_BASE + index as u32;
        buf.create_element(id, div, DRAWINGS_ID);
        place(buf, intern, id, box_.x, box_.y, box_.w, box_.h);
        match drawing {
            DrawingObject::Unsupported { description, .. } => {
                set_attr(buf, intern, id, "class", "xg-obj xg-obj-unsupported");
                let label = format!("{description} (not shown)");
                buf.set_text(id, intern.intern(&label));
            }
            DrawingObject::Image {
                description,
                name,
                data_url,
                ..
            } => {
                if let Some(url) = data_url {
                    set_attr(buf, intern, id, "class", "xg-obj");
                    set_attr(buf, intern, id, "role", "img");
                    let alt = description
                        .clone()
                        .or_else(|| name.clone())
                        .unwrap_or_default();
                    let img_id = id + 10_000;
                    buf.create_element(img_id, img_tag, id);
                    set_attr(buf, intern, img_id, "alt", &alt);
                    set_attr(buf, intern, img_id, "draggable", "false");
                    set_attr(buf, intern, img_id, "src", url);
                } else {
                    set_attr(buf, intern, id, "class", "xg-obj xg-obj-unsupported");
                    let label = description
                        .clone()
                        .or_else(|| name.clone())
                        .unwrap_or_else(|| "picture".into());
                    buf.set_text(id, intern.intern(&format!("{label} (not shown)")));
                }
            }
            DrawingObject::Chart {
                chart_xml,
                part_name,
                name,
                axis_font_size_pt,
                legend_font_size_pt,
                title_font_size_pt,
                ..
            } => {
                let selected = selected_chart == Some(part_name.as_str());
                let class = if selected {
                    "xg-obj xg-chart xg-obj-sel"
                } else {
                    "xg-obj xg-chart"
                };
                set_attr(buf, intern, id, "class", class);
                set_attr(buf, intern, id, "role", "img");
                let aria = name.clone().unwrap_or_else(|| "Chart".into());
                set_attr(buf, intern, id, "aria-label", &aria);
                let svg = chart_svg(
                    intern,
                    measures,
                    workbook,
                    (all_sheets, Some(sheet_index as u32)),
                    index,
                    (part_name, chart_xml),
                    (box_.w, box_.h),
                    (
                        *axis_font_size_pt,
                        *legend_font_size_pt,
                        *title_font_size_pt,
                    ),
                );
                buf.set_inner_markup(id, intern.intern(&svg));
                if selected {
                    // Resize grip (bottom-right); the box is moved by dragging its body.
                    let grip = id + 20_000;
                    buf.create_element(grip, div, id);
                    set_attr(buf, intern, grip, "class", "xg-grip");
                    set_attr(
                        buf,
                        intern,
                        grip,
                        "style",
                        "right:-5px;bottom:-5px;cursor:nwse-resize",
                    );
                }
            }
        }
    }
}

/// A pivot chart draws the pivot cache's data; its series references are not the cells it shows.
pub(crate) fn is_pivot_chart(chart_xml: &str) -> bool {
    chart_xml.contains("pivotSource")
}

/// The chart's SVG at `size` px: the one chart painter, shared by sheet charts and chart sheets.
/// `fonts` is the axis, legend and title size (pt) from the chart's style part. The chart part name
/// names the chart in the notice for plot groups the painter leaves out (#1109).
#[allow(clippy::too_many_arguments)]
pub(crate) fn chart_svg<I: StringIntern>(
    intern: &mut I,
    measures: &mut MeasureBatch,
    workbook: &WorkbookSlice,
    (all_sheets, scope): (AllSheetsRef<'_>, Option<u32>),
    index: usize,
    (part_name, chart_xml): (&str, &str),
    size: (i32, i32),
    fonts: (Option<f64>, Option<f64>, Option<f64>),
) -> String {
    let theme_colors = theme_colors(workbook);
    let theme_fonts = ChartThemeFonts {
        major: Some(workbook.theme.major_font.clone()),
        minor: Some(workbook.theme.minor_font.clone()),
    };
    let mut parsed = parse_chart_space_xml(chart_xml);
    // The parse result (and its issues) stay the parser's; only the painted copy gets cell values.
    fill_from_cells(
        part_name,
        &mut parsed.chart_space,
        workbook,
        all_sheets,
        scope,
        workbook.charts_follow_cells && !is_pivot_chart(chart_xml),
    );
    let span_blanks = apply_blanks(&mut parsed.chart_space);
    nitro_xml_render::chart::note_undrawn_plot(part_name, &parsed.chart_space);
    nitro_xml_render::chart::note_unmodelled_elements(part_name, &parsed.issues);
    nitro_xml_render::chart::note_undrawn_data_labels(part_name, &parsed.chart_space);
    nitro_xml_render::chart::note_undrawn_axis_options(part_name, &parsed.chart_space);
    let width = size.0.max(1) as u32;
    let height = size.1.max(1) as u32;
    // Probe via shared MeasureBatch cache (cell painters also use this batch; do not
    // consume sequential widths which mix cell and chart requests).
    let mut intern_fn = |s: &str| intern.intern(s);
    render_chart_space_svg_probing(
        &parsed.chart_space,
        &RenderChartSpaceOptions {
            width,
            height,
            svg: ChartSvgOptions {
                theme_colors,
                theme_fonts,
                picture_id_prefix: format!("xg-chart-{index}"),
                use_space_style: true,
                axis_font_size_pt: fonts.0,
                legend_font_size_pt: fonts.1,
                title_font_size_pt: fonts.2,
                span_blanks,
                ..Default::default()
            },
        },
        measures,
        &mut intern_fn,
    )
}
