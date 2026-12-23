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

use crate::edit::chart::ChartHandle;
use crate::intern::StringIntern;
use crate::model::{ActiveWorksheet, DrawingObject, WorkbookSlice};
use crate::render::chart_refs::{apply_blanks, fill_from_cells};
use crate::render::grid::{DRAWINGS_ID, PLANE_ID, Q_CORNER_ID, Q_LEFT_ID, Q_TOP_ID};
use crate::render::GridPaintViewport;
use crate::view::anchors::anchor_to_pixel_box;
use crate::view::metrics::GridMetrics;
use crate::view::sheets_ref::AllSheetsRef;

const OBJ_BASE: u32 = 80_000;

pub(super) fn set_style<I: StringIntern>(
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

pub(super) fn set_attr<I: StringIntern>(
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

pub(super) fn place<I: StringIntern>(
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
    viewport: &GridPaintViewport,
    selected_chart: Option<&str>,
    slicers: &super::slicers::SlicerPaint,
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
        viewport,
        selected_chart,
        slicers,
    );
}

/// One place a drawing is painted: the layer it goes in and the element ids it uses there.
struct Placement {
    layer: u32,
    obj: u32,
    /// Element id of handle `0..8` of a selected chart.
    grip_base: u32,
}

/// Layer of the frozen-rows, frozen-columns and corner panes (each pane scrolls its own plane).
const PANE_LAYERS: [(u32, u32); 3] = [(Q_TOP_ID, 25), (Q_LEFT_ID, 35), (Q_CORNER_ID, 45)];
const PANE_OBJ_BASE: u32 = 3_000_000;
const GRIP_STRIDE: u32 = 100_000;

/// Where `box_` is painted. The scrolling pane always; with frozen panes also each frozen pane the box reaches into,
/// so a drawing across the freeze line shows its frozen part in place and the rest scrolls, as in Excel.
fn placements(
    index: usize,
    box_: &crate::view::anchors::PixelBox,
    metrics: &GridMetrics,
    viewport: &GridPaintViewport,
) -> Vec<Placement> {
    let at = |layer: u32, obj: u32| Placement {
        layer,
        obj,
        grip_base: obj + 20_000,
    };
    let mut out = vec![at(DRAWINGS_ID, OBJ_BASE + index as u32)];
    let fw = if viewport.frozen_cols > 0 {
        metrics.col_left(viewport.frozen_cols)
    } else {
        0
    };
    let fh = if viewport.frozen_rows > 0 {
        metrics.row_top(viewport.frozen_rows)
    } else {
        0
    };
    if fw == 0 && fh == 0 {
        return out;
    }
    let (right, bottom) = (box_.x + box_.w, box_.y + box_.h);
    let reaches = [
        viewport.frozen_rows > 0 && box_.y < fh && right > fw,
        viewport.frozen_cols > 0 && box_.x < fw && bottom > fh,
        viewport.frozen_rows > 0 && viewport.frozen_cols > 0 && box_.x < fw && box_.y < fh,
    ];
    for (k, ((_, layer), reach)) in (1u32..).zip(PANE_LAYERS.iter().zip(reaches)) {
        if reach {
            out.push(at(*layer, PANE_OBJ_BASE + k * 1_000_000 + index as u32));
        }
    }
    out
}

/// Resize handle `h` of a chart `w` by `h` px: its offset from the chart's top-left corner and its cursor.
fn handle_spot(handle: ChartHandle, w: i32, h: i32) -> (i32, i32, &'static str) {
    let (cx, cy) = handle.center((0, 0, i64::from(w), i64::from(h)));
    let cursor = match handle {
        ChartHandle::NorthWest | ChartHandle::SouthEast => "nwse-resize",
        ChartHandle::NorthEast | ChartHandle::SouthWest => "nesw-resize",
        ChartHandle::North | ChartHandle::South => "ns-resize",
        ChartHandle::East | ChartHandle::West => "ew-resize",
    };
    (cx as i32, cy as i32, cursor)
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
    viewport: &GridPaintViewport,
    selected_chart: Option<&str>,
    slicers: &super::slicers::SlicerPaint,
) {
    let div = intern.intern("div");
    let img_tag = intern.intern("img");
    buf.create_element(DRAWINGS_ID, div, PLANE_ID);
    set_attr(buf, intern, DRAWINGS_ID, "class", "xg-drawings");
    // Each frozen pane has its own layer, made once the first drawing reaches into it.
    let mut pane_layer_made = [false; 3];

    for (index, drawing) in sheet.drawings.iter().enumerate() {
        let box_ = anchor_to_pixel_box(drawing.anchor(), metrics);
        if box_.w <= 0 || box_.h <= 0 {
            continue;
        }
        // One whose table is gone is not there.
        if matches!(drawing, DrawingObject::Slicer(s) if !slicers.buttons.contains_key(&s.name)) {
            continue;
        }
        // A chart's SVG is drawn once and shared by the copies in the panes.
        let mut shared_svg: Option<String> = None;
        for (
            no,
            Placement {
                layer,
                obj: id,
                grip_base,
            },
        ) in placements(index, &box_, metrics, viewport)
            .into_iter()
            .enumerate()
        {
            if let Some(pane) = PANE_LAYERS.iter().position(|(_, l)| *l == layer) {
                if !pane_layer_made[pane] {
                    pane_layer_made[pane] = true;
                    buf.create_element(layer, div, PANE_LAYERS[pane].0 + 1);
                    set_attr(buf, intern, layer, "class", "xg-drawings");
                }
            }
            buf.create_element(id, div, layer);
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
                    let svg = shared_svg.get_or_insert_with(|| {
                        chart_svg(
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
                        )
                    });
                    buf.set_inner_markup(id, intern.intern(svg));
                    if selected {
                        paint_grips(buf, intern, id, grip_base, (box_.w, box_.h));
                    }
                }
                DrawingObject::Slicer(slicer) => {
                    let Some(buttons) = slicers.buttons.get(&slicer.name) else {
                        continue;
                    };
                    let key = super::slicers::slicer_key(&slicer.name);
                    let selected = selected_chart == Some(key.as_str());
                    super::slicers::paint(
                        buf,
                        intern,
                        workbook,
                        slicer,
                        buttons,
                        slicers,
                        (id, index, no as u32),
                        &box_,
                        metrics.zoom,
                        selected,
                    );
                    if selected {
                        paint_grips(buf, intern, id, grip_base, (box_.w, box_.h));
                    }
                }
            }
        }
    }
}

