// SPDX-License-Identifier: MIT
//! P9: S1 chart SVG when the chart part XML is loaded; labelled stub otherwise.
//!
//! Chartex and other unsupported roots stay a labelled frame (full P9 view-model
//! is out of scope). `paint_chart_space` clears the command buffer, so this
//! adapter renders S1 markup and appends `SetInnerMarkup` without `begin`.

use std::collections::BTreeMap;

use nitro_xml_opc::chart::{parse_chart_space_xml, ChartSpaceParseResult};
use nitro_xml_render::chart::{
    render_chart_space_svg, ChartSvgOptions, RenderChartSpaceOptions, THEME_SLOTS,
};
use nitro_xml_render::measure::MeasureBatch;
use nitro_xml_render::CommandBuffer;

use super::context::{PaintContext, StringIntern};
use super::dom::{create_child, position_box, set_attr, set_inner_markup_stub};
use crate::slide::DumpElement;
use crate::theme::default_scheme_color_map;

fn chart_theme_colors_from_scheme(scheme: &BTreeMap<String, String>) -> Vec<String> {
    let fallback = default_scheme_color_map();
    THEME_SLOTS
        .iter()
        .map(|slot| {
            scheme
                .get(*slot)
                .or_else(|| fallback.get(*slot))
                .map(|h| h.trim_start_matches('#').to_uppercase())
                .unwrap_or_else(|| "000000".to_string())
        })
        .collect()
}

/// Paint S1 chart SVG into `parent_id` (does not clear `buffer`).
#[allow(clippy::too_many_arguments)]
pub fn paint_pptx_chart_xml(
    xml: &str,
    width: u32,
    height: u32,
    buffer: &mut CommandBuffer,
    measure: &mut MeasureBatch,
    parent_id: u32,
    picture_id_prefix: &str,
    chart_images: std::collections::HashMap<String, String>,
    theme_colors: Option<Vec<String>>,
    minor_font: Option<String>,
    user_shapes_xml: Option<&str>,
    scheme: &BTreeMap<String, String>,
    mut intern: impl FnMut(&str) -> u32,
) -> (ChartSpaceParseResult, bool) {
    let parsed = parse_chart_space_xml(xml);
    // Whether the chart view model (which draws data labels) painted it, not the shared painter.
    let mut view_model = false;
    let svg = if parsed
        .issues
        .iter()
        .any(|i| i.code == "CHART_ROOT_UNEXPECTED")
    {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" role=\"img\"><text>chartex (TODO #28)</text></svg>"
        )
    } else if let Some(svg) = super::chart_vm::render(
        &parsed.chart_space,
        width,
        height,
        &super::chart_vm::VmTheme {
            scheme: scheme.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            minor_latin: minor_font,
            picture_id_prefix: picture_id_prefix.to_string(),
        },
        &chart_images,
        user_shapes_xml,
    ) {
        view_model = true;
        svg
    } else {
        render_chart_space_svg(
            &parsed.chart_space,
            &RenderChartSpaceOptions {
                width,
                height,
                svg: ChartSvgOptions {
                    measure_widths: measure.widths.clone(),
                    chart_images,
                    picture_id_prefix: picture_id_prefix.to_string(),
                    theme_colors,
                    bar3d_extrusion: true,
                    picture_fills: true,
                    ..Default::default()
                },
            },
        )
    };
    let id = intern(&svg);
    buffer.set_inner_markup(parent_id, id);
    (parsed, view_model)
}

/// Chart frame at the element box. Uses S1 when `chart_xml` is loaded.
pub fn paint<I: StringIntern>(ctx: &mut PaintContext<'_, I>, el: &DumpElement, parent: u32) {
    let id = create_child(ctx, parent, "div");
    position_box(ctx, id, el.x, el.y, el.width, el.height);
    set_attr(ctx, id, "data-pptx-element", "true");
    set_attr(ctx, id, "data-element-id", &el.id);
    set_attr(ctx, id, "data-pptx-kind", "chart");
    let w = el.width.max(1.0).round() as u32;
    let h = el.height.max(1.0).round() as u32;
    if let Some(xml) = el.chart_xml.clone() {
        let buffer = &mut *ctx.buffer;
        let measure = &mut *ctx.measure;
        let intern = &mut *ctx.intern;
        let chart_images = el.chart_image_urls.clone().unwrap_or_default();
        let theme_colors = Some(chart_theme_colors_from_scheme(ctx.scheme));
        let (parsed, view_model) = paint_pptx_chart_xml(
            &xml,
            w,
            h,
            buffer,
            measure,
            id,
            &el.id,
            chart_images,
            theme_colors,
            el.chart_minor_font.clone(),
            el.chart_user_shapes_xml.as_deref(),
            ctx.scheme,
            |s| intern.intern(s),
        );
        // chart_vm paints one group; every other path here goes through the shared painter,
        // which draws the first. Say what neither draws.
        if let Some(part) = el.chart_part_path.as_deref() {
            nitro_xml_render::chart::note_undrawn_plot(part, &parsed.chart_space);
            nitro_xml_render::chart::note_unmodelled_elements(part, &parsed.issues);
            // The view model draws plain data labels; the shared painter draws none.
            if view_model {
                let left_out = super::chart_vm::undrawn_data_labels(&parsed.chart_space);
                if !left_out.is_empty() {
                    nitro_xml_opc::opc::notices::note(nitro_xml_opc::opc::notices::Notice {
                        code: "unsupported_content",
                        part: part.to_string(),
                        message: format!(
                            "Chart {part}: data label content not drawn: {}.",
                            left_out.join(", ")
                        ),
                    });
                }
            } else {
                nitro_xml_render::chart::note_undrawn_data_labels(part, &parsed.chart_space);
                nitro_xml_render::chart::note_undrawn_axis_options(part, &parsed.chart_space);
            }
        }
    } else {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" role=\"img\"><rect width=\"100%\" height=\"100%\" fill=\"#f5f5f5\" stroke=\"#999\"/><text x=\"8\" y=\"20\" font-size=\"14\" fill=\"#333\">Chart</text></svg>"
        );
        set_inner_markup_stub(ctx, id, &svg);
    }
    ctx.view_ir.push_painted("chart", el, None);
}