/// Excel's eight handles: corners and edge midpoints. The box is moved by dragging its body.
fn paint_grips<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    obj: u32,
    grip_base: u32,
    (w, h): (i32, i32),
) {
    let div = intern.intern("div");
    for (n, handle) in ChartHandle::ALL.into_iter().enumerate() {
        let (hx, hy, cursor) = handle_spot(handle, w, h);
        let grip = grip_base + n as u32 * GRIP_STRIDE;
        buf.create_element(grip, div, obj);
        set_attr(buf, intern, grip, "class", "xg-grip");
        set_attr(buf, intern, grip, "data-handle", handle.compass());
        let style = format!("left:{}px;top:{}px;cursor:{cursor}", hx - 4, hy - 4);
        set_attr(buf, intern, grip, "style", &style);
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
    nitro_xml_render::chart::note_unmodelled_elements(part_name, &parsed.issues);
    nitro_xml_render::chart::note_undrawn_shared(part_name, &parsed.chart_space);
    if !nitro_xml_render::chart::draws_live(&parsed.chart_space) {
        nitro_xml_render::chart::note_undrawn_axis_options(part_name, &parsed.chart_space);
    }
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
                live_plots: true,
                ..Default::default()
            },
        },
        measures,
        &mut intern_fn,
    )
}
